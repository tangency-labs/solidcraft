//! The validity check's work on a plate with round holes (tangency-labs/solidcraft#11574),
//! counted by the kernel's profiler scopes (feature `profile`).
//!
//! Each hole's wall is a cylinder whose face tests 29, 31 and 36 classify the cylinder's seam
//! against the face (`topology::face::classify_seam`, one per wall). The seam is a ruling of the
//! cylinder, so its 3d curve is a line (`Surface::seam_curve`): the closed-form intersector
//! meets it with the wall's two rims and its seam edge, and no intersection of the
//! classification builds curve caches for a subdivision solve
//! (`curve::global_curve_intersect::cached`). The check's own face properties have nobody to
//! read their touch lists on a cylinder, so no classification collects them
//! (`topology::face::seam_loop_crossings`).
#![cfg(feature = "profile")]
#![allow(clippy::unwrap_used)]

use std::f64::consts::TAU;

use solidcore_ops::session::{self, CallProfile};
use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
use solidcore_ops::{Body, CheckLevel};

/// A 100 x 100 x 1 plate with a 3 x 3 grid of holes of radius 5.
fn holed_plate() -> Body {
    let l = |a: [f64; 3], b: [f64; 3]| Curve::Line { start: a, end: b };
    let mut profile = vec![
        l([0., 0., 0.], [100., 0., 0.]),
        l([100., 0., 0.], [100., 100., 0.]),
        l([100., 100., 0.], [0., 100., 0.]),
        l([0., 100., 0.], [0., 0., 0.]),
    ];
    for i in 0..3 {
        for j in 0..3 {
            profile.push(Curve::Arc {
                center: [20.0 + 30.0 * f64::from(i), 20.0 + 30.0 * f64::from(j), 0.0],
                axis: [0.0, 0.0, 1.0],
                reference: [1.0, 0.0, 0.0],
                radius: 5.0,
                start: 0.0,
                end: TAU,
            });
        }
    }
    extrude(
        &profile,
        [0.0, 0.0, 1.0],
        1.0,
        0.0,
        DraftCorner::default(),
        true,
    )
    .unwrap()
}

/// How many times a scope named `name` ran in `calls`: anywhere below a scope named `under`, or
/// anywhere at all with `under` `None`.
fn runs(calls: &[CallProfile], name: &str, under: Option<&str>) -> u64 {
    let mut n = 0;
    for c in calls {
        let scopes = &c.profile.scopes;
        for s in scopes.iter().filter(|s| s.name == name) {
            let inside = match under {
                None => true,
                Some(u) => {
                    let mut p = s.parent;
                    let mut found = false;
                    while let Some(id) = p {
                        let Some(parent) = scopes.iter().find(|x| x.id == id) else {
                            break;
                        };
                        if parent.name == u {
                            found = true;
                            break;
                        }
                        p = parent.parent;
                    }
                    found
                }
            };
            if inside {
                n += s.calls;
            }
        }
    }
    n
}

#[test]
fn a_holed_plates_check_classifies_each_seam_in_closed_form() {
    let plate = holed_plate();
    assert_eq!(plate.counts().unwrap(), [15, 39, 26]);
    let (report, calls) = session::profiled(|| plate.check(CheckLevel::All).unwrap());
    assert!(report.is_valid(), "{report}");
    // the seam test still runs, once per hole's wall
    assert_eq!(runs(&calls, "topology::face::classify_seam", None), 9);
    // none of its intersections goes through curve caches and a subdivision solve
    assert_eq!(
        runs(
            &calls,
            "curve::global_curve_intersect::cached",
            Some("topology::face::classify_seam")
        ),
        0
    );
    // and none collects touch lists that nothing reads
    assert_eq!(runs(&calls, "topology::face::seam_loop_crossings", None), 0);
}

/// The plate read back from its record, as an application checks a body it keeps: its UV
/// trims are rational quadratic circles (the holes' rims on the two caps) and straight
/// segments (the rest), whose speed and radius of curvature are bounded in closed form above
/// the check's tolerances (`span_bounds`), so the check runs no first-derivative or radius
/// search on them (`nurbs::b_spline_curve::property_analysis`). The analysis memo knows none
/// of these curves: a decoded body's trims differ from the extrude's in their last bits.
#[test]
fn a_decoded_holed_plates_check_bounds_its_trims_in_closed_form() {
    let (record, _) = holed_plate().to_record().unwrap();
    let (plate, _) = Body::from_record(&record, true).unwrap();
    let (report, calls) = session::profiled(|| plate.check(CheckLevel::All).unwrap());
    assert!(report.is_valid(), "{report}");
    assert_eq!(
        runs(&calls, "nurbs::b_spline_curve::property_analysis", None),
        0
    );
}

/// #31026: chamfering the top rim of a smooth regular n-gon prism (n >= 64, where the
/// exterior turn angle drops below 6 degrees and the fillet executive joins all n top
/// edges into a single n-span degree-1 B-spline) must stay linear rather than running
/// quadratic cached curve-curve intersections across every edge pair.
#[test]
#[allow(clippy::disallowed_methods)] // independent exact volume oracle, not ops computing geometry
fn smooth_polygon_prism_chamfer_avoids_cached_curve_intersections() {
    use solidcore_ops::blend::{blend, Blend, Corners};
    use solidcore_ops::pick;
    use std::f64::consts::PI;

    let apothem = 50.0_f64;
    let height = 10.0_f64;
    let chamfer = 0.5_f64;
    let all_fixes: Vec<&str> = solidcore::kernel::UpstreamFixes::NAMES.to_vec();
    for (label, fixes) in [("all-fixes", all_fixes.as_slice()), ("no-fixes", &[][..])] {
        session::set_thread_fixes(fixes.iter().copied()).unwrap();
        let mut cci_counts = Vec::new();
        for n in [64_usize, 128_usize] {
            let r = apothem / (PI / n as f64).cos();
            let v = |i: usize| {
                let a = TAU * (i % n) as f64 / n as f64;
                [r * a.cos(), r * a.sin(), 0.0]
            };
            let lines: Vec<Curve> = (0..n)
                .map(|i| Curve::Line {
                    start: v(i),
                    end: v(i + 1),
                })
                .collect();
            let mids: Vec<[f64; 3]> = (0..n)
                .map(|i| {
                    [
                        (v(i)[0] + v(i + 1)[0]) * 0.5,
                        (v(i)[1] + v(i + 1)[1]) * 0.5,
                        height,
                    ]
                })
                .collect();

            // Closed-form chamfered regular n-gon prism volume:
            //   V = n * tan(pi/n) * (H * a^2 - (a * d^2 - d^3 / 3))
            let k_poly = (n as f64) * (PI / n as f64).tan();
            let exact_volume = k_poly
                * (height * apothem * apothem
                    - (apothem * chamfer * chamfer - chamfer.powi(3) / 3.0));

            let body = extrude(
                &lines,
                [0.0, 0.0, 1.0],
                height,
                0.0,
                DraftCorner::Curvature,
                true,
            )
            .unwrap();
            let edges = pick::edges(&body, &mids, 1e-6).unwrap().unwrap();
            assert_eq!(edges.len(), n, "{label} n={n}: picked top edges");

            let (blended, calls) = session::profiled(|| {
                blend(
                    &body,
                    Blend::Chamfer,
                    &edges,
                    &[chamfer],
                    &[],
                    Corners::Filled,
                )
                .unwrap()
            });
            assert_eq!(blended.made.len(), n, "{label} n={n}: chamfer face count");
            assert_eq!(
                blended.dropped,
                vec![false; n],
                "{label} n={n}: dropped edges"
            );
            assert!(
                blended.holes.is_empty(),
                "{label} n={n}: unexpected blend holes"
            );
            assert_eq!(
                body.counts().unwrap(),
                [2 * n + 2, 5 * n, 3 * n],
                "{label} n={n}: topology counts"
            );
            let report = body.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{label} n={n}: {report}");

            let vol = body.volume(1e-7).unwrap();
            assert!(
                (vol - exact_volume).abs() < 1e-4,
                "{label} n={n}: volume={vol:.6} vs exact {exact_volume:.6}"
            );
            // Certified hull-box culling skips all non-adjacent edge pairs, keeping cached
            // curve-curve solves linear in `n` (~3*n^2 without the cull).
            let cached_cci = runs(&calls, "curve::global_curve_intersect::cached", None);
            let limit = u64::try_from(16 * n).unwrap();
            assert!(
                cached_cci <= limit,
                "{label} n={n}: expected linear cached CCI solves (<= {limit}), got {cached_cci}"
            );
            cci_counts.push(cached_cci);
        }
        // Doubling n from 64 to 128 must scale cached CCI linearly (~2x), never quadratically (~4x).
        assert!(
            cci_counts[1] <= cci_counts[0] * 2 + 64,
            "{label}: cached CCI grew superlinearly from n=64 ({}) to n=128 ({})",
            cci_counts[0],
            cci_counts[1]
        );
    }
    session::set_thread_fixes([]).unwrap();
}

/// Regression test for #31026 (round case): rounding all `n` top edges of a regular `n`-gon
/// prism (apothem 50, height 10, radius 0.5) must scale cached curve-curve intersections
/// linearly in `n` (<= 16n, at most 2x when `n` doubles from 64 to 128) while producing a
/// valid solid whose volume matches the exact closed form.
#[test]
#[allow(clippy::disallowed_methods)] // independent exact volume oracle, not ops computing geometry
fn smooth_polygon_prism_round_avoids_cached_curve_intersections() {
    use solidcore_ops::blend::{blend, Blend, Corners};
    use solidcore_ops::pick;
    use std::f64::consts::{FRAC_PI_2, PI};

    struct ResetFixes;
    impl Drop for ResetFixes {
        fn drop(&mut self) {
            let _ = session::set_thread_fixes([]);
        }
    }
    let _reset = ResetFixes;

    let apothem = 50.0_f64;
    let height = 10.0_f64;
    let radius = 0.5_f64;
    let all_fixes: Vec<&str> = solidcore::kernel::UpstreamFixes::NAMES.to_vec();
    for (label, fixes) in [("all-fixes", all_fixes.as_slice()), ("no-fixes", &[][..])] {
        session::set_thread_fixes(fixes.iter().copied()).unwrap();
        let mut cci_counts = Vec::new();
        for n in [64_usize, 128_usize] {
            let r = apothem / (PI / n as f64).cos();
            let v = |i: usize| {
                let a = TAU * (i % n) as f64 / n as f64;
                [r * a.cos(), r * a.sin(), 0.0]
            };
            let lines: Vec<Curve> = (0..n)
                .map(|i| Curve::Line {
                    start: v(i),
                    end: v(i + 1),
                })
                .collect();
            let mids: Vec<[f64; 3]> = (0..n)
                .map(|i| {
                    [
                        (v(i)[0] + v(i + 1)[0]) * 0.5,
                        (v(i)[1] + v(i + 1)[1]) * 0.5,
                        height,
                    ]
                })
                .collect();

            // Closed-form rounded regular n-gon prism volume by Cavalieri slices over
            // z in [H - r, H] where the horizontal cross-section is a regular n-gon of
            // apothem a(y) = (a - r) + sqrt(r^2 - y^2) (mitred cylindrical rounds):
            //   V = k * ((H - r) a^2 + (a - r)^2 r + (pi/2)(a - r) r^2 + (2/3) r^3)
            let k_poly = (n as f64) * (PI / n as f64).tan();
            let inner = apothem - radius;
            let exact_volume = k_poly
                * ((height - radius) * apothem * apothem
                    + inner * inner * radius
                    + FRAC_PI_2 * inner * radius * radius
                    + (2.0 / 3.0) * radius.powi(3));

            let body = extrude(
                &lines,
                [0.0, 0.0, 1.0],
                height,
                0.0,
                DraftCorner::Curvature,
                true,
            )
            .unwrap();
            let edges = pick::edges(&body, &mids, 1e-6).unwrap().unwrap();
            assert_eq!(edges.len(), n, "{label} n={n}: picked top edges");

            let (blended, calls) = session::profiled(|| {
                blend(&body, Blend::Round, &edges, &[radius], &[], Corners::Filled).unwrap()
            });
            assert_eq!(blended.made.len(), n, "{label} n={n}: round face count");
            assert_eq!(
                blended.dropped,
                vec![false; n],
                "{label} n={n}: dropped edges"
            );
            assert!(
                blended.holes.is_empty(),
                "{label} n={n}: unexpected blend holes"
            );
            assert_eq!(
                body.counts().unwrap(),
                [2 * n + 2, 5 * n, 3 * n],
                "{label} n={n}: topology counts"
            );
            let report = body.check(CheckLevel::All).unwrap();
            assert!(report.is_valid(), "{label} n={n}: {report}");

            let vol = body.volume(1e-7).unwrap();
            assert!(
                (vol - exact_volume).abs() < 1e-4,
                "{label} n={n}: volume={vol:.6} vs exact {exact_volume:.6}"
            );
            let cached_cci = runs(&calls, "curve::global_curve_intersect::cached", None);
            let limit = u64::try_from(16 * n).unwrap();
            assert!(
                cached_cci <= limit,
                "{label} n={n}: expected linear cached CCI solves (<= {limit}), got {cached_cci}"
            );
            cci_counts.push(cached_cci);
        }
        assert!(
            cci_counts[1] <= cci_counts[0] * 2 + 64,
            "{label}: cached CCI grew superlinearly from n=64 ({}) to n=128 ({})",
            cci_counts[0],
            cci_counts[1]
        );
    }
}
