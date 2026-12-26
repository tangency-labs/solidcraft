//! tangency-labs/solidcore#2350, S1 (WR-718): each face's offset sheet exact or certified,
//! on the default kernel.
//!
//! The issue's §3.1 parabolic sheet, the quadratic Bezier (-10, 0), (0, 10), (10, 0)
//! extruded 20 (one span, and two spans with a knot at s = 1/2), thickened by `t`:
//! towards the centre of curvature the solid is the tube formula's
//! `20 (t L - t^2 pi / 4)` (L = 22.955871, the arc length; the tangent turns by pi/2),
//! away from it `20 (t L + t^2 pi / 4)`. At t11 towards the centre the offset folds
//! (the apex's radius of curvature is 10): the thicken is refused naming 10 (D5), where
//! SMLib's port failed on its broken topology (the pinned C++ builds a folded body of one
//! span and crashes on two).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers
use solidcore::math::det;

#[path = "support/offset_fixture.rs"]
mod offset_fixture;

use offset_fixture::{volume, Notifications};
use solidcore::error::offset::OffsetFailure;
use solidcore::error::{ErrorKind, Reason};
use solidcore::geom::object::ObjectRef;
use solidcore::geom::tol::USE_DEFAULT;
use solidcore::nurbs::b_spline_surface::p1::BSplineSurface;
use solidcore::nurbs::math::CPoint;
use solidcore::offset::offset_executive::p1::OffsetExecutive;
use solidcore::offset::offset_executive::p2::{OffsetOptions, ShellOptions};
use solidcore::query::api_queries::brep_is_manifold_solid;
use solidcore::surface::surface::Surface;
use solidcore::topology::brep::p2::ArenaNotifyState;
use solidcore::topology::brep::p3::new_brep;
use solidcore::topology::brep::p8::{create_face_from_surface, FaceBuildEnv};
use solidcore::topology::brep::validation::{check_brep, CheckLevel};
use solidcore::topology::loopuse::notify_ref;
use solidcore::topology::topology_traverser::Marks;
use solidcore::topology::{Brep, FaceId};
use solidcore::{EntityRef, Kernel};

/// The quadratic Bezier (-10, 0), (0, 10), (10, 0) in the xy-plane extruded 20 along z;
/// `two_spans` inserts a knot at s = 1/2.
fn parabola_sheet(k: &mut Kernel, two_spans: bool) -> Brep {
    let (pts, uk): (Vec<(f64, f64)>, Vec<f64>) = if two_spans {
        (
            vec![(-10.0, 0.0), (-5.0, 5.0), (5.0, 5.0), (10.0, 0.0)],
            vec![0., 0., 0., 0.5, 1., 1., 1.],
        )
    } else {
        (
            vec![(-10.0, 0.0), (0.0, 10.0), (10.0, 0.0)],
            vec![0., 0., 0., 1., 1., 1.],
        )
    };
    let pw: Vec<Vec<CPoint>> = pts
        .iter()
        .map(|&(x, y)| vec![CPoint::new(x, y, 0.0, 1.0), CPoint::new(x, y, 20.0, 1.0)])
        .collect();
    let n = pts.len() - 1;
    let s = Surface::from(
        BSplineSurface::from_data(n, 1, 2, 1, uk.len() - 1, 3, &pw, &uk, &[0., 0., 1., 1.])
            .unwrap(),
    );
    let d = s.natural_uv_domain_with_nurb(k).unwrap();
    let mut b = new_brep(k, USE_DEFAULT, USE_DEFAULT).unwrap();
    {
        let this_face = |f: FaceId| -> ObjectRef { notify_ref(EntityRef::Face(f)) };
        let mut state = ArenaNotifyState::new(&b);
        let mut env = state.env(None);
        let mut marks = Marks::default();
        let mut fenv = FaceBuildEnv {
            env: &mut env,
            marks: &mut marks,
            this_face: &this_face,
        };
        create_face_from_surface(k, &mut b, Some(s), &d, &mut fenv).unwrap();
    }
    b.refresh_cached_topology();
    b
}

fn thicken(k: &mut Kernel, mut sheet: Brep, distance: f64) -> solidcore::Result<Brep> {
    let mut notifications = Notifications::new(&mut sheet);
    OffsetExecutive::shell_brep(
        k,
        sheet,
        ShellOptions {
            offset: OffsetOptions {
                distance,
                extend_convex_edges: true,
                merge_results: true,
            },
            create_offset_solid: true,
            merge_sheet_side_walls: false,
        },
        &[],
        &mut notifications.context(),
    )
    .result
    .map(|mut b| {
        b.refresh_cached_topology();
        b
    })
}

/// The arc length of the parabola y = (100 - x^2) / 20, x in [-10, 10].
fn arc_length() -> f64 {
    // integral of sqrt(1 + x^2 / 100): [x/2 sqrt(1 + x^2/100) + 5 asinh(x / 10)]
    let half = 5.0 * 2f64.sqrt() + 5.0 * det::asinh(1f64);
    2.0 * half
}

fn tube(t: f64, towards: bool) -> f64 {
    let turn = std::f64::consts::FRAC_PI_4 * t * t;
    20.0 * (t * arc_length() + if towards { -turn } else { turn })
}

/// The distance from `(x, y)` to the parabola arc (its closest point by bisection on
/// the derivative of the squared distance, over a fine bracket).
fn distance_to_arc(x: f64, y: f64) -> f64 {
    let f = |s: f64| {
        let (px, py) = (-10.0 + 20.0 * s, 20.0 * s * (1.0 - s));
        (det::powi(px - x, 2) + det::powi(py - y, 2)).sqrt()
    };
    let n = 2000;
    let mut best = (f64::INFINITY, 0.0);
    for i in 0..=n {
        let s = f64::from(i) / f64::from(n);
        let d = f(s);
        if d < best.0 {
            best = (d, s);
        }
    }
    let (mut lo, mut hi) = ((best.1 - 1e-3_f64).max(0.0), (best.1 + 1e-3_f64).min(1.0));
    for _ in 0..200 {
        let (a, b) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
        if f(a) < f(b) {
            hi = b;
        } else {
            lo = a;
        }
    }
    f(0.5 * (lo + hi))
}

/// The largest deviation of the result's B-spline faces off the sheet from the
/// distance `t` to the sheet (sampled on each face's UV domain).
fn offset_face_error(k: &Kernel, b: &Brep, t: f64) -> f64 {
    let mut worst: f64 = 0.0;
    for &f in b.face_list() {
        let face = b.face(f).unwrap();
        let s = face.surface.as_ref().unwrap();
        let d = face.uv_domain;
        let mid = s.evaluate_point(k, d.mid()).unwrap();
        let flat = (mid.z - 0.0).abs() < 1e-9 || (mid.z - 20.0).abs() < 1e-9;
        if flat || (distance_to_arc(mid.x, mid.y) - t).abs() > 1e-3 {
            continue;
        }
        for i in 0..=12 {
            for j in 0..=12 {
                let uv = solidcore::math::Point2::new(
                    d.min().x + (d.max().x - d.min().x) * f64::from(i) / 12.0,
                    d.min().y + (d.max().y - d.min().y) * f64::from(j) / 12.0,
                );
                let p = s.evaluate_point(k, uv).unwrap();
                worst = worst.max((distance_to_arc(p.x, p.y) - t).abs());
            }
        }
    }
    worst
}

/// S1's gate: the offset face is the certified offset, within the shell's tolerance
/// (1e-5) of distance `t` from the sheet at every parameter (sampled: 2.7e-6 at t2), so
/// the solid is the tube formula's to the tolerance times its boundary area. Measured at
/// t2: the offset face's area 6.7e-9 off the closed form (`N_SrfOffset`'s fit: 1.4e-8),
/// the volume 2.4e-8, from the two end caps, ruled between the sheet's edge and the
/// offset edge the executive fits; their exact step walls are S2's (§1.2).
#[test]
fn parabola_thickens_to_its_certified_offset() {
    for two in [false, true] {
        for (d, t, towards) in [(2.0, 2.0, true), (-2.0, 2.0, false), (5.0, 5.0, true)] {
            let mut k = Kernel::default();
            let sheet = parabola_sheet(&mut k, two);
            let mut b = thicken(&mut k, sheet, d).unwrap();
            assert_eq!(b.face_list().len(), 6);
            assert!(matches!(brep_is_manifold_solid(&b), Ok(true)));
            let c = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
            assert_eq!(c.failures().count(), 0, "{:?}", c.reports);
            let err = offset_face_error(&k, &b, t);
            // the certificate's guarantee: within the shell's tolerance everywhere
            assert!(err <= b.tolerance(), "offset face off the offset by {err}");
            // so the solid is the tube formula's to the tolerance over its boundary
            // (every face within the tolerance of its exact place)
            let want = tube(t, towards);
            // the sheet, its offset (no longer than the sheet plus 20 t pi / 2), two caps, two walls
            let boundary =
                40.0 * arc_length() + 10.0 * t * std::f64::consts::PI + want / 10.0 + 40.0 * t;
            let got = volume(&k, &mut b).unwrap();
            assert!(
                (got - want).abs() <= b.tolerance() * boundary,
                "{got} vs {want}"
            );
        }
    }
}

/// t11 towards the centre folds at the apex (radius 10): the default kernel refuses it,
/// naming 10 (D5), where SMLib's port failed on its broken topology.
#[test]
fn parabola_fold_is_refused_naming_its_apex_radius() {
    for two in [false, true] {
        let mut k = Kernel::default();
        let sheet = parabola_sheet(&mut k, two);
        let err = thicken(&mut k, sheet, 11.0).unwrap_err();
        let Some(failure) = err.failure() else {
            panic!("t11 towards the centre: {err:?}");
        };
        let Reason::Offset(OffsetFailure::Folds {
            face,
            distance,
            largest,
            ..
        }) = failure.reason
        else {
            panic!("t11 towards the centre: {err:?}");
        };
        assert!((largest - 10.0).abs() < 1e-9, "{largest}");
        assert_eq!(distance.abs(), 11.0);
        assert_eq!(err.sm_status(), Some(1001));
        // #2615: the refusal in solidcore's terms, naming the face and the sizes
        assert_eq!(err.kind(), ErrorKind::OffsetFolds);
        assert_eq!(err.entity(), Some(EntityRef::Face(face)));
        assert_eq!(
            err.to_string(),
            format!(
                "{}: the offset of face {} by {distance} folds: the wall is thicker than a \
                 radius of curvature of the face on that side (the largest wall that works is \
                 {largest})",
                err.operation(),
                face.index()
            )
        );
        assert!(!err.to_string().contains("1001"), "{err}");
    }
}

/// Two disjoint parabolic strips in one sheet, of heights `heights`: the first at z 0 to 20,
/// the second at z 40 to 60. Each is the quadratic Bezier with control points (-10, 0),
/// (0, 2 h), (10, 0), swept 20 along z: y = h (1 - x^2 / 100), whose apex radius is 50 / h.
fn two_parabola_sheet(k: &mut Kernel, heights: [f64; 2]) -> Brep {
    let mut b = new_brep(k, USE_DEFAULT, USE_DEFAULT).unwrap();
    for (i, h) in heights.into_iter().enumerate() {
        let z0 = 40.0 * i as f64;
        let pts = [(-10.0, 0.0), (0.0, 2.0 * h), (10.0, 0.0)];
        let pw: Vec<Vec<CPoint>> = pts
            .iter()
            .map(|&(x, y)| {
                vec![
                    CPoint::new(x, y, z0, 1.0),
                    CPoint::new(x, y, z0 + 20.0, 1.0),
                ]
            })
            .collect();
        let uk = [0., 0., 0., 1., 1., 1.];
        let s = Surface::from(
            BSplineSurface::from_data(2, 1, 2, 1, uk.len() - 1, 3, &pw, &uk, &[0., 0., 1., 1.])
                .unwrap(),
        );
        let d = s.natural_uv_domain_with_nurb(k).unwrap();
        let this_face = |f: FaceId| -> ObjectRef { notify_ref(EntityRef::Face(f)) };
        let mut state = ArenaNotifyState::new(&b);
        let mut env = state.env(None);
        let mut marks = Marks::default();
        let mut fenv = FaceBuildEnv {
            env: &mut env,
            marks: &mut marks,
            this_face: &this_face,
        };
        create_face_from_surface(k, &mut b, Some(s), &d, &mut fenv).unwrap();
    }
    b.refresh_cached_topology();
    b
}

/// T-5017: a fold refusal names the least largest wall over every face the offset offsets, not
/// the first folding face's. Two strips fold at t11 towards their centres, the first found (apex
/// radius 10, the `parabola_fold` test's) and the one after it (apex radius 50 / 20 = 2.5): the
/// wall that works on both is under 2.5, and the refusal names that face. Under the bound it names
/// the wall builds (2.4), and a wall under the first strip's 10 but over 2.5 (3) folds the
/// second: naming 10 would send the user to a wall that is refused again.
#[test]
fn a_fold_names_the_least_wall_over_every_face() {
    for heights in [[5.0, 20.0], [20.0, 5.0]] {
        let mut k = Kernel::default();
        let sheet = two_parabola_sheet(&mut k, heights);
        let faces = sheet.face_list().to_vec();
        assert_eq!(faces.len(), 2);
        let tight = if heights[0] > heights[1] {
            faces[0]
        } else {
            faces[1]
        };
        let err = thicken(&mut k, sheet, 11.0).unwrap_err();
        let Some(&Reason::Offset(OffsetFailure::Folds { face, largest, .. })) =
            err.failure().map(|f| &f.reason)
        else {
            panic!("t11 towards the centres: {err:?}");
        };
        // the second strip's apex radius, 50 / 20 = 2.5, as the sampled least radius finds it
        assert!((largest - 2.5).abs() < 1e-9, "{heights:?}: {largest}");
        assert_eq!(face, tight, "{heights:?}");
        // a wall of 3, under the first strip's 10, still folds on the second
        let mut k = Kernel::default();
        let sheet = two_parabola_sheet(&mut k, heights);
        let err = thicken(&mut k, sheet, 3.0).unwrap_err();
        assert!(
            matches!(
                err.failure().map(|f| &f.reason),
                Some(Reason::Offset(OffsetFailure::Folds { largest, .. })) if (largest - 2.5).abs() < 1e-9
            ),
            "{heights:?}: t3 {err:?}"
        );
        // a wall under the bound named builds
        let mut k = Kernel::default();
        let sheet = two_parabola_sheet(&mut k, heights);
        let thick = thicken(&mut k, sheet, 2.4);
        assert!(thick.is_ok(), "{heights:?}: t2.4 {:?}", thick.err());
    }
}

/// §3.1's closed-form shells on analytic faces, which S1 leaves to their exact offsets:
/// with every opt-in fix on they keep their closed forms.
#[test]
fn analytic_shells_keep_their_closed_forms() {
    use offset_fixture::{planar_faces_at, shell};
    use solidcore::kernel::UpstreamFixes;
    use solidcore::math::Point3;
    use solidcore::primitive::api_primitives::{create_cylinder, create_sphere, create_torus};
    use std::f64::consts::PI;
    let fixed = || {
        let mut k = Kernel::default();
        for name in UpstreamFixes::NAMES {
            *k.fixes.flag_mut(name).unwrap() = true;
        }
        k
    };
    // the cup r10 h20 open at its top, t2
    let mut k = fixed();
    let cup = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 20.0).unwrap();
    let top = planar_faces_at(&k, &cup, 2, 20.0);
    let mut b = shell(&mut k, cup, -2.0, &top).unwrap();
    let want = PI * (100.0 * 20.0 - 64.0 * 18.0);
    let got = volume(&k, &mut b).unwrap();
    assert!((got - want).abs() <= 1e-8 * want, "cup {got} vs {want}");
    // the closed sphere R10, t2: a sealed void
    let mut k = fixed();
    let ball = create_sphere(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0).unwrap();
    let mut b = shell(&mut k, ball, -2.0, &[]).unwrap();
    let want = 4.0 / 3.0 * PI * (1000.0 - 512.0);
    let got = volume(&k, &mut b).unwrap();
    assert!((got - want).abs() <= 1e-8 * want, "sphere {got} vs {want}");
    // the closed torus (20, 5), t1
    let mut k = fixed();
    let ring = create_torus(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 5.0).unwrap();
    let mut b = shell(&mut k, ring, -1.0, &[]).unwrap();
    let want = 2.0 * PI * PI * 20.0 * (25.0 - 16.0);
    let got = volume(&k, &mut b).unwrap();
    assert!((got - want).abs() <= 1e-8 * want, "torus {got} vs {want}");
}

/// A planar version of the disappearing rib in SolidCraft #16307: the xz outline
/// of a 20 mm block cut down to z14 beside a 1 mm rib, chamfered 1 mm at its top.
/// Its area is 20*14 + 1*5 + 1/2 = 285.5 mm2, swept 20 mm along y.
fn chamfered_rib(k: &mut Kernel) -> Brep {
    use solidcore::curve::curve::Curve;
    use solidcore::math::Vec3;
    use solidcore::primitive::api_curves::create_line_segment;
    use solidcore::sweep::api_brep::create_linear_sweep;

    k.fixes = solidcore::kernel::UpstreamFixes::all();
    let outline = [
        (0.0, 0.0),
        (20.0, 0.0),
        (20.0, 14.0),
        (1.0, 14.0),
        (1.0, 20.0),
        (0.0, 19.0),
    ];
    let curves: Vec<Curve> = outline
        .iter()
        .zip(outline.iter().cycle().skip(1))
        .map(|(&(x0, z0), &(x1, z1))| {
            Curve::from(
                create_line_segment(Vec3::new(x0, 0.0, z0), Vec3::new(x1, 0.0, z1)).unwrap(),
            )
        })
        .collect();
    let refs: Vec<_> = curves.iter().map(Some).collect();
    create_linear_sweep(k, &refs, Vec3::new(0.0, 1.0, 0.0), 20.0, true).unwrap()
}

/// Once t reaches half the rib's width, its cavity has no positive volume.
/// The remaining mitred cavity is (20-2t) by (20-2t) by (14-t), open at z0.
#[test]
fn shell_removes_a_chamfered_ribs_vanished_cavity() {
    use offset_fixture::{planar_faces_at, shell};
    use solidcore::error::EntityRef;
    use solidcore::geom::attribute::{Attribute, Behavior};

    for t in [0.5_f64, 1.0, 2.0] {
        let mut k = Kernel::default();
        let mut body = chamfered_rib(&mut k);
        assert!((volume(&k, &mut body).unwrap() - 5710.0).abs() < 1e-7);
        // Source reconstruction must not alias the untouched outer face's metadata.
        let rights = planar_faces_at(&k, &body, 0, 20.0);
        assert_eq!(rights.len(), 1, "t={t}: one outer face on x=20 before");
        for &right in &rights {
            body.add_attribute(
                EntityRef::Face(right),
                Attribute::new(30001, Behavior::Copy),
            )
            .unwrap();
        }
        let open = planar_faces_at(&k, &body, 2, 0.0);
        assert_eq!(open.len(), 1);
        let mut made = shell(&mut k, body, -t, &open).unwrap();
        assert!(brep_is_manifold_solid(&made).unwrap());
        let rights = planar_faces_at(&k, &made, 0, 20.0);
        assert_eq!(rights.len(), 1, "t={t}: one outer face on x=20 after");
        for right in rights {
            assert!(
                made.find_attribute(EntityRef::Face(right), 30001).is_some(),
                "t={t}: the outer face keeps its attribute"
            );
        }
        for (axis, at) in [(0, 0.0), (0, 1.0), (2, 14.0)] {
            for other in planar_faces_at(&k, &made, axis, at) {
                assert!(made.find_attribute(EntityRef::Face(other), 30001).is_none());
            }
        }
        let checked = check_brep(&mut k, &mut made, CheckLevel::Level2).unwrap();
        assert_eq!(checked.failures().count(), 0, "{:?}", checked.reports);
        let want = 5710.0 - det::powi(20.0 - 2.0 * t, 2) * (14.0 - t);
        let got = volume(&k, &mut made).unwrap();
        assert!((got - want).abs() < 1e-7, "t={t}: {got} vs {want}");
    }
}

/// Below the half-width event, the rib's mitred cavity still has positive area.
#[test]
fn shell_keeps_a_chamfered_ribs_cavity_below_half_its_width() {
    use offset_fixture::{planar_faces_at, shell};

    let mut k = Kernel::default();
    let mut body = chamfered_rib(&mut k);
    assert!((volume(&k, &mut body).unwrap() - 5710.0).abs() < 1e-7);
    let open = planar_faces_at(&k, &body, 2, 0.0);
    assert_eq!(open.len(), 1);
    let t = 0.4;
    let mut made = shell(&mut k, body, -t, &open).unwrap();
    assert!(brep_is_manifold_solid(&made).unwrap());
    let checked = check_brep(&mut k, &mut made, CheckLevel::Level2).unwrap();
    assert_eq!(checked.failures().count(), 0, "{:?}", checked.reports);
    let width = 20.0 - 2.0 * t;
    let rib_area = (1.0 - 2.0 * t) * (5.5 + (1.0 - 2.0_f64.sqrt()) * t);
    let want = 5710.0 - width * (width * (14.0 - t) + rib_area);
    let got = volume(&k, &mut made).unwrap();
    assert!((got - want).abs() < 1e-7, "{got} vs {want}");
}

/// The same rib with a radius-2 cylindrical round, reproducing the reporter's
/// collapsed-round refusal as well as the planar rib's disappearing cavity.
#[test]
fn shell_removes_a_rounded_ribs_vanished_cavity() {
    use offset_fixture::{planar_faces_at, shell};
    use solidcore::blend::fillet_executive::api::fillet_edges;
    use solidcore::boolean::api_brep::boolean;
    use solidcore::geom::a_object::BooleanOperation;
    use solidcore::math::Point3;
    use solidcore::primitive::api_primitives::create_box;

    for t in [1.0_f64, 2.0] {
        let mut k = Kernel {
            fixes: solidcore::kernel::UpstreamFixes::all(),
            ..Default::default()
        };
        let mut body = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 20.0, 20.0).unwrap();
        let edge = body
            .edges()
            .iter()
            .find(|(_, e)| {
                let c = e.curve.as_ref().unwrap();
                [e.interval.min(), e.interval.max()].into_iter().all(|u| {
                    let p = c.evaluate_point(&k, u).unwrap();
                    p.x.abs() < 1e-9 && (p.z - 20.0).abs() < 1e-9
                })
            })
            .map(|(id, _)| id)
            .unwrap();
        fillet_edges(&mut k, &mut body, &[edge], 2.0, 1, 1, 1.0).unwrap();
        let tool = create_box(&mut k, Point3::new(2.0, -1.0, 14.0), 20.0, 22.0, 8.0).unwrap();
        let mut body = boolean(&mut k, body, tool, BooleanOperation::Difference)
            .unwrap()
            .result;
        // 20 * (20*14 + 2*4 + pi*2^2/4).
        let input = 5760.0 + 20.0 * std::f64::consts::PI;
        assert!((volume(&k, &mut body).unwrap() - input).abs() < 1e-7);
        let open = planar_faces_at(&k, &body, 2, 0.0);
        assert_eq!(open.len(), 1);
        let mut made = shell(&mut k, body, -t, &open).unwrap();
        assert!(brep_is_manifold_solid(&made).unwrap());
        let checked = check_brep(&mut k, &mut made, CheckLevel::Level2).unwrap();
        assert_eq!(checked.failures().count(), 0, "{:?}", checked.reports);
        let want = input - det::powi(20.0 - 2.0 * t, 2) * (14.0 - t);
        let got = volume(&k, &mut made).unwrap();
        assert!((got - want).abs() < 1e-7, "t={t}: {got} vs {want}");
    }
}

/// An opening does not move inward: a half-width wall does not consume the rib
/// when either of its opposing faces is open. Both variants keep a finite cavity.
#[test]
fn shell_keeps_a_ribs_cavity_when_an_opposing_face_is_open() {
    use offset_fixture::{planar_faces_at, shell};

    for open_x in [0.0, 1.0] {
        let mut k = Kernel::default();
        let body = chamfered_rib(&mut k);
        let open = planar_faces_at(&k, &body, 0, open_x);
        assert_eq!(open.len(), 1);
        let t = 0.5;
        let mut made = shell(&mut k, body, -t, &open).unwrap();
        assert!(brep_is_manifold_solid(&made).unwrap());
        let checked = check_brep(&mut k, &mut made, CheckLevel::Level2).unwrap();
        assert_eq!(checked.failures().count(), 0, "{:?}", checked.reports);
        let left = if open_x == 0.0 { 0.0 } else { t };
        let rib_right = if open_x == 1.0 { 1.0 } else { 1.0 - t };
        let base_area = (20.0 - t - left) * (14.0 - 2.0 * t);
        let rib_height = 19.0 + (left + rib_right) / 2.0 - 2.0_f64.sqrt() * t - (14.0 - t);
        let cavity = (20.0 - 2.0 * t) * (base_area + (rib_right - left) * rib_height);
        let want = 5710.0 - cavity;
        let got = volume(&k, &mut made).unwrap();
        assert!(
            (got - want).abs() < 1e-7,
            "open x={open_x}: {got} vs {want}"
        );
    }
}

/// #18239, #22783: a 2 x 2 x 2 square boss on a 20 x 20 x 10 block, shelled closed. At a wall
/// of 1 the boss's opposite sides' offsets meet on one plane (half its width): what the boss
/// would hold of the cavity has no volume, so the boss stays solid and the cavity is the
/// block's alone, 18 x 18 x 8. A wall 5e-8 thinner would leave the boss a cavity 1e-7 wide:
/// within the body's tolerance, the tolerance by which its walls are found meeting, so no
/// solid can be built there and the boss stays solid as at 1 (#25011): the cavity is the
/// block's alone, (20 - 2t)^2 (10 - 2t). At 0.9 it builds: the block's cavity
/// (18.2 x 18.2 x 8.2) and the boss's (0.2 x 0.2 x 2).
#[test]
fn square_boss_inset_by_half_its_width_stays_solid() {
    use offset_fixture::shell;
    use solidcore::boolean::api_brep::boolean_union;
    use solidcore::math::Point3;
    use solidcore::primitive::api_primitives::create_box;
    let part = |k: &mut Kernel| {
        let block = create_box(k, Point3::new(-10.0, -10.0, 0.0), 20.0, 20.0, 10.0).unwrap();
        let boss = create_box(k, Point3::new(-1.0, -1.0, 10.0), 2.0, 2.0, 2.0).unwrap();
        boolean_union(k, block, boss).unwrap()
    };
    let mut k = Kernel::default();
    let boss = part(&mut k);
    let mut b = shell(&mut k, boss, -1.0, &[]).unwrap();
    assert!(brep_is_manifold_solid(&b).unwrap());
    let want = 4008.0 - 18.0 * 18.0 * 8.0;
    let got = volume(&k, &mut b).unwrap();
    assert!((got - want).abs() <= 1e-8 * want, "{got} vs {want}");
    let wall = 1.0 - 5e-8;
    let mut k = Kernel::default();
    let boss = part(&mut k);
    // the cavity it would leave, 2 (1 - wall), lies within the body's tolerance
    assert!(
        2.0 * (1.0 - wall) <= boss.tolerance(),
        "{}",
        boss.tolerance()
    );
    let mut b = shell(&mut k, boss, -wall, &[]).unwrap();
    assert!(brep_is_manifold_solid(&b).unwrap());
    let want = 4008.0 - (20.0 - 2.0 * wall) * (20.0 - 2.0 * wall) * (10.0 - 2.0 * wall);
    let got = volume(&k, &mut b).unwrap();
    assert!((got - want).abs() <= 1e-8 * want, "{got} vs {want}");
    let mut k = Kernel::default();
    let boss = part(&mut k);
    let mut b = shell(&mut k, boss, -0.9, &[]).unwrap();
    assert!(brep_is_manifold_solid(&b).unwrap());
    let want = 4008.0 - (18.2 * 18.2 * 8.2 + 0.2 * 0.2 * 2.0);
    let got = volume(&k, &mut b).unwrap();
    assert!((got - want).abs() <= 1e-8 * want, "{got} vs {want}");
}

/// The volume of the box `[-a, a] x [-b, b] x [-c, c]` intersected with the ball of radius `r`,
/// both about the origin: each slice at height `z` is the rectangle cut by the disc of radius
/// `rho = sqrt(r^2 - z^2)`, of area `4 int_0^min(a, rho) min(b, sqrt(rho^2 - x^2)) dx`, closed
/// by `int sqrt(rho^2 - x^2) dx = x sqrt(rho^2 - x^2) / 2 + rho^2 asin(x / rho) / 2`, and the
/// slices are summed by Simpson's rule over `n` steps.
#[allow(clippy::disallowed_methods)] // the test's closed form
fn box_ball_volume(a: f64, b: f64, c: f64, r: f64, n: usize) -> f64 {
    use solidcore::math::det;
    let slice = |z: f64| {
        let rho2 = r * r - z * z;
        if rho2 <= 0.0 {
            return 0.0;
        }
        let rho = rho2.sqrt();
        let f = |x: f64| {
            x * (rho2 - x * x).max(0.0).sqrt() / 2.0 + rho2 * det::asin((x / rho).min(1.0)) / 2.0
        };
        let top = a.min(rho);
        if rho <= b {
            return 4.0 * f(top);
        }
        let xb = (rho2 - b * b).sqrt();
        if top <= xb {
            4.0 * b * top
        } else {
            4.0 * (b * xb + f(top) - f(xb))
        }
    };
    let lo = -c.min(r);
    let hi = c.min(r);
    let h = (hi - lo) / n as f64;
    let mut sum = slice(lo) + slice(hi);
    for i in 1..n {
        sum += slice(lo + h * i as f64) * if i % 2 == 1 { 4.0 } else { 2.0 };
    }
    sum * h / 3.0
}

/// #25013: the 60 x 40 x 25 block intersected with a ball of radius 35.75 about its centre (a
/// convex body: the block with its vertical edges and corners shaved), shelled closed at `t`.
/// The points at least `t` inside a convex body are the block inset by `t` intersected with the
/// ball of radius 35.75 - `t`, and the mitred offset is that set (every edge of the body is
/// convex), so the shell is the difference of the two boxes-in-balls ([`box_ball_volume`]).
/// From 0.7917 the inset sides meet again across the ball's band at mid-height; the shell was
/// refused from there (0.795) on. At 0.5 it built, 4714.624022 mm³, which checks the quadrature.
#[test]
fn a_block_rounded_by_a_ball_shells_to_its_inset() {
    use offset_fixture::shell;
    use solidcore::boolean::api_brep::boolean_intersection;
    use solidcore::math::Point3;
    use solidcore::primitive::api_primitives::{create_box, create_sphere};
    let r = 35.75;
    let outer = box_ball_volume(30.0, 20.0, 12.5, r, 200_000);
    let want = |t: f64| outer - box_ball_volume(30.0 - t, 20.0 - t, 12.5 - t, r - t, 200_000);
    assert!((want(0.5) - 4714.624022).abs() < 1e-5, "{}", want(0.5));
    for t in [0.5, 0.8, 2.4, 3.0] {
        let mut k = Kernel::default();
        let block = create_box(&mut k, Point3::new(-30.0, -20.0, 0.0), 60.0, 40.0, 25.0).unwrap();
        let ball = create_sphere(&mut k, Point3::new(0.0, 0.0, 12.5), r).unwrap();
        let body = boolean_intersection(&mut k, block, ball).unwrap();
        let mut b = shell(&mut k, body, -t, &[]).unwrap_or_else(|e| panic!("wall {t}: {e}"));
        assert!(brep_is_manifold_solid(&b).unwrap());
        let got = volume(&k, &mut b).unwrap();
        let want = want(t);
        assert!(
            (got - want).abs() <= 1e-6 * want,
            "wall {t}: {got} vs {want}"
        );
    }
}

/// #25012: a 4.8 mm cube centred on the top of a cylinder of radius `r` and height `h`, shelled
/// closed at `t`. At a wall over half the cube's width every point of the cube lies within the
/// wall of its sides, so it holds no cavity and the cavity is the cylinder's alone, the
/// cylinder inset by the wall: pi (r^2 h - (r - t)^2 (h - 2t)) + 4.8^3. The issue's sizes that
/// were refused (30 x 60 at 2.5, 3 and 4; 30 x 30 and 31 x 62 at 3) with two that built
/// (20 x 40 and 30 x 50 at 3), all against that closed form.
#[test]
fn a_cube_on_a_cylinder_thinner_than_twice_the_wall_stays_solid() {
    use offset_fixture::shell;
    use solidcore::boolean::api_brep::boolean_union;
    use solidcore::math::Point3;
    use solidcore::primitive::api_primitives::{create_box, create_cylinder};
    let cases = [
        (30.0, 60.0, 3.0),
        (30.0, 60.0, 2.5),
        (30.0, 60.0, 4.0),
        (30.0, 30.0, 3.0),
        (31.0, 62.0, 3.0),
        (20.0, 40.0, 3.0),
        (30.0, 50.0, 3.0),
    ];
    for (r, h, t) in cases {
        let mut k = Kernel::default();
        let cylinder = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), r, h).unwrap();
        let cube = create_box(&mut k, Point3::new(-2.4, -2.4, h), 4.8, 4.8, 4.8).unwrap();
        let body = boolean_union(&mut k, cylinder, cube).unwrap();
        let mut b = shell(&mut k, body, -t, &[])
            .unwrap_or_else(|e| panic!("cylinder {r} x {h}, wall {t}: {e}"));
        assert!(brep_is_manifold_solid(&b).unwrap());
        let want = std::f64::consts::PI * (r * r * h - (r - t) * (r - t) * (h - 2.0 * t))
            + 4.8 * 4.8 * 4.8;
        let got = volume(&k, &mut b).unwrap();
        assert!(
            (got - want).abs() <= 1e-7 * want,
            "cylinder {r} x {h}, wall {t}: {got} vs {want}"
        );
    }
}

/// #25010: a stepped boss, two 2 x 2 bosses side by side on a 20 x 20 x 10 block, one `high`
/// tall at y in [-2, 0] and one `low` tall at y in [0, 2], shelled closed. The boss is not
/// convex (its lower top meets the step at a concave edge), but every face of it, and the
/// block's top, faces along x or runs along it. From a wall of half the boss's width (1) on,
/// every point of it lies within the wall of its x = -1 or x = 1 side, so it holds no cavity
/// and the cavity is the block's alone: (20 - 2t)^2 (10 - 2t). Below half, at 0.9, the boss
/// keeps its mitred cavity, 0.2 wide in x, from the block's (z = 9.1) to 0.9 under each top,
/// y in [-1.1, 1.1] up to `low - 0.9` and the strip y in [-1.1, -0.9] (0.9 clear of the step)
/// on up to `high - 0.9`.
#[test]
fn stepped_boss_inset_by_half_its_width_stays_solid() {
    use offset_fixture::shell;
    use solidcore::boolean::api_brep::boolean_union;
    use solidcore::math::Point3;
    use solidcore::primitive::api_primitives::create_box;
    let part = |k: &mut Kernel, high: f64, low: f64| {
        let block = create_box(k, Point3::new(-10.0, -10.0, 0.0), 20.0, 20.0, 10.0).unwrap();
        let a = create_box(k, Point3::new(-1.0, -2.0, 10.0), 2.0, 2.0, high).unwrap();
        let b = create_box(k, Point3::new(-1.0, 0.0, 10.0), 2.0, 2.0, low).unwrap();
        let block = boolean_union(k, block, a).unwrap();
        boolean_union(k, block, b).unwrap()
    };
    // the corpus's pads differ by 1e-5 in height, the issue's by a fifth of their width
    for (high, low) in [(2.0, 1.6), (2.000_01, 2.0)] {
        let solid = 4000.0 + 4.0 * (high + low);
        for t in [1.0, 1.2, 1.5] {
            let mut k = Kernel::default();
            let body = part(&mut k, high, low);
            let mut b = shell(&mut k, body, -t, &[])
                .unwrap_or_else(|e| panic!("pads {high}/{low}, wall {t}: {e}"));
            assert!(brep_is_manifold_solid(&b).unwrap());
            let want = solid - (20.0 - 2.0 * t) * (20.0 - 2.0 * t) * (10.0 - 2.0 * t);
            let got = volume(&k, &mut b).unwrap();
            assert!(
                (got - want).abs() <= 1e-8 * want,
                "pads {high}/{low}, wall {t}: {got} vs {want}"
            );
        }
        let t = 0.9;
        let mut k = Kernel::default();
        let body = part(&mut k, high, low);
        let mut b = shell(&mut k, body, -t, &[]).unwrap();
        assert!(brep_is_manifold_solid(&b).unwrap());
        // from z = 10 - t to 10 + low - t, and the strip on to 10 + high - t
        let boss = 0.2 * (2.2 * low + 0.2 * (high - low));
        let want = solid - (18.2 * 18.2 * 8.2 + boss);
        let got = volume(&k, &mut b).unwrap();
        assert!(
            (got - want).abs() <= 1e-8 * want,
            "pads {high}/{low}, wall {t}: {got} vs {want}"
        );
    }
}

/// #25011: the issue's 60 x 40 x 25 block with a 4.8 mm cube on top, turned about its
/// vertical axis by `angle` degrees about its centre at x = `at`, shelled closed at 2.4 mm,
/// half the cube's width. Turning the cube does not change its width: its two pairs of
/// opposite sides inset onto one plane each and it holds no cavity, as unturned (#22783), so
/// the cavity is the block's alone, 55.2 x 35.2 x 20.2, and the shell 60110.592 - 39249.408 =
/// 20861.184 mm³ wherever the cube stands. The turn rounds the cube's sides, so their insets
/// miss each other by a rounding step, one way or the other according to where it stands.
#[test]
fn turned_square_boss_inset_by_half_its_width_stays_solid_wherever_it_stands() {
    use offset_fixture::shell;
    use solidcore::boolean::api_brep::boolean_union;
    use solidcore::math::{Point3, Vec3};
    use solidcore::primitive::api_primitives::create_box;
    use solidcore::topology::proto_topology::p1::api_transform::{api_rotate, TransformObject};
    let want = 60_110.592 - 55.2 * 35.2 * 20.2;
    let mut cases: Vec<(f64, f64)> = [0.0, 1.0, 2.0, 3.0, 5.0, 7.5, 10.0, 15.0, 20.0, 25.0]
        .into_iter()
        .map(|at| (at, 45.0))
        .collect();
    cases.extend(
        [10.0, 30.0, 60.0, 90.0]
            .into_iter()
            .map(|angle| (0.0, angle)),
    );
    for (at, angle) in cases {
        let mut k = Kernel::default();
        let block = create_box(&mut k, Point3::new(-30.0, -20.0, 0.0), 60.0, 40.0, 25.0).unwrap();
        let mut pad = create_box(&mut k, Point3::new(at - 2.4, -2.4, 25.0), 4.8, 4.8, 4.8).unwrap();
        api_rotate(
            &mut k,
            Some(TransformObject::Brep(&mut pad)),
            Point3::new(at, 0.0, 25.0),
            Vec3::new(0.0, 0.0, 1.0),
            angle,
        )
        .unwrap();
        let body = boolean_union(&mut k, block, pad).unwrap();
        let mut b = shell(&mut k, body, -2.4, &[])
            .unwrap_or_else(|e| panic!("cube at x = {at} turned {angle}°: {e}"));
        assert!(brep_is_manifold_solid(&b).unwrap());
        let got = volume(&k, &mut b).unwrap();
        assert!(
            (got - want).abs() <= 1e-8 * want,
            "cube at x = {at} turned {angle}°: {got} vs {want}"
        );
    }
}

/// A 200 x 200 x 40 block (z -40..0) with a blind hole of radius 25 about (50, 25) from its
/// top down to z = -29, so an 11 thick floor lies under the hole (tangency-labs/solidcraft#21674,
/// rebuilt from upstream's `Fillet/box_diff_cyl_big_rad.smb`).
fn blind_hole_block(k: &mut Kernel) -> Brep {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::math::Point3;
    use solidcore::primitive::api_primitives::{create_box, create_cylinder};
    let block = create_box(k, Point3::new(-100.0, -100.0, -40.0), 200.0, 200.0, 40.0).unwrap();
    let hole = create_cylinder(k, Point3::new(50.0, 25.0, -29.0), 25.0, 40.0).unwrap();
    let mut part = boolean_difference(k, block, hole).unwrap();
    part.refresh_cached_topology();
    part
}

/// The block's inset by `wall`, unmerged with extended convex edges (the executive's own
/// `do_solid_offset`, as the goldens unit `offset.offset_executive_p2` runs it), the planar
/// face at `open` (axis, value) left in place.
fn unmerged_inset(wall: f64, open: (usize, f64)) -> solidcore::Result<Brep> {
    unmerged_inset_of(blind_hole_block, wall, open)
}

/// [`unmerged_inset`] of the part `build` makes.
fn unmerged_inset_of(
    build: fn(&mut Kernel) -> Brep,
    wall: f64,
    open: (usize, f64),
) -> solidcore::Result<Brep> {
    unmerged_inset_with_steps(build, wall, open, None)
}

/// [`unmerged_inset_of`], the check for crossed planar insets given `steps` steps where that
/// is `Some` (its default where `None`).
fn unmerged_inset_with_steps(
    build: fn(&mut Kernel) -> Brep,
    wall: f64,
    open: (usize, f64),
    steps: Option<usize>,
) -> solidcore::Result<Brep> {
    use offset_fixture::planar_faces_at;
    use solidcore::offset::offset_executive::p1::OffsetOperation;
    use solidcore::offset::offset_executive::p2::SolidOffsetOptions;
    let mut k = Kernel::default();
    let mut part = build(&mut k);
    let faces = planar_faces_at(&k, &part, open.0, open.1);
    assert_eq!(faces.len(), 1, "{open:?}");
    let mut executive = OffsetExecutive::new(OffsetOperation::SolidOffset, wall, part.tolerance());
    executive.set_inset(true);
    executive.set_extend_convex_edges(true);
    executive.set_shell_faces(&faces);
    if let Some(steps) = steps {
        executive.set_crossing_witness_steps(steps);
    }
    let mut notifications = Notifications::new(&mut part);
    executive.do_solid_offset(
        &mut k,
        Some(&mut part),
        SolidOffsetOptions::default(),
        &mut notifications.context(),
    )
}

/// #21674: the block's unmerged inset by 10 with a side (y = -100) left in place moves the
/// bottom up to z = -30 and the hole's floor down to z = -39: the two insets cross (the floor
/// is 11 thick, less than two walls), so the inset has a through-hole there. Unmerged, the
/// offset keeps the input's topology and returned a body whose hole wall passes through the
/// inset bottom; it is refused as walls meeting across the floor, naming half the floor,
/// 5.5, the largest wall at which the insets do not cross. At 5 (the insets 1 apart) and with
/// the bottom left in place (nothing crosses) it builds as before.
#[test]
fn unmerged_inset_whose_floors_cross_is_refused_naming_half_the_floor() {
    let err = unmerged_inset(10.0, (1, -100.0)).unwrap_err();
    let Some(&Reason::Offset(OffsetFailure::WallsMeetAcross {
        distance, largest, ..
    })) = err.failure().map(|f| &f.reason)
    else {
        panic!("wall 10: not walls meeting across the floor: {err}");
    };
    assert!((largest - 5.5).abs() <= 1e-9, "{largest}");
    assert!((distance - 10.0).abs() <= 1e-12, "{distance}");
    assert_eq!(err.kind(), ErrorKind::OffsetCollapses);
    for (wall, open) in [(5.0, (1, -100.0)), (10.0, (2, -40.0))] {
        let result = unmerged_inset(wall, open);
        assert!(result.is_ok(), "wall {wall} open {open:?}: {result:?}");
    }
}

/// A 200 x 200 x 40 block (z -40..0) on a boss 130 x 180 x 40 under it (x -90..40,
/// y -90..90, z -80..-40), with a blind pocket 60 x 60 (x 0..60, y -30..30) from the top
/// down to z = -29. The pocket's floor lies 11 above the block's bottom over x 40..60 only
/// (the strip beside the boss) and 51 above the boss's bottom over the rest: the floor and
/// the bottom overlap, seen from above, in a strip that is a strict part of each.
fn pocket_over_strip_block(k: &mut Kernel) -> Brep {
    use solidcore::boolean::api_brep::{boolean_difference, boolean_union};
    use solidcore::math::Point3;
    use solidcore::primitive::api_primitives::create_box;
    let block = create_box(k, Point3::new(-100.0, -100.0, -40.0), 200.0, 200.0, 40.0).unwrap();
    let boss = create_box(k, Point3::new(-90.0, -90.0, -80.0), 130.0, 180.0, 40.0).unwrap();
    let pocket = create_box(k, Point3::new(0.0, -30.0, -29.0), 60.0, 60.0, 40.0).unwrap();
    let body = boolean_union(k, block, boss).unwrap();
    let mut part = boolean_difference(k, body, pocket).unwrap();
    part.refresh_cached_topology();
    part
}

/// #21674 (review): the unmerged inset by 10 of [`pocket_over_strip_block`] with a side
/// (y = -100) left in place moves the bottom up to z = -30 and the pocket's floor down to
/// z = -39 over the strip x 40..70 where the floor is 11 thick, so the insets cross there
/// though neither offset face's interior point lies over the other face (the floor's is
/// over the boss, the bottom's away from the pocket): a single interior point per face
/// misses it. The crossing is found on the faces' boundaries and
/// refused, naming half the floor. At 5 (the insets 1 apart) and with the bottom left in
/// place it builds.
#[test]
fn unmerged_inset_whose_floor_partly_crosses_the_bottom_is_refused() {
    let err = unmerged_inset_of(pocket_over_strip_block, 10.0, (1, -100.0)).unwrap_err();
    let Some(&Reason::Offset(OffsetFailure::WallsMeetAcross {
        distance, largest, ..
    })) = err.failure().map(|f| &f.reason)
    else {
        panic!("wall 10: not walls meeting across the floor: {err}");
    };
    assert!((largest - 5.5).abs() <= 1e-9, "{largest}");
    assert!((distance - 10.0).abs() <= 1e-12, "{distance}");
    assert_eq!(err.kind(), ErrorKind::OffsetCollapses);
    for (wall, open) in [(5.0, (1, -100.0)), (10.0, (2, -40.0))] {
        let result = unmerged_inset_of(pocket_over_strip_block, wall, open);
        assert!(result.is_ok(), "wall {wall} open {open:?}: {result:?}");
    }
}

/// A 200 x 200 x 40 block (z -40..0) with two blind pockets 40 x 40 from its top: one
/// (x -70..-30, y -20..20) down to z = -29, its floor 11 above the bottom, and one (x 30..70,
/// y -20..20) down to z = -29.5, its floor 10.5 above the bottom.
fn two_pocket_block(k: &mut Kernel) -> Brep {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::math::Point3;
    use solidcore::primitive::api_primitives::create_box;
    let block = create_box(k, Point3::new(-100.0, -100.0, -40.0), 200.0, 200.0, 40.0).unwrap();
    let wide = create_box(k, Point3::new(-70.0, -20.0, -29.0), 40.0, 40.0, 40.0).unwrap();
    let narrow = create_box(k, Point3::new(30.0, -20.0, -29.5), 40.0, 40.0, 40.0).unwrap();
    let body = boolean_difference(k, block, wide).unwrap();
    let mut part = boolean_difference(k, body, narrow).unwrap();
    part.refresh_cached_topology();
    part
}

/// The wall named by a refusal of walls meeting across, or `None` where the inset built.
fn crossing_refusal(result: solidcore::Result<Brep>) -> Option<f64> {
    match result {
        Ok(_) => None,
        Err(err) => {
            let Some(&Reason::Offset(OffsetFailure::WallsMeetAcross {
                distance, largest, ..
            })) = err.failure().map(|f| &f.reason)
            else {
                panic!("not walls meeting across a floor: {err}");
            };
            assert!((distance - 10.0).abs() <= 1e-12, "{distance}");
            Some(largest)
        }
    }
}

/// #21674 (review): the unmerged inset by 10 of [`two_pocket_block`] with a side (y = -100)
/// left in place crosses the bottom's inset under both pockets (floors 11 and 10.5 thick,
/// less than two walls). With its steps the check refuses it naming half the thinner floor,
/// 5.25. With no steps it finds no crossing and the inset builds, as before the check. With
/// the fewest steps that find a crossing the scan runs out before the other pair: the
/// crossing found is real, so the inset is still refused, naming half the floor it found.
/// The scan judges the 11 thick floor first, so that is 5.5 (and the steps are found by
/// search, not taken from a count of the scan's work).
#[test]
fn unmerged_inset_whose_crossing_check_runs_out_after_a_crossing_is_refused() {
    let at = |steps: Option<usize>| {
        crossing_refusal(unmerged_inset_with_steps(
            two_pocket_block,
            10.0,
            (1, -100.0),
            steps,
        ))
    };
    let full = at(None).expect("wall 10: the crossings are refused");
    assert!((full - 5.25).abs() <= 1e-9, "{full}");
    assert_eq!(at(Some(0)), None, "no steps: the inset builds as before");
    // the fewest steps with a refusal: more steps take the same scan further, so once a
    // crossing is found it stays found
    let mut high = 1;
    while at(Some(high)).is_none() {
        high *= 2;
        assert!(high <= 1 << 20, "no refusal within {high} steps");
    }
    let mut low = high / 2;
    while high - low > 1 {
        let mid = low + (high - low) / 2;
        if at(Some(mid)).is_some() {
            high = mid;
        } else {
            low = mid;
        }
    }
    let first = at(Some(high)).expect("refused at the fewest steps");
    assert!((first - 5.5).abs() <= 1e-9, "{high} steps: {first}");
}

// ---- Stage S2 part (a): types, S1 sheet preparation, and certified closedness (#13827) ----

#[test]
fn s2a_sheets_analytic_exact_inverted_spine_and_derived_reach() {
    use offset_fixture::planar_faces_at;
    use solidcore::blend::fillet_executive::api::fillet_edges;
    use solidcore::geom::axis2_placement::Axis2Placement;
    use solidcore::geom::extent2d::Extent2d;
    use solidcore::math::{Point3, Vec3};
    use solidcore::offset::construction::mitres::sheets::{build_offset_sheets, sheet_plane};
    use solidcore::offset::construction::mitres::{MitreOptions, OffsetSpec, SheetSide};
    use solidcore::offset::construction::sheets::SheetClass;
    use solidcore::primitive::api_primitives::{
        create_box, create_cone, create_cylinder, create_sphere, create_torus,
    };
    use solidcore::query::api_queries::surface_closest_point;
    use solidcore::surface::cone::Cone;
    use solidcore::surface::surface::p2::SurfaceKind;
    use std::collections::BTreeSet;
    use std::f64::consts::PI;

    let mut k = Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..Default::default()
    };

    // 1. Box open on top (z=10) shelled -2: exact planes (tolerance == 0), sheets lie 2
    //    inside (except the unmoved open top at z=10), and derived reach on both moved faces
    //    and the unmoved open face.
    let mut box_body = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 10.0).unwrap();
    box_body.refresh_cached_topology();
    let top = planar_faces_at(&k, &box_body, 2, 10.0);
    assert_eq!(top.len(), 1);
    let top_face = top[0];
    let plan = build_offset_sheets(
        &k,
        &mut box_body,
        &OffsetSpec::Shell {
            thickness: -2.0,
            open_faces: [top_face].into_iter().collect(),
        },
        &MitreOptions::default(),
    )
    .unwrap();
    assert_eq!(plan.sheets.len(), 6);
    assert!(plan.spine_faces.is_empty());
    let mut plane_coords: Vec<(usize, f64)> = Vec::new();
    for s in &plan.sheets {
        assert_eq!(s.class, SheetClass::Regular);
        assert_eq!(s.tolerance, 0.0);
        let (p, n) = sheet_plane(s).expect("box sheet must be planar");
        let (axis, coord) = if n.x.abs() > 0.5 {
            (0usize, p.x)
        } else if n.y.abs() > 0.5 {
            (1usize, p.y)
        } else {
            (2usize, p.z)
        };
        plane_coords.push((axis, coord));
    }
    plane_coords.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    let expected_planes = [
        (0usize, 2.0),
        (0, 38.0),
        (1, 2.0),
        (1, 28.0),
        (2, 2.0),
        (2, 10.0),
    ];
    for ((got_axis, got_c), (exp_axis, exp_c)) in plane_coords.iter().zip(expected_planes.iter()) {
        assert_eq!(got_axis, exp_axis);
        assert!(
            (got_c - exp_c).abs() < 1e-12,
            "box sheet plane axis {got_axis}: got {got_c}, expected {exp_c}"
        );
    }
    let top_sheet = &plan.sheets[plan.by_face[&(top_face, SheetSide::Forward)].0];
    assert_eq!(top_sheet.displacement, 0.0);
    assert!(
        top_sheet.extension_margin > 0.0,
        "unmoved face must derive positive reach from adjacent moved walls"
    );

    // 2. Cylinder, cone frustum (regular + inverted past axis at both ends, both untrimmed
    //    and trimmed away from origin), sphere (regular, spine collapse, inverted), and torus.
    let mut cyl = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 20.0).unwrap();
    cyl.refresh_cached_topology();
    let cyl_plan = build_offset_sheets(
        &k,
        &mut cyl,
        &OffsetSpec::SolidOffset { distance: -2.0 },
        &MitreOptions::default(),
    )
    .unwrap();
    assert_eq!(cyl_plan.sheets.len(), 3);
    assert!(cyl_plan.sheets.iter().all(|s| s.tolerance == 0.0));
    let cyl_side = cyl_plan
        .sheets
        .iter()
        .find_map(|s| match s.base_surface.kind() {
            SurfaceKind::Cone(c) => Some(c),
            _ => None,
        })
        .expect("cylinder lateral sheet");
    assert!((cyl_side.bot_radius() - 8.0).abs() < 1e-12);

    let mut cone = create_cone(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 4.0, 15.0).unwrap();
    cone.refresh_cached_topology();
    let cone_plan = build_offset_sheets(
        &k,
        &mut cone,
        &OffsetSpec::SolidOffset { distance: -1.0 },
        &MitreOptions::default(),
    )
    .unwrap();
    assert_eq!(cone_plan.sheets.len(), 3);
    assert!(cone_plan.sheets.iter().all(|s| s.tolerance == 0.0));
    let reg_cone_sheet = cone_plan
        .sheets
        .iter()
        .find(|s| matches!(s.base_surface.kind(), SurfaceKind::Cone(_)))
        .expect("regular cone sheet");
    let alpha = det::atan2(4.0 - 10.0, 15.0);
    let cos_a = det::cos(alpha);
    let sin_a = det::sin(alpha);
    let SurfaceKind::Cone(reg_c) = reg_cone_sheet.base_surface.kind() else {
        panic!("expected Cone");
    };
    assert!((reg_c.bot_radius() - (10.0 - cos_a)).abs() < 1e-12);
    assert!((reg_c.top_radius() - (4.0 - cos_a)).abs() < 1e-12);

    // Inverted frustum offset past its axis at both ends (d = -15):
    // radii `|r + d cos α|` and axial shift `-d sin α`.
    let d_inv = -15.0;
    let cone_inv_plan = build_offset_sheets(
        &k,
        &mut cone,
        &OffsetSpec::SolidOffset { distance: d_inv },
        &MitreOptions::default(),
    )
    .unwrap();
    let inv_cone_sheet = cone_inv_plan
        .sheets
        .iter()
        .find(|s| matches!(s.base_surface.kind(), SurfaceKind::Cone(_)))
        .expect("inverted cone sheet");
    assert_eq!(inv_cone_sheet.class, SheetClass::Inverted);
    assert_eq!(inv_cone_sheet.tolerance, 0.0);
    assert_ne!(
        inv_cone_sheet.outward_reversed,
        reg_cone_sheet.outward_reversed
    );
    let SurfaceKind::Cone(inv_c) = inv_cone_sheet.base_surface.kind() else {
        panic!("expected Cone");
    };
    let want_bot = (10.0 + d_inv * cos_a).abs();
    let want_top = (4.0 + d_inv * cos_a).abs();
    let want_z_shift = -d_inv * sin_a;
    assert!(
        (inv_c.bot_radius() - want_bot).abs() < 1e-12,
        "got {}, expected {want_bot}",
        inv_c.bot_radius()
    );
    assert!(
        (inv_c.top_radius() - want_top).abs() < 1e-12,
        "got {}, expected {want_top}",
        inv_c.top_radius()
    );
    assert!((inv_c.height(&k).unwrap() - 15.0).abs() < 1e-12);
    let inv_bot_z = inv_c.rev.position.origin().z + inv_c.bot_height();
    assert!(
        (inv_bot_z - want_z_shift).abs() < 1e-12,
        "got bot z {inv_bot_z}, expected {want_z_shift}"
    );
    // Point-wise check: `S(u, v) + d_inv * n_out` lies on `inv_c` everywhere.
    for v in [0.0, 7.5, 15.0] {
        let r = 10.0 + (4.0 - 10.0) * (v / 15.0);
        for deg in [0.0, 90.0, 210.0] {
            let rad = deg * PI / 180.0;
            let (ct, st) = (det::cos(rad), det::sin(rad));
            let p = Point3::new(r * ct, r * st, v);
            let n_out = Vec3::new(cos_a * ct, cos_a * st, -sin_a);
            let q = p + n_out * d_inv;
            let cp = surface_closest_point(&k, &inv_cone_sheet.base_surface, q).unwrap();
            assert!(
                cp.closest.distance < 1e-11,
                "inverted frustum off by {} at v={v}, deg={deg}",
                cp.closest.distance
            );
        }
    }

    // Trimmed frustum whose domain starts away from its cone origin (`z in [5, 15]` on a
    // cone with origin at `z = 0`, `r(0) = 10`, `r(15) = 4`, so `r(5) = 8`, `r(15) = 4`):
    // offset past its axis at both ends must still place `|r(5) + d cos α|` at `5 - d sin α`
    // with height `10` (not `15`).
    let mut trimmed_cone =
        Cone::create_canonical(&k, &Axis2Placement::IDENTITY, 10.0, 4.0, 15.0, false, false)
            .unwrap();
    let full_dom = trimmed_cone.rev.base().natural_uv_domain();
    let trimmed_dom = Extent2d::from_bounds(
        full_dom.min().x,
        full_dom.min().y + (full_dom.max().y - full_dom.min().y) / 3.0,
        full_dom.max().x,
        full_dom.max().y,
    );
    trimmed_cone.trim_with_domain(&k, &trimmed_dom).unwrap();
    assert!((trimmed_cone.bot_height() - 5.0).abs() < 1e-12);
    assert!((trimmed_cone.top_height() - 15.0).abs() < 1e-12);
    let trimmed_surf = Surface::from(trimmed_cone);
    let trimmed_nurb_dom = trimmed_surf.natural_uv_domain_with_nurb(&k).unwrap();
    let mut trimmed_brep = new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).unwrap();
    {
        let this_face = |f: FaceId| -> ObjectRef { notify_ref(EntityRef::Face(f)) };
        let mut state = ArenaNotifyState::new(&trimmed_brep);
        let mut env = state.env(None);
        let mut marks = Marks::default();
        let mut fenv = FaceBuildEnv {
            env: &mut env,
            marks: &mut marks,
            this_face: &this_face,
        };
        create_face_from_surface(
            &mut k,
            &mut trimmed_brep,
            Some(trimmed_surf),
            &trimmed_nurb_dom,
            &mut fenv,
        )
        .unwrap();
    }
    trimmed_brep.refresh_cached_topology();
    let trimmed_inv_plan = build_offset_sheets(
        &k,
        &mut trimmed_brep,
        &OffsetSpec::SolidOffset { distance: d_inv },
        &MitreOptions::default(),
    )
    .unwrap();
    assert_eq!(trimmed_inv_plan.sheets.len(), 1);
    assert_eq!(trimmed_inv_plan.sheets[0].class, SheetClass::Inverted);
    assert_eq!(trimmed_inv_plan.sheets[0].tolerance, 0.0);
    let SurfaceKind::Cone(t_inv_c) = trimmed_inv_plan.sheets[0].base_surface.kind() else {
        panic!("expected Cone");
    };
    let want_t_bot = (8.0 + d_inv * cos_a).abs();
    let want_t_top = (4.0 + d_inv * cos_a).abs();
    let want_t_z = 5.0 + want_z_shift;
    assert!(
        (t_inv_c.bot_radius() - want_t_bot).abs() < 1e-12,
        "trimmed got {}, expected {want_t_bot}",
        t_inv_c.bot_radius()
    );
    assert!(
        (t_inv_c.top_radius() - want_t_top).abs() < 1e-12,
        "trimmed got {}, expected {want_t_top}",
        t_inv_c.top_radius()
    );
    assert!(
        (t_inv_c.height(&k).unwrap() - 10.0).abs() < 1e-12,
        "trimmed height got {}, expected 10.0",
        t_inv_c.height(&k).unwrap()
    );
    let t_bot_z = t_inv_c.rev.position.origin().z + t_inv_c.bot_height();
    assert!(
        (t_bot_z - want_t_z).abs() < 1e-12,
        "trimmed bot z got {t_bot_z}, expected {want_t_z}"
    );
    for v in [5.0, 10.0, 15.0] {
        let r = 10.0 + (4.0 - 10.0) * (v / 15.0);
        let p = Point3::new(r, 0.0, v);
        let n_out = Vec3::new(cos_a, 0.0, -sin_a);
        let q = p + n_out * d_inv;
        let cp = surface_closest_point(&k, &trimmed_inv_plan.sheets[0].base_surface, q).unwrap();
        assert!(
            cp.closest.distance < 1e-11,
            "trimmed inverted frustum off by {} at v={v}",
            cp.closest.distance
        );
    }

    let mut sph = create_sphere(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0).unwrap();
    sph.refresh_cached_topology();
    let sph_reg = build_offset_sheets(
        &k,
        &mut sph,
        &OffsetSpec::SolidOffset { distance: -2.0 },
        &MitreOptions::default(),
    )
    .unwrap();
    assert_eq!(sph_reg.sheets.len(), 1);
    assert_eq!(sph_reg.sheets[0].class, SheetClass::Regular);
    let SurfaceKind::Sphere(s_reg) = sph_reg.sheets[0].base_surface.kind() else {
        panic!("expected Sphere");
    };
    assert!((s_reg.radius() - 8.0).abs() < 1e-12);

    let sph_err = build_offset_sheets(
        &k,
        &mut sph,
        &OffsetSpec::SolidOffset { distance: -10.0 },
        &MitreOptions::default(),
    )
    .unwrap_err();
    assert!(matches!(
        sph_err.failure().map(|f| &f.reason),
        Some(Reason::Offset(OffsetFailure::Collapses { .. }))
    ));

    let sph_inv = build_offset_sheets(
        &k,
        &mut sph,
        &OffsetSpec::SolidOffset { distance: -12.0 },
        &MitreOptions::default(),
    )
    .unwrap();
    assert_eq!(sph_inv.sheets[0].class, SheetClass::Inverted);
    assert_ne!(
        sph_inv.sheets[0].outward_reversed,
        sph_reg.sheets[0].outward_reversed
    );
    let SurfaceKind::Sphere(s_inv) = sph_inv.sheets[0].base_surface.kind() else {
        panic!("expected Sphere");
    };
    assert!(
        (s_inv.radius() - 2.0).abs() < 1e-12,
        "sphere r10 at -12 must give radius 2, got {}",
        s_inv.radius()
    );

    let mut tor = create_torus(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 3.0).unwrap();
    tor.refresh_cached_topology();
    let tor_err = build_offset_sheets(
        &k,
        &mut tor,
        &OffsetSpec::SolidOffset { distance: -3.0 },
        &MitreOptions::default(),
    )
    .unwrap_err();
    assert!(matches!(
        tor_err.failure().map(|f| &f.reason),
        Some(Reason::Offset(OffsetFailure::Collapses { .. }))
    ));
    let tor_inv = build_offset_sheets(
        &k,
        &mut tor,
        &OffsetSpec::SolidOffset { distance: -4.0 },
        &MitreOptions::default(),
    )
    .unwrap();
    assert_eq!(tor_inv.sheets[0].class, SheetClass::Inverted);
    let SurfaceKind::Torus(t_inv) = tor_inv.sheets[0].base_surface.kind() else {
        panic!("expected Torus");
    };
    assert!(
        (t_inv.minor_radius() - 1.0).abs() < 1e-12,
        "torus minor 3 at -4 must give minor 1, got {}",
        t_inv.minor_radius()
    );
    assert!((t_inv.major_radius() - 10.0).abs() < 1e-12);

    // 3. `316` filleted bottom rounds: r=2.4 Regular, r=2.0 Spine (4 dropped), r=1.5 Inverted.
    for (r, expect_spines, expect_inverted) in
        [(2.4_f64, 0, false), (2.0, 4, false), (1.5, 0, true)]
    {
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 10.0).unwrap();
        let bottom_edges: Vec<_> = b
            .edges()
            .iter()
            .filter(|(_, e)| {
                let c = e.curve.as_ref().unwrap();
                [e.interval.min(), e.interval.max()].into_iter().all(|u| {
                    let p = c.evaluate_point(&k, u).unwrap();
                    p.z.abs() < 1e-9
                })
            })
            .map(|(id, _)| id)
            .collect();
        fillet_edges(&mut k, &mut b, &bottom_edges, r, 1, 1, 1.0).unwrap();
        b.refresh_cached_topology();
        let open_faces: BTreeSet<FaceId> = planar_faces_at(&k, &b, 2, 0.0).into_iter().collect();
        let p = build_offset_sheets(
            &k,
            &mut b,
            &OffsetSpec::Shell {
                thickness: -2.0,
                open_faces,
            },
            &MitreOptions::default(),
        )
        .unwrap();
        assert_eq!(p.spine_faces.len(), expect_spines, "316 r={r}");
        assert_eq!(
            p.sheets.iter().any(|s| s.class == SheetClass::Inverted),
            expect_inverted,
            "316 r={r}"
        );
    }
}

#[test]
fn s2a_sheets_parabolic_certified_repeated_offset_and_fold_refusal() {
    use solidcore::math::Point3;
    use solidcore::offset::construction::mitres::sheets::{
        build_offset_sheets, sheet_displacement_normal_at,
    };
    use solidcore::offset::construction::mitres::{MitreOptions, OffsetSpec, SheetSide};

    let mut k = Kernel::default();
    for two_spans in [false, true] {
        let mut sheet = parabola_sheet(&mut k, two_spans);
        let tol = sheet.tolerance();

        // Symmetric thicken (-1, 1): both sides carry kept OffsetDefinitions certified <= tol.
        let plan = build_offset_sheets(
            &k,
            &mut sheet,
            &OffsetSpec::Thicken { d1: -1.0, d2: 1.0 },
            &MitreOptions::default(),
        )
        .unwrap();
        assert_eq!(plan.sheets.len(), 2);
        assert!(plan.is_thicken);
        for s in &plan.sheets {
            assert!(
                s.base_surface.offset_definition().is_some(),
                "base_surface must keep its OffsetDefinition (two_spans={two_spans})"
            );
            assert!(
                s.extended_surface.offset_definition().is_some(),
                "extended_surface must keep its OffsetDefinition (two_spans={two_spans})"
            );
            assert!(
                s.tolerance <= tol,
                "sheet tolerance {} exceeded brep tol {tol}",
                s.tolerance
            );
        }

        // Apex point (0, 5, 10) on the quadratic parabola (-10,0)-(0,10)-(10,0) has vertical normal.
        let apex_n =
            sheet_displacement_normal_at(&k, &plan.sheets[0], Point3::new(0.0, 5.0, 10.0), tol)
                .unwrap();
        assert!(apex_n.x.abs() < 1e-6 && apex_n.z.abs() < 1e-6 && apex_n.y.abs() > 1.0 - 1e-6);

        // Repeated offset on an already-certified sheet certifies against the original base S
        // at cumulative distance 2.0 (not offsetting the approximate net).
        let fwd_sheet = plan
            .sheets
            .iter()
            .find(|s| s.side == SheetSide::Forward)
            .unwrap();
        let orig_def = fwd_sheet.base_surface.offset_definition().unwrap();
        let first_d = orig_def.distance();
        let dom = fwd_sheet
            .base_surface
            .natural_uv_domain_with_nurb(&k)
            .unwrap();
        let mut second_brep = new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).unwrap();
        {
            let this_face = |f: FaceId| -> ObjectRef { notify_ref(EntityRef::Face(f)) };
            let mut state = ArenaNotifyState::new(&second_brep);
            let mut env = state.env(None);
            let mut marks = Marks::default();
            let mut fenv = FaceBuildEnv {
                env: &mut env,
                marks: &mut marks,
                this_face: &this_face,
            };
            create_face_from_surface(
                &mut k,
                &mut second_brep,
                Some(fwd_sheet.base_surface.clone()),
                &dom,
                &mut fenv,
            )
            .unwrap();
        }
        second_brep.refresh_cached_topology();
        let second_plan = build_offset_sheets(
            &k,
            &mut second_brep,
            &OffsetSpec::SolidOffset { distance: 1.0 },
            &MitreOptions::default(),
        )
        .unwrap();
        let repeated_def = second_plan.sheets[0]
            .base_surface
            .offset_definition()
            .expect("repeated offset must keep OffsetDefinition");
        let second_tol = second_brep.tolerance();
        assert!(
            (repeated_def.distance() - (first_d + 1.0)).abs() < 1e-9,
            "repeated offset must accumulate with sign on original definition: got {}, expected {}",
            repeated_def.distance(),
            first_d + 1.0
        );
        // Sample points across the repeated sheet's UV domain and check `distance_to_arc == 2`.
        let rep_dom = second_plan.sheets[0]
            .base_surface
            .natural_uv_domain_with_nurb(&k)
            .unwrap();
        let mut worst_err: f64 = 0.0;
        for i in 0..=12 {
            for j in 0..=4 {
                let uv = solidcore::math::Point2::new(
                    rep_dom.min().x + (rep_dom.max().x - rep_dom.min().x) * f64::from(i) / 12.0,
                    rep_dom.min().y + (rep_dom.max().y - rep_dom.min().y) * f64::from(j) / 4.0,
                );
                let p = second_plan.sheets[0]
                    .base_surface
                    .evaluate_point(&k, uv)
                    .unwrap();
                worst_err = worst_err.max((distance_to_arc(p.x, p.y) - 2.0).abs());
            }
        }
        assert!(
            worst_err <= second_tol,
            "repeated offset sample points off distance 2 by {worst_err} (tol {second_tol})"
        );

        // D5 fold refusal at t=11 toward center of curvature (apex radius == 10).
        let r_neg = build_offset_sheets(
            &k,
            &mut sheet,
            &OffsetSpec::Thicken { d1: -11.0, d2: 0.0 },
            &MitreOptions::default(),
        );
        let r_pos = build_offset_sheets(
            &k,
            &mut sheet,
            &OffsetSpec::Thicken { d1: 0.0, d2: 11.0 },
            &MitreOptions::default(),
        );
        let fold_err = r_neg
            .err()
            .or_else(|| r_pos.err())
            .expect("one direction must fold");
        let Some(&Reason::Offset(OffsetFailure::Folds { largest, .. })) =
            fold_err.failure().map(|f| &f.reason)
        else {
            panic!("expected OffsetFailure::Folds, got {fold_err:?}");
        };
        assert_eq!(fold_err.kind(), ErrorKind::OffsetFolds);
        assert!(
            (largest - 10.0).abs() < 1e-9,
            "two_spans={two_spans}: expected largest == 10 within 1e-9, got {largest}"
        );
    }
}

#[test]
fn s2a_verify_closed_certifies_via_curve_on_surfaces_and_detects_defects() {
    use solidcore::curve::curve::Curve;
    use solidcore::curve::line::Line;
    use solidcore::geom::extent2d::Extent2d;
    use solidcore::geom::vector2d::Vec2;
    use solidcore::math::{Point3, Vec3};
    use solidcore::offset::construction::mitres::{
        ClosednessDefect, EdgeDirection, MitreEdge, MitreEdgeId, MitreKind, MitreLoop, MitreVertex,
        MitreVertexId, OrientedEdge, RawOffsetSurface, SheetId, SheetRole, SheetSide, TrimmedSheet,
        VertexProvenance,
    };
    use solidcore::offset::construction::sheets::SheetClass;
    use solidcore::surface::plane::Plane;

    let k = Kernel::default();
    let tol = 1e-6;
    let domain = Extent2d::from_bounds(0.0, 0.0, 10.0, 10.0);

    // Construct an exact closed 10 x 10 x 10 cube as a RawOffsetSurface:
    // 6 bounded Plane sheets, 12 Line edges, 8 vertices.
    let v_pts = [
        Point3::new(0.0, 0.0, 0.0),    // 0
        Point3::new(10.0, 0.0, 0.0),   // 1
        Point3::new(10.0, 10.0, 0.0),  // 2
        Point3::new(0.0, 10.0, 0.0),   // 3
        Point3::new(0.0, 0.0, 10.0),   // 4
        Point3::new(10.0, 0.0, 10.0),  // 5
        Point3::new(10.0, 10.0, 10.0), // 6
        Point3::new(0.0, 10.0, 10.0),  // 7
    ];
    let vertices: Vec<MitreVertex> = v_pts
        .iter()
        .enumerate()
        .map(|(i, &point)| MitreVertex {
            id: MitreVertexId(i),
            point,
            tolerance: tol,
            provenance: VertexProvenance::ClosedCurveSeam,
        })
        .collect();

    let edge_pairs: [(usize, usize); 12] = [
        (0, 1), // 0: bottom -Y
        (1, 2), // 1: bottom +X
        (2, 3), // 2: bottom +Y
        (3, 0), // 3: bottom -X
        (4, 5), // 4: top -Y
        (5, 6), // 5: top +X
        (6, 7), // 6: top +Y
        (7, 4), // 7: top -X
        (0, 4), // 8: vertical (0,0)
        (1, 5), // 9: vertical (10,0)
        (2, 6), // 10: vertical (10,10)
        (3, 7), // 11: vertical (0,10)
    ];
    let edges: Vec<MitreEdge> = edge_pairs
        .iter()
        .enumerate()
        .map(|(i, &(a, b))| {
            let line = Curve::from(Line::from_points(v_pts[a], v_pts[b], 3));
            let interval = line.natural_interval();
            MitreEdge {
                id: MitreEdgeId(i),
                kind: MitreKind::Sharp,
                curve_3d: line,
                interval,
                start: MitreVertexId(a),
                end: MitreVertexId(b),
                tolerance: tol,
            }
        })
        .collect();

    let oe = |idx: usize, forward: bool| OrientedEdge {
        edge: MitreEdgeId(idx),
        direction: if forward {
            EdgeDirection::Forward
        } else {
            EdgeDirection::Reversed
        },
    };

    // 6 faces with outward-consistent loops (every edge used once Forward and once Reversed).
    let face_defs: [(Point3, Vec3, Vec3, [OrientedEdge; 4]); 6] = [
        // 0: z = 0 (bottom, normal -Z -> loop 0->3->2->1)
        (
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            [oe(3, false), oe(2, false), oe(1, false), oe(0, false)],
        ),
        // 1: z = 10 (top, normal +Z -> loop 4->5->6->7)
        (
            Point3::new(0.0, 0.0, 10.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            [oe(4, true), oe(5, true), oe(6, true), oe(7, true)],
        ),
        // 2: y = 0 (-Y -> loop 0->1->5->4)
        (
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            [oe(0, true), oe(9, true), oe(4, false), oe(8, false)],
        ),
        // 3: x = 10 (+X -> loop 1->2->6->5)
        (
            Point3::new(10.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            [oe(1, true), oe(10, true), oe(5, false), oe(9, false)],
        ),
        // 4: y = 10 (+Y -> loop 2->3->7->6)
        (
            Point3::new(0.0, 10.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            [oe(2, true), oe(11, true), oe(6, false), oe(10, false)],
        ),
        // 5: x = 0 (-X -> loop 3->0->4->7)
        (
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            [oe(3, true), oe(8, true), oe(7, false), oe(11, false)],
        ),
    ];

    let sheets: Vec<TrimmedSheet> = face_defs
        .into_iter()
        .enumerate()
        .map(|(i, (o, x, y, loop_edges))| {
            let mut plane = Plane::new(o, x, y, Vec2::new(1.0, 1.0), &domain);
            plane.make_nurb().unwrap();
            let surface = Surface::from(plane);
            let uv_domain = surface.natural_uv_domain_with_nurb(&k).unwrap();
            TrimmedSheet {
                id: SheetId(i),
                role: SheetRole::OffsetFace {
                    source: FaceId::from_index(i as u32),
                    displacement: 0.0,
                    class: SheetClass::Regular,
                    side: SheetSide::Forward,
                },
                surface,
                uv_domain,
                tolerance: 0.0,
                outward_reversed: false,
                loops: vec![MitreLoop {
                    edges: loop_edges.to_vec(),
                    is_outer: true,
                }],
            }
        })
        .collect();

    let base = RawOffsetSurface {
        tolerance: tol,
        sheets,
        edges,
        vertices,
        dropped_spines: Vec::new(),
        vertex_graph_corners: Vec::new(),
        unextended: Vec::new(),
    };
    let report = base.verify_closed(&k).unwrap();
    assert!(
        report.is_closed(),
        "exact cube must pass certified curve_on_surfaces verify_closed: {:?}",
        report.defects
    );

    // 0. Exact zero tolerances on edges, vertices, and analytic sheets (`τ_e = τ_v = τ_f = 0`)
    //    must still pass by flooring the budget at `raw.tolerance` (otherwise `curve_on_surfaces`
    //    rejects `tol <= 0`).
    let mut zero_tol = base.clone();
    for e in &mut zero_tol.edges {
        e.tolerance = 0.0;
    }
    for v in &mut zero_tol.vertices {
        v.tolerance = 0.0;
    }
    for s in &mut zero_tol.sheets {
        s.tolerance = 0.0;
    }
    let rep_zero = zero_tol.verify_closed(&k).unwrap();
    assert!(
        rep_zero.is_closed(),
        "exact zero-tolerance cube must pass with raw.tolerance floor: {:?}",
        rep_zero.defects
    );

    // 1. Exact tolerance budget `τ_e + τ_v = 2 * tol`: moving a vertex by `5 * tol` must fail.
    let mut moved_v = base.clone();
    moved_v.vertices[0].point += Vec3::new(5.0 * tol, 0.0, 0.0);
    let rep_tol = moved_v.verify_closed(&k).unwrap();
    assert!(rep_tol.defects.iter().any(|d| matches!(
        d,
        ClosednessDefect::EndpointMismatch { limit, .. } if (*limit - 2.0 * tol).abs() < 1e-15
    )));

    // 2. Dangling vertex reference (popping last vertex) must be reported as DanglingVertexRef.
    let mut missing_v = base.clone();
    missing_v.vertices.pop();
    let rep_dv = missing_v.verify_closed(&k).unwrap();
    assert!(rep_dv
        .defects
        .iter()
        .any(|d| matches!(d, ClosednessDefect::DanglingVertexRef { .. })));

    // 3. Dangling edge reference in a loop must be reported as DanglingEdgeRef.
    let mut missing_e = base.clone();
    missing_e.sheets[0].loops[0].edges[0].edge = MitreEdgeId(99);
    let rep_de = missing_e.verify_closed(&k).unwrap();
    assert!(rep_de
        .defects
        .iter()
        .any(|d| matches!(d, ClosednessDefect::DanglingEdgeRef { .. })));

    // 4. Perturbing an edge curve off its incident plane by 5*tol must fail CurveOffSheet
    //    (proved via curve_on_surfaces).
    let mut off_curve = base.clone();
    let shifted = Curve::from(Line::from_points(
        Point3::new(0.0, 0.0, 5.0 * tol),
        Point3::new(10.0, 0.0, 5.0 * tol),
        3,
    ));
    off_curve.edges[0].interval = shifted.natural_interval();
    off_curve.edges[0].curve_3d = shifted;
    let rep_off = off_curve.verify_closed(&k).unwrap();
    assert!(rep_off.defects.iter().any(|d| matches!(
        d,
        ClosednessDefect::CurveOffSheet {
            edge: MitreEdgeId(0),
            ..
        }
    )));

    // 5. Dropping one edge use breaks both ∂Σ = 0 and loop chaining; clearing loops triggers EmptySheet.
    let mut missing_use = base.clone();
    missing_use.sheets[0].loops[0].edges.pop();
    let rep_unbal = missing_use.verify_closed(&k).unwrap();
    assert!(rep_unbal
        .defects
        .iter()
        .any(|d| matches!(d, ClosednessDefect::UnbalancedEdgeUse { .. })));
    assert!(rep_unbal
        .defects
        .iter()
        .any(|d| matches!(d, ClosednessDefect::BrokenLoopChain { .. })));

    let mut empty_sheet = base;
    empty_sheet.sheets[0].loops.clear();
    let rep_empty = empty_sheet.verify_closed(&k).unwrap();
    assert!(rep_empty
        .defects
        .iter()
        .any(|d| matches!(d, ClosednessDefect::EmptySheet { .. })));
}

// ---- Stage S2 part (b): per-edge classification, SSI mitres, certified offsets, step walls (#13827) ----

#[test]
fn s2b_plane_intersections_global_closest_point_and_strict_branch_selection() {
    use solidcore::curve::curve::{Curve, CurveKind};
    use solidcore::curve::ellipse::{Ellipse, EllipseOptions};
    use solidcore::curve::line::Line;
    use solidcore::geom::extent1d::Extent1d;
    use solidcore::math::{Point3, Vec3};
    use solidcore::nurbs::b_spline_curve::p1::BSplineCurve;
    use solidcore::nurbs::crv_fit::p1::ParamMethod;
    use solidcore::offset::construction::mitres::edges::{
        closest_param_on_curve, plane_plane_line, select_curve_for_endpoints, solve_three_planes,
        trim_curve_between_points,
    };
    use std::f64::consts::PI;

    let k = Kernel::default();
    let tol = 1e-5;

    // 1. plane_plane_line (delegating to geom::datum::planes_meet): orthogonal planes meet
    //    along x=2, y=2; parallel planes return Ok(None).
    let line = plane_plane_line(
        &k,
        Point3::new(2.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Point3::new(0.0, 2.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        Point3::new(2.0, 2.0, 5.0),
        10.0,
        tol,
    )
    .unwrap()
    .expect("non-parallel planes must meet in a line");
    let lc = Curve::from(line);
    let li = lc.natural_interval();
    let lp0 = lc.evaluate_point(&k, li.min()).unwrap();
    let lp1 = lc.evaluate_point(&k, li.max()).unwrap();
    assert!((lp0.x - 2.0).abs() < 1e-12 && (lp0.y - 2.0).abs() < 1e-12);
    assert!((lp1.x - 2.0).abs() < 1e-12 && (lp1.y - 2.0).abs() < 1e-12);
    assert!((lp1.z - lp0.z).abs() >= 19.9);
    assert!(plane_plane_line(
        &k,
        Point3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Point3::new(5.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Point3::new(0.0, 0.0, 0.0),
        10.0,
        tol,
    )
    .unwrap()
    .is_none());

    // 2. solve_three_planes (delegating to geom::datum::three_planes): unique point vs
    //    degenerate pencil of planes.
    let corner = solve_three_planes(
        &k,
        Point3::new(2.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Point3::new(0.0, 3.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        Point3::new(0.0, 0.0, 4.0),
        Vec3::new(0.0, 0.0, 1.0),
        tol,
    )
    .unwrap()
    .expect("three orthogonal planes must intersect");
    assert!(corner.distance(Point3::new(2.0, 3.0, 4.0)) < 1e-12);
    assert!(solve_three_planes(
        &k,
        Point3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Point3::new(0.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        Point3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, 1.0, 0.0),
        tol,
    )
    .unwrap()
    .is_none());

    // 3. closest_param_on_curve (delegating to Curve::global_point_solve) on Line, Circle,
    //    and cubic BSplineCurve.
    let full_circle = Curve::from(
        Ellipse::new_circle(
            &k,
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Extent1d::from_min_max(0.0, 360.0),
            10.0,
            &EllipseOptions::default(),
        )
        .unwrap(),
    );
    let circ_ivl = full_circle.natural_interval();
    let (_, cp_circ, dist_circ) =
        closest_param_on_curve(&k, &full_circle, circ_ivl, Point3::new(15.0, 0.0, 0.0), tol)
            .unwrap();
    assert!(cp_circ.distance(Point3::new(10.0, 0.0, 0.0)) < 1e-9);
    assert!((dist_circ - 5.0).abs() < 1e-9);

    let bsp = Curve::from(
        BSplineCurve::interpolate_points(
            &[
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(3.0, 4.0, 0.0),
                Point3::new(7.0, 4.0, 0.0),
                Point3::new(10.0, 0.0, 0.0),
            ],
            None,
            3,
            None,
            None,
            false,
            ParamMethod::ChordLength,
        )
        .unwrap(),
    );
    let bsp_ivl = bsp.natural_interval();
    let mid_pt = bsp.evaluate_point(&k, bsp_ivl.evaluate(0.5)).unwrap();
    let (_, cp_bsp, dist_bsp) =
        closest_param_on_curve(&k, &bsp, bsp_ivl, mid_pt + Vec3::new(0.0, 0.0, 2.0), tol).unwrap();
    assert!(cp_bsp.distance(mid_pt) < 1e-6);
    assert!((dist_bsp - 2.0).abs() < 1e-6);

    // 4. select_curve_for_endpoints: picks matching branch by midpoint proximity, and
    //    strictly returns None when no candidate meets both endpoints.
    let seg_ok = Curve::from(Line::from_points(
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(10.0, 0.0, 0.0),
        3,
    ));
    let seg_far = Curve::from(Line::from_points(
        Point3::new(0.0, 5.0, 0.0),
        Point3::new(10.0, 5.0, 0.0),
        3,
    ));
    let cands = vec![
        (seg_far.clone(), seg_far.natural_interval()),
        (seg_ok.clone(), seg_ok.natural_interval()),
    ];
    let chosen = select_curve_for_endpoints(
        &k,
        &cands,
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(10.0, 0.0, 0.0),
        Point3::new(5.0, 0.0, 0.0),
        tol,
    )
    .unwrap()
    .expect("matching candidate must be selected");
    assert!(
        chosen
            .0
            .evaluate_point(&k, chosen.1.evaluate(0.5))
            .unwrap()
            .distance(Point3::new(5.0, 0.0, 0.0))
            < 1e-9
    );
    let rejected = select_curve_for_endpoints(
        &k,
        &cands,
        Point3::new(0.0, 2.0, 0.0),
        Point3::new(10.0, 2.0, 0.0),
        Point3::new(5.0, 2.0, 0.0),
        tol,
    )
    .unwrap();
    assert!(
        rejected.is_none(),
        "candidates failing endpoint match must be strictly rejected"
    );

    // 5. trim_curve_between_points on a full circle preserves > 180° arcs (both when an
    //    endpoint sits at the seam and when the 270° arc crosses the seam).
    let r = 10.0;
    let diag = r * 0.5_f64.sqrt();

    // 5a: 0° (on seam) -> 270° with midpoint at 135° (270° CCW arc, NOT 90° CW complement).
    let (arc_a, ivl_a) = trim_curve_between_points(
        &k,
        &full_circle,
        circ_ivl,
        Point3::new(r, 0.0, 0.0),
        Point3::new(0.0, -r, 0.0),
        Some(Point3::new(-diag, diag, 0.0)),
        tol,
    )
    .unwrap();
    assert!(
        arc_a
            .evaluate_point(&k, ivl_a.min())
            .unwrap()
            .distance(Point3::new(r, 0.0, 0.0))
            < 1e-6
    );
    assert!(
        arc_a
            .evaluate_point(&k, ivl_a.max())
            .unwrap()
            .distance(Point3::new(0.0, -r, 0.0))
            < 1e-6
    );
    assert!(
        arc_a
            .evaluate_point(&k, ivl_a.evaluate(0.5))
            .unwrap()
            .distance(Point3::new(-diag, diag, 0.0))
            < 1e-6,
        "270° arc starting on seam must keep 135° midpoint, not flip to 315°"
    );

    // 5b: Seam-crossing 270° arc: 270° -> 180° with midpoint at 45° (crosses 0°/360° seam).
    let (arc_b, ivl_b) = trim_curve_between_points(
        &k,
        &full_circle,
        circ_ivl,
        Point3::new(0.0, -r, 0.0),
        Point3::new(-r, 0.0, 0.0),
        Some(Point3::new(diag, diag, 0.0)),
        tol,
    )
    .unwrap();
    assert!(
        arc_b
            .evaluate_point(&k, ivl_b.min())
            .unwrap()
            .distance(Point3::new(0.0, -r, 0.0))
            < 1e-6
    );
    assert!(
        arc_b
            .evaluate_point(&k, ivl_b.max())
            .unwrap()
            .distance(Point3::new(-r, 0.0, 0.0))
            < 1e-6
    );
    assert!(
        arc_b
            .evaluate_point(&k, ivl_b.evaluate(0.5))
            .unwrap()
            .distance(Point3::new(diag, diag, 0.0))
            < 1e-6,
        "seam-crossing 270° arc must keep 45° midpoint, not flip to 225°"
    );
    // Verify arc length is 1.5 * pi * r (270°), not 0.5 * pi * r (90°).
    let mut chord_sum = 0.0;
    let steps = 64u32;
    for i in 0..steps {
        let p0 = arc_b
            .evaluate_point(&k, ivl_b.evaluate(f64::from(i) / f64::from(steps)))
            .unwrap();
        let p1 = arc_b
            .evaluate_point(&k, ivl_b.evaluate(f64::from(i + 1) / f64::from(steps)))
            .unwrap();
        chord_sum += p0.distance(p1);
    }
    let want_len = 1.5 * PI * r;
    assert!(
        (chord_sum - want_len).abs() < 0.05,
        "270° arc length {chord_sum} vs expected {want_len}"
    );

    // 6. Line trim projects endpoints onto the source line (never replaces it with a shifted
    //    chord) and rejects collapsed spans.
    let (line_trim, line_trim_ivl) = trim_curve_between_points(
        &k,
        &seg_ok,
        seg_ok.natural_interval(),
        Point3::new(1.0, 5.0 * tol, 0.0),
        Point3::new(9.0, 5.0 * tol, 0.0),
        None,
        tol,
    )
    .unwrap();
    let lt0 = line_trim.evaluate_point(&k, line_trim_ivl.min()).unwrap();
    let lt1 = line_trim.evaluate_point(&k, line_trim_ivl.max()).unwrap();
    assert!(
        lt0.distance(Point3::new(1.0, 0.0, 0.0)) < 1e-12
            && lt1.distance(Point3::new(9.0, 0.0, 0.0)) < 1e-12,
        "line trim must project onto source line y=0, got {lt0:?} -> {lt1:?}"
    );
    assert!(
        trim_curve_between_points(
            &k,
            &seg_ok,
            seg_ok.natural_interval(),
            Point3::new(5.0, 0.0, 0.0),
            Point3::new(5.0, 0.0, 0.0),
            None,
            tol,
        )
        .is_err(),
        "collapsed line trim must be rejected"
    );
    // A span longer than `tol` on a long line is kept: collapse is judged in model units, not
    // by the line's parameter (an 80-long `[0, 1]` line puts a 5 tol span at 6.25e-7 in `t`).
    let long = Curve::from(Line::from_points(
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(80.0, 0.0, 0.0),
        3,
    ));
    let (short, short_ivl) = trim_curve_between_points(
        &k,
        &long,
        long.natural_interval(),
        Point3::new(10.0, 0.0, 0.0),
        Point3::new(10.0 + 5.0 * tol, 0.0, 0.0),
        None,
        tol,
    )
    .unwrap();
    let s0 = short.evaluate_point(&k, short_ivl.min()).unwrap();
    let s1 = short.evaluate_point(&k, short_ivl.max()).unwrap();
    assert!(
        (s0.distance(s1) - 5.0 * tol).abs() < 1e-9,
        "{s0:?} -> {s1:?}"
    );
    assert!(trim_curve_between_points(
        &k,
        &long,
        long.natural_interval(),
        Point3::new(10.0, 0.0, 0.0),
        Point3::new(10.0 + 0.5 * tol, 0.0, 0.0),
        None,
        tol,
    )
    .is_err());
    // The branch selection judges two endpoints distinct the same way. The 80-long line joins
    // two points 12 tol apart, past the ends' budget of 10 tol: 1.5e-6 in `t`, under the 2e-6
    // a parameter bound refused (the 800-long mitre of
    // s2c_thicken_slanted_corner_keeps_a_short_free_segment_on_a_long_mitre puts its 5e-4
    // free segment at 6.25e-7). It does not join two points 12 tol apart whose feet coincide.
    let on_long = [(long.clone(), long.natural_interval())];
    let mid = Point3::new(40.0, 0.0, 0.0);
    assert!(select_curve_for_endpoints(
        &k,
        &on_long,
        Point3::new(10.0, 0.0, 0.0),
        Point3::new(10.0 + 12.0 * tol, 0.0, 0.0),
        mid,
        tol,
    )
    .unwrap()
    .is_some());
    assert!(select_curve_for_endpoints(
        &k,
        &on_long,
        Point3::new(10.0, 6.0 * tol, 0.0),
        Point3::new(10.0, -6.0 * tol, 0.0),
        mid,
        tol,
    )
    .unwrap()
    .is_none());

    // 7. Full-loop trim re-anchors a closed curve when the requested vertex sits off the seam.
    let top_v = Point3::new(0.0, r, 0.0);
    let (reanchored, re_ivl) =
        trim_curve_between_points(&k, &full_circle, circ_ivl, top_v, top_v, None, tol).unwrap();
    assert!(
        reanchored
            .evaluate_point(&k, re_ivl.min())
            .unwrap()
            .distance(top_v)
            < 1e-6,
        "re-anchored full circle must start at requested vertex"
    );
    assert!(
        reanchored
            .evaluate_point(&k, re_ivl.max())
            .unwrap()
            .distance(top_v)
            < 1e-6,
        "re-anchored full circle must end at requested vertex"
    );
    assert!(
        reanchored
            .evaluate_point(&k, re_ivl.evaluate(0.5))
            .unwrap()
            .distance(Point3::new(0.0, -r, 0.0))
            < 1e-6,
        "re-anchored full circle midpoint must be opposite requested vertex"
    );

    // 8. Two distinct points 3 tol apart on a closed curve, inside its seam's 10 tol, get the
    //    short arc between them, not the whole loop (a lamina corner's free segment between
    //    two crossings on a closed mitre, CodeRabbit on #32958): on the circle, and on its
    //    closed NURB, where the span is under the parameter bound that alone refused it.
    let closed_nurb = {
        let mut c = full_circle.clone();
        let CurveKind::Ellipse(ell) = c.kind_mut() else {
            panic!("the full circle is an ellipse");
        };
        if ell.base.gw_nurb().is_none() {
            ell.make_nurb(&k).unwrap();
        }
        Curve::from(ell.base.clone())
    };
    let half_angle = 1.5 * tol / r;
    let near = Point3::new(-r * det::sin(half_angle), r * det::cos(half_angle), 0.0);
    let far = Point3::new(r * det::sin(half_angle), r * det::cos(half_angle), 0.0);
    assert!((near.distance(far) - 3.0 * tol).abs() < 1e-9);
    let nurb_ivl = closed_nurb.natural_interval();
    let (t_near, _, _) = closest_param_on_curve(&k, &closed_nurb, nurb_ivl, near, tol).unwrap();
    let (t_far, _, _) = closest_param_on_curve(&k, &closed_nurb, nurb_ivl, far, tol).unwrap();
    assert!((t_far - t_near).abs() <= 1e-6 * (1.0 + nurb_ivl.length()));
    for closed in [&full_circle, &closed_nurb] {
        let (arc, arc_ivl) =
            trim_curve_between_points(&k, closed, closed.natural_interval(), near, far, None, tol)
                .unwrap();
        let at = |s: f64| arc.evaluate_point(&k, arc_ivl.evaluate(s)).unwrap();
        assert!(at(0.0).distance(near) < 1e-9, "{:?}", closed.kind());
        assert!(at(1.0).distance(far) < 1e-9, "{:?}", closed.kind());
        assert!(
            at(0.5).distance(top_v) < 1e-9,
            "the arc between two crossings 3 tol apart is the short one, not the loop: {:?}",
            closed.kind()
        );
    }

    // 9. The same short arc across the seam (review of #32958): each piece of it on the closed
    //    NURB is under the parameter bound, which alone dropped both and returned the loop. Both
    //    pieces longer than tol are kept, ends exact; a piece within tol is left out (the arc
    //    ends at the seam, within tol of its point); two pieces each within tol give the longer,
    //    never the loop. Both directions, on the circle and on its NURB.
    let on_circle = |turns_of_tol: f64| {
        let a = turns_of_tol * tol / r;
        Point3::new(r * det::cos(a), r * det::sin(a), 0.0)
    };
    let seam = Point3::new(r, 0.0, 0.0);
    assert!(
        closed_nurb
            .evaluate_point(&k, nurb_ivl.min())
            .unwrap()
            .distance(seam)
            < 1e-9
    );
    let param_tol = 1e-6 * (1.0 + nurb_ivl.length());
    let (t_before, _, _) =
        closest_param_on_curve(&k, &closed_nurb, nurb_ivl, on_circle(-1.5), tol).unwrap();
    let (t_after, _, _) =
        closest_param_on_curve(&k, &closed_nurb, nurb_ivl, on_circle(1.5), tol).unwrap();
    assert!(
        nurb_ivl.max() - t_before <= param_tol,
        "{t_before} in {nurb_ivl:?}"
    );
    assert!(
        t_after - nurb_ivl.min() <= param_tol,
        "{t_after} in {nurb_ivl:?}"
    );
    // (point before the seam, point after it, how near each end must be, how far from the seam
    // the arc may go)
    for (before, after, end_tol, reach) in [
        (-1.5, 1.5, 1e-9, 1.5),
        (-0.4, 2.6, 0.4 * tol, 2.6),
        (-2.6, 0.4, 0.4 * tol, 2.6),
        (-0.6, 0.6, 0.6 * tol, 0.6),
    ] {
        let (p_before, p_after) = (on_circle(before), on_circle(after));
        for (from, to) in [(p_before, p_after), (p_after, p_before)] {
            for closed in [&full_circle, &closed_nurb] {
                let case = format!("{before} to {after} tol, {:?}", closed.kind());
                let (arc, arc_ivl) = trim_curve_between_points(
                    &k,
                    closed,
                    closed.natural_interval(),
                    from,
                    to,
                    None,
                    tol,
                )
                .unwrap();
                let at = |s: f64| arc.evaluate_point(&k, arc_ivl.evaluate(s)).unwrap();
                assert!(at(0.0).distance(from) <= end_tol, "start, {case}");
                assert!(at(1.0).distance(to) <= end_tol, "end, {case}");
                for i in 0..=10 {
                    let q = at(f64::from(i) / 10.0);
                    assert!(
                        q.distance(seam) <= reach * tol * (1.0 + 1e-6),
                        "the seam-crossing arc is the short one, not the loop: {q:?}, {case}"
                    );
                }
            }
        }
    }
}

#[test]
fn s2b_classify_edge_pair_sharp_tangent_step_and_tilting_spline() {
    use offset_fixture::planar_faces_at;
    use solidcore::blend::fillet_executive::api::fillet_edges;
    use solidcore::math::Point3;
    use solidcore::offset::construction::mitres::edges::{brep_turns_sharply, classify_edge_pair};
    use solidcore::offset::construction::mitres::sheet_meets_sharply;
    use solidcore::offset::construction::mitres::sheets::build_offset_sheets;
    use solidcore::offset::construction::mitres::{MitreKind, MitreOptions, OffsetSpec, SheetSide};
    use solidcore::primitive::api_primitives::create_box;
    use solidcore::topology::brep::p4::stitch_faces;
    use solidcore::topology::edgeuse::p1 as eu1;
    use solidcore::topology::{face, loopuse};
    use std::collections::BTreeSet;

    let mut k = Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..Default::default()
    };

    // 1. Filleted box (`316`, r = 2.4, bottom open at z = 0, shelled -2):
    //    must classify Sharp (side-side/side-top), TangentSame (fillet-side), and
    //    StepWall (fillet meeting open bottom face).
    let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 10.0).unwrap();
    let bottom_edges: Vec<_> = b
        .edges()
        .iter()
        .filter(|(_, e)| {
            let c = e.curve.as_ref().unwrap();
            [e.interval.min(), e.interval.max()].into_iter().all(|u| {
                let p = c.evaluate_point(&k, u).unwrap();
                p.z.abs() < 1e-9
            })
        })
        .map(|(id, _)| id)
        .collect();
    fillet_edges(&mut k, &mut b, &bottom_edges, 2.4, 1, 1, 1.0).unwrap();
    b.refresh_cached_topology();
    let open_faces: BTreeSet<FaceId> = planar_faces_at(&k, &b, 2, 0.0).into_iter().collect();
    let opts = MitreOptions::default();
    let plan = build_offset_sheets(
        &k,
        &mut b,
        &OffsetSpec::Shell {
            thickness: -2.0,
            open_faces,
        },
        &opts,
    )
    .unwrap();
    let tol = b.tolerance();

    let (mut sharp_cnt, mut tan_same_cnt, mut step_cnt) = (0usize, 0usize, 0usize);
    let mut seen_edges = BTreeSet::new();
    for s in &plan.sheets {
        let fu = face::p2::outer_faceuse(&b, s.source_face).unwrap().unwrap();
        for lu in b.faceuse(fu).unwrap().loopuses.clone() {
            if !loopuse::is_edge_loopuse(&b, lu).unwrap() {
                continue;
            }
            for eu_a in eu1::loopuse_edgeuses(&b, lu).unwrap() {
                let Some(e_id) = eu1::edge(&b, eu_a).unwrap() else {
                    continue;
                };
                if !seen_edges.insert(e_id) {
                    continue;
                }
                let Some(eu_b) = eu1::radial(&b, eu_a).unwrap() else {
                    continue;
                };
                let Some(fb) = eu1::face(&b, eu_b).unwrap() else {
                    continue;
                };
                let sb = &plan.sheets[plan.by_face[&(fb, SheetSide::Forward)].0];
                match classify_edge_pair(&k, &mut b, eu_a, eu_b, s, sb, tol, &opts).unwrap() {
                    MitreKind::Sharp => sharp_cnt += 1,
                    MitreKind::TangentSame => tan_same_cnt += 1,
                    MitreKind::StepWall => step_cnt += 1,
                    _ => {}
                }
            }
        }
    }
    assert!(sharp_cnt >= 8, "expected sharp edges, got {sharp_cnt}");
    assert!(
        tan_same_cnt >= 4,
        "expected fillet-side TangentSame edges, got {tan_same_cnt}"
    );
    assert!(
        step_cnt >= 4,
        "expected fillet-bottom StepWall edges, got {step_cnt}"
    );

    // 2. Whole-edge tangency proof: a C2 cubic B-spline face sharing a straight edge with
    //    a plane z = 0, flat (normal == +Z) at EVERY station in
    //    {0, 0.12, 0.25, 0.34, 0.5, 0.55, 0.75, 0.78, 0.93, 1.0} while tilting inside
    //    u ∈ (0.56, 0.74). Point-sampling calls it tangent, but `classify_edge_pair`'s
    //    `curve_on_surfaces` whole-edge proof must classify it as `MitreKind::Sharp`.
    let uk = [
        0.0, 0.0, 0.0, 0.0, 0.56, 0.60, 0.65, 0.70, 0.74, 1.0, 1.0, 1.0, 1.0,
    ];
    let vk = [0.0, 0.0, 1.0, 1.0];
    let mut pw_tilt: Vec<Vec<CPoint>> = Vec::new();
    for i in 0..9 {
        let x = 10.0 * (uk[i + 1] + uk[i + 2] + uk[i + 3]) / 3.0;
        let z_lift = if i == 4 { 0.5 } else { 0.0 };
        pw_tilt.push(vec![
            CPoint::new(x, 0.0, 0.0, 1.0),
            CPoint::new(x, 5.0, z_lift, 1.0),
        ]);
    }
    let tilt_surf = Surface::from(
        BSplineSurface::from_data(8, 1, 3, 1, uk.len() - 1, 3, &pw_tilt, &uk, &vk).unwrap(),
    );
    let pw_flat = vec![
        vec![
            CPoint::new(0.0, -5.0, 0.0, 1.0),
            CPoint::new(0.0, 0.0, 0.0, 1.0),
        ],
        vec![
            CPoint::new(10.0, -5.0, 0.0, 1.0),
            CPoint::new(10.0, 0.0, 0.0, 1.0),
        ],
    ];
    let flat_surf = Surface::from(
        BSplineSurface::from_data(1, 1, 1, 1, 3, 3, &pw_flat, &[0., 0., 1., 1.], &vk).unwrap(),
    );

    let mut sewn = new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).unwrap();
    for surf in [flat_surf, tilt_surf] {
        let dom = surf.natural_uv_domain_with_nurb(&k).unwrap();
        let this_face = |f: FaceId| -> ObjectRef { notify_ref(EntityRef::Face(f)) };
        let mut state = ArenaNotifyState::new(&sewn);
        let mut env = state.env(None);
        let mut marks = Marks::default();
        let mut fenv = FaceBuildEnv {
            env: &mut env,
            marks: &mut marks,
            this_face: &this_face,
        };
        create_face_from_surface(&mut k, &mut sewn, Some(surf), &dom, &mut fenv).unwrap();
    }
    stitch_faces(&mut k, &mut sewn, 1e-5, None, true).unwrap();
    sewn.refresh_cached_topology();

    let sewn_tol = sewn.tolerance();
    for test_dist in [0.2, 0.0] {
        let plan_d = build_offset_sheets(
            &k,
            &mut sewn,
            &OffsetSpec::SolidOffset {
                distance: test_dist,
            },
            &opts,
        )
        .unwrap();
        assert_eq!(plan_d.sheets.len(), 2);
        let mut shared_found = false;
        for s in &plan_d.sheets {
            let fu = face::p2::outer_faceuse(&sewn, s.source_face)
                .unwrap()
                .unwrap();
            for lu in sewn.faceuse(fu).unwrap().loopuses.clone() {
                if !loopuse::is_edge_loopuse(&sewn, lu).unwrap() {
                    continue;
                }
                for eu_a in eu1::loopuse_edgeuses(&sewn, lu).unwrap() {
                    let Some(eu_b) = eu1::radial(&sewn, eu_a).unwrap() else {
                        continue;
                    };
                    let Some(fb) = eu1::face(&sewn, eu_b).unwrap() else {
                        continue;
                    };
                    if fb == s.source_face {
                        continue;
                    }
                    let sb = &plan_d.sheets[plan_d.by_face[&(fb, SheetSide::Forward)].0];
                    let kind =
                        classify_edge_pair(&k, &mut sewn, eu_a, eu_b, s, sb, sewn_tol, &opts)
                            .unwrap();
                    assert_eq!(
                        kind,
                        MitreKind::Sharp,
                        "spline tilting between stations must be classified as Sharp at d={test_dist}"
                    );
                    shared_found = true;
                }
            }
        }
        assert!(shared_found, "stitched faces must share the straight edge");
    }

    // tangency-labs/solidcraft#32027: the joined sheet offset's question "does this sheet
    // turn sharply?" must not stop at the sampled test, which this face passes (flat at every
    // station); the whole-edge proof finds the tilt, on either side.
    assert!(!brep_turns_sharply(&k, &mut sewn, opts.tangency_tol_rad).unwrap());
    for d in [0.2, -0.2] {
        assert!(
            sheet_meets_sharply(&k, &mut sewn, d, &opts).unwrap(),
            "by {d}: the tilt between stations is a sharp edge"
        );
    }
}

#[test]
fn s2b_sharp_mitre_curves_and_certified_offset_edges() {
    use solidcore::curve::curve::{Curve, CurveKind};
    use solidcore::math::Point3;
    use solidcore::offset::construction::mitres::edges::{
        is_lamina_edge, offset_edge_curve, sharp_mitre_curves,
    };
    use solidcore::offset::construction::mitres::sheets::{
        build_offset_sheets, sheet_displacement_normal_at,
    };
    use solidcore::offset::construction::mitres::{MitreOptions, OffsetSpec, SheetSide};
    use solidcore::offset::curve_on_surfaces::curve_on_surfaces;
    use solidcore::primitive::api_primitives::create_cylinder;
    use solidcore::surface::offset_surface::{OffsetSurface, SS_UNKNOWN};
    use solidcore::surface::surface::p2::SurfaceKind;
    use solidcore::topology::edgeuse::p1 as eu1;
    use solidcore::topology::{face, loopuse};

    let mut k = Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..Default::default()
    };
    let opts = MitreOptions::default();

    // 1. Cylinder r=10 h=20 offset -2: sharp mitre between top cap (z=18) and lateral wall
    //    (r=8) produces an exact radius-8 circle at z=18, and `offset_edge_curve` on the
    //    circular rim returns an exact radius-8 circle (`tolerance == 0.0`).
    let mut cyl = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 20.0).unwrap();
    cyl.refresh_cached_topology();
    let cyl_tol = cyl.tolerance();
    let cyl_plan = build_offset_sheets(
        &k,
        &mut cyl,
        &OffsetSpec::SolidOffset { distance: -2.0 },
        &opts,
    )
    .unwrap();
    let side_sheet = cyl_plan
        .sheets
        .iter()
        .find(|s| matches!(s.base_surface.kind(), SurfaceKind::Cone(_)))
        .expect("cylinder side sheet");
    let top_sheet = cyl_plan
        .sheets
        .iter()
        .find(|s| {
            matches!(s.base_surface.kind(), SurfaceKind::Plane(_))
                && s.base_surface
                    .evaluate_point(
                        &k,
                        s.base_surface
                            .natural_uv_domain_with_nurb(&k)
                            .unwrap()
                            .mid(),
                    )
                    .unwrap()
                    .z
                    > 10.0
        })
        .expect("cylinder top cap sheet");
    let branches = sharp_mitre_curves(
        &k,
        side_sheet,
        top_sheet,
        Point3::new(8.0, 0.0, 18.0),
        20.0,
        cyl_tol,
        &opts,
    )
    .unwrap();
    assert!(!branches.is_empty());
    let (ref mitre_c, mitre_ivl) = branches[0];
    for frac in [0.0, 0.25, 0.5, 0.75] {
        let p = mitre_c
            .evaluate_point(&k, mitre_ivl.evaluate(frac))
            .unwrap();
        let rad = (p.x * p.x + p.y * p.y).sqrt();
        assert!((rad - 8.0).abs() < 1e-6, "mitre radius {rad} vs 8.0");
        assert!((p.z - 18.0).abs() < 1e-6, "mitre z {} vs 18.0", p.z);
    }
    assert!(curve_on_surfaces(
        &k,
        mitre_c,
        mitre_ivl,
        [&side_sheet.base_surface, &top_sheet.base_surface],
        cyl_tol,
    )
    .unwrap());

    // Exact coaxial offset circle on the lateral face rim (edge interval != [0,1] on circles!).
    let side_fu = face::p2::outer_faceuse(&cyl, side_sheet.source_face)
        .unwrap()
        .unwrap();
    let mut checked_rim = false;
    for lu in cyl.faceuse(side_fu).unwrap().loopuses.clone() {
        if !loopuse::is_edge_loopuse(&cyl, lu).unwrap() {
            continue;
        }
        for eu in eu1::loopuse_edgeuses(&cyl, lu).unwrap() {
            let e_id = eu1::edge(&cyl, eu).unwrap().unwrap();
            if !matches!(
                cyl.edge(e_id).unwrap().curve.as_ref().unwrap().kind(),
                CurveKind::Ellipse(_)
            ) {
                continue;
            }
            let off = offset_edge_curve(&k, &mut cyl, eu, side_sheet, cyl_tol).unwrap();
            assert_eq!(off.tolerance, 0.0);
            let CurveKind::Ellipse(ell) = off.curve.kind() else {
                panic!("offset of circular rim must stay an exact Ellipse/Circle");
            };
            assert!(
                (ell.radius_x - 8.0).abs() < 1e-9,
                "offset rim radius {} vs 8.0",
                ell.radius_x
            );
            checked_rim = true;
        }
    }
    assert!(checked_rim, "must test circular rim offset_edge_curve");

    // 2. Parabolic sheet (1-span and 2-span) thickened (-1, 1): every lamina edge's offset
    //    curve is certified <= tol, curved boundary rails are smooth (degree > 1, never
    //    polylines), satisfy `distance_to_arc == 1.0`, and pass `curve_on_surfaces` against
    //    the exact `OffsetSurface(S, d)`.
    for two_spans in [false, true] {
        let mut sheet = parabola_sheet(&mut k, two_spans);
        let tol = sheet.tolerance();
        let plan = build_offset_sheets(
            &k,
            &mut sheet,
            &OffsetSpec::Thicken { d1: -1.0, d2: 1.0 },
            &opts,
        )
        .unwrap();
        assert_eq!(plan.sheets.len(), 2);
        let mut curved_checked = 0usize;
        let mut straight_checked = 0usize;
        for s in &plan.sheets {
            let def = s
                .base_surface
                .offset_definition()
                .expect("parabola sheet keeps OffsetDefinition");
            let exact_off = Surface::from(
                OffsetSurface::new(&k, def.distance(), def.base().clone(), true, SS_UNKNOWN)
                    .unwrap(),
            );
            let fu = face::p2::outer_faceuse(&sheet, s.source_face)
                .unwrap()
                .unwrap();
            for lu in sheet.faceuse(fu).unwrap().loopuses.clone() {
                if !loopuse::is_edge_loopuse(&sheet, lu).unwrap() {
                    continue;
                }
                for eu in eu1::loopuse_edgeuses(&sheet, lu).unwrap() {
                    assert!(is_lamina_edge(&sheet, eu).unwrap());
                    let off = offset_edge_curve(&k, &mut sheet, eu, s, tol).unwrap();
                    assert!(
                        off.tolerance <= tol,
                        "offset edge tolerance {} > {tol}",
                        off.tolerance
                    );
                    assert!(
                        curve_on_surfaces(
                            &k,
                            &off.curve,
                            off.interval,
                            [&exact_off, &exact_off],
                            tol,
                        )
                        .unwrap(),
                        "offset edge must be proved on exact OffsetSurface (two_spans={two_spans})"
                    );
                    // Verify traversal endpoints match the displaced edgeuse endpoints, and
                    // check curved parabolic boundary edges stay at their source z height.
                    let e_id = eu1::edge(&sheet, eu).unwrap().unwrap();
                    let src_e = sheet.edge(e_id).unwrap();
                    let src_c = src_e.curve.as_ref().unwrap();
                    let src_ivl = src_e.interval;
                    let (t_src0, t_src1) = if matches!(
                        eu1::orientation(&sheet, eu).unwrap(),
                        solidcore::nurbs::b_spline_surface_n_lib::p2::OrientType::Same
                    ) {
                        (src_ivl.min(), src_ivl.max())
                    } else {
                        (src_ivl.max(), src_ivl.min())
                    };
                    let src_p0 = src_c.evaluate_point(&k, t_src0).unwrap();
                    let src_p1 = src_c.evaluate_point(&k, t_src1).unwrap();
                    let n0 = sheet_displacement_normal_at(&k, s, src_p0, tol).unwrap();
                    let n1 = sheet_displacement_normal_at(&k, s, src_p1, tol).unwrap();
                    let exp_p0 = src_p0 + n0 * s.displacement;
                    let exp_p1 = src_p1 + n1 * s.displacement;
                    let off_p0 = off.curve.evaluate_point(&k, off.interval.min()).unwrap();
                    let off_p1 = off.curve.evaluate_point(&k, off.interval.max()).unwrap();
                    assert!(
                        off_p0.distance(exp_p0) <= tol && off_p1.distance(exp_p1) <= tol,
                        "offset rail endpoints ({off_p0:?}, {off_p1:?}) must match displaced edgeuse endpoints ({exp_p0:?}, {exp_p1:?})"
                    );
                    let const_z = ((src_p0.z - src_p1.z).abs() < 1e-9).then_some(src_p0.z);
                    match off.curve.kind() {
                        CurveKind::BSpline(bsp) => {
                            assert!(
                                bsp.degree().unwrap() >= 2,
                                "curved offset rail must be smooth (degree >= 2), not a degree-1 polyline"
                            );
                            for i in 0..=16 {
                                let p = off
                                    .curve
                                    .evaluate_point(&k, off.interval.evaluate(f64::from(i) / 16.0))
                                    .unwrap();
                                let err = (distance_to_arc(p.x, p.y) - 1.0).abs();
                                assert!(
                                    err <= tol,
                                    "parabolic offset rail off distance 1 by {err} (two_spans={two_spans})"
                                );
                                if let Some(z_want) = const_z {
                                    assert!(
                                        (p.z - z_want).abs() <= tol,
                                        "parabolic offset rail drifted from z={z_want} to {} (two_spans={two_spans})",
                                        p.z
                                    );
                                }
                            }
                            curved_checked += 1;
                        }
                        CurveKind::Line(_) => {
                            for i in 0..=16 {
                                let p = off
                                    .curve
                                    .evaluate_point(&k, off.interval.evaluate(f64::from(i) / 16.0))
                                    .unwrap();
                                let err = (distance_to_arc(p.x, p.y) - 1.0).abs();
                                assert!(
                                    err <= tol,
                                    "straight offset rail off distance 1 by {err} (two_spans={two_spans})"
                                );
                            }
                            straight_checked += 1;
                        }
                        other => panic!(
                            "unexpected parabolic offset lamina curve kind (two_spans={two_spans}): {other:?}"
                        ),
                    }
                }
            }
        }
        assert_eq!(
            (curved_checked, straight_checked),
            (4, 4),
            "2 sides * (2 parabolic + 2 straight) lamina edges must be checked (two_spans={two_spans})"
        );
        let _ = SheetSide::Forward;
    }

    // 3. Whole-interval iso-line & pcurve guard on an S1 B-spline sheet: a spline edge lying
    //    exactly on `parabola_sheet` that sits on the `v = 0` iso-line at EVERY station in
    //    `{0, 0.25, 0.5, 0.75, 1.0}` while bulging strictly off `v = 0` in `(0.56, 0.74)` must
    //    NOT be certified as the flat `v = 0` iso-curve when a stale flat 2D pcurve is attached
    //    (`OffsetFailure::NotCertified`), and when the consistent wavy 2D pcurve IS attached it
    //    must certify the actual bulging offset curve on the exact `OffsetSurface`.
    let mut wavy = parabola_sheet(&mut k, false);
    let wavy_tol = wavy.tolerance();
    let wavy_plan = build_offset_sheets(
        &k,
        &mut wavy,
        &OffsetSpec::SolidOffset { distance: 1.0 },
        &opts,
    )
    .unwrap();
    let wavy_sheet = &wavy_plan.sheets[0];
    let wavy_fu = face::p2::outer_faceuse(&wavy, wavy_sheet.source_face)
        .unwrap()
        .unwrap();
    let mut v0_eu = None;
    for lu in wavy.faceuse(wavy_fu).unwrap().loopuses.clone() {
        if !loopuse::is_edge_loopuse(&wavy, lu).unwrap() {
            continue;
        }
        for eu in eu1::loopuse_edgeuses(&wavy, lu).unwrap() {
            let e_id = eu1::edge(&wavy, eu).unwrap().unwrap();
            let e = wavy.edge(e_id).unwrap();
            let c = e.curve.as_ref().unwrap();
            let p0 = c.evaluate_point(&k, e.interval.min()).unwrap();
            let p1 = c.evaluate_point(&k, e.interval.max()).unwrap();
            if p0.z.abs() < 1e-9 && p1.z.abs() < 1e-9 {
                v0_eu = Some((eu, e_id, p0.x > p1.x));
                break;
            }
        }
    }
    let (v0_eu, v0_edge_id, reverse_wavy) = v0_eu.expect("parabola_sheet v = 0 edge");

    // Marsden-identity cubic B-spline lying identically on `parabola_sheet`:
    // x(t) = -10 + 20t, y(t) = 20 t (1 - t), z(t) = 4.0 * N_{4,3}(t) with support (0.56, 0.74).
    let wk = [
        0.0, 0.0, 0.0, 0.0, 0.56, 0.60, 0.65, 0.70, 0.74, 1.0, 1.0, 1.0, 1.0,
    ];
    let mut w_pts_3d = Vec::with_capacity(9);
    let mut w_pts_2d = Vec::with_capacity(9);
    for i in 0..9 {
        let u_i = (wk[i + 1] + wk[i + 2] + wk[i + 3]) / 3.0;
        let u2_i = (wk[i + 1] * wk[i + 2] + wk[i + 2] * wk[i + 3] + wk[i + 3] * wk[i + 1]) / 3.0;
        let v_i = if i == 4 { 0.2 } else { 0.0 };
        w_pts_3d.push(CPoint::new(
            -10.0 + 20.0 * u_i,
            20.0 * (u_i - u2_i),
            20.0 * v_i,
            1.0,
        ));
        w_pts_2d.push(CPoint::new(u_i, v_i, 0.0, 1.0));
    }
    let mut wavy_3d = Curve::from(
        solidcore::nurbs::b_spline_curve::p1::BSplineCurve::from_data(
            3,
            8,
            wk.len() - 1,
            3,
            &w_pts_3d,
            &wk,
        )
        .unwrap(),
    );
    let mut wavy_2d = Curve::from(
        solidcore::nurbs::b_spline_curve::p1::BSplineCurve::from_data(
            2,
            8,
            wk.len() - 1,
            3,
            &w_pts_2d,
            &wk,
        )
        .unwrap(),
    );
    if reverse_wavy {
        let iv3 = wavy_3d.natural_interval();
        wavy_3d.reverse_parameterization(&k, &iv3).unwrap();
        let iv2 = wavy_2d.natural_interval();
        wavy_2d.reverse_parameterization(&k, &iv2).unwrap();
    }
    // Sanity-check fixture: on v = 0 (z = 0) at all 5 stations, bulges off v = 0 at t = 0.65,
    // and stays identically on the parabolic surface everywhere.
    let w_ivl = wavy_3d.natural_interval();
    for s in [0.0, 0.25, 0.5, 0.75, 1.0] {
        let p = wavy_3d.evaluate_point(&k, w_ivl.evaluate(s)).unwrap();
        assert!(
            p.z.abs() < 1e-12,
            "station s={s} must sit on z=0, got {}",
            p.z
        );
    }
    let bulge_s = if reverse_wavy { 0.35 } else { 0.65 };
    let p_bulge = wavy_3d.evaluate_point(&k, w_ivl.evaluate(bulge_s)).unwrap();
    assert!(p_bulge.z > 1.0, "bulge must leave z=0, got z={}", p_bulge.z);
    let y_on_parabola = 5.0 - p_bulge.x * p_bulge.x / 20.0;
    assert!(
        (p_bulge.y - y_on_parabola).abs() < 1e-12,
        "bulge must lie exactly on parabola_sheet"
    );

    // Replace the 3D edge curve while leaving the flat iso 2D pcurve first (tests 3D guard),
    // then also attach the consistent wavy 2D pcurve (tests pcurve convex-hull guard).
    {
        let e_mut = wavy.edge_mut(v0_edge_id).unwrap();
        e_mut.interval = w_ivl;
        e_mut.curve = Some(wavy_3d);
    }
    let stale_pcurve_err = offset_edge_curve(&k, &mut wavy, v0_eu, wavy_sheet, wavy_tol)
        .expect_err("wavy spline leaving v=0 between stations must not certify as flat iso-curve");
    assert!(
        matches!(
            stale_pcurve_err.failure().map(|f| &f.reason),
            Some(Reason::Offset(OffsetFailure::NotCertified { .. }))
        ),
        "expected OffsetFailure::NotCertified (stale pcurve), got {stale_pcurve_err:?}"
    );
    wavy.edgeuse_mut(v0_eu).unwrap().uv_trim_curve = Some(wavy_2d);
    let wavy_off = offset_edge_curve(&k, &mut wavy, v0_eu, wavy_sheet, wavy_tol)
        .expect("wavy spline with consistent wavy pcurve certifies via OffsetSurface");
    let max_z = (0..=20)
        .map(|i| {
            wavy_off
                .curve
                .evaluate_point(&k, wavy_off.interval.evaluate(f64::from(i) / 20.0))
                .unwrap()
                .z
        })
        .fold(0.0_f64, f64::max);
    assert!(
        max_z > 1.0,
        "certified wavy offset curve must bulge off z=0 (got max_z={max_z})"
    );
    let exact_off = Surface::from(
        OffsetSurface::new(
            &k,
            wavy_sheet.displacement,
            wavy_sheet.source_surface.clone(),
            true,
            SS_UNKNOWN,
        )
        .unwrap(),
    );
    assert!(
        curve_on_surfaces(
            &k,
            &wavy_off.curve,
            wavy_off.interval,
            [&exact_off, &exact_off],
            wavy_off.tolerance,
        )
        .unwrap(),
        "certified wavy offset curve must lie on exact OffsetSurface within {}",
        wavy_off.tolerance
    );
}

#[test]
fn s2b_unified_step_walls_preserve_exact_conics_and_analytic_recognition() {
    use solidcore::curve::curve::Curve;
    use solidcore::curve::ellipse::{Ellipse, EllipseOptions};
    use solidcore::geom::extent1d::Extent1d;
    use solidcore::math::{Point3, Vec3};
    use solidcore::offset::construction::mitres::edges::{
        build_step_wall_surface, offset_edge_curve,
    };
    use solidcore::offset::construction::mitres::sheets::build_offset_sheets;
    use solidcore::offset::construction::mitres::{MitreOptions, OffsetSpec, SheetSide};
    use solidcore::offset::curve_on_surfaces::curve_on_surfaces;
    use solidcore::surface::surface::p2::SurfaceKind;
    use solidcore::topology::edgeuse::p1 as eu1;
    use solidcore::topology::{face, loopuse};

    let mut k = Kernel::default();

    // 1. Thickened planar disk: full circular rails (r = 10 at z = 0 and z = 3) must keep
    //    their exact rational circular NURB form (no 32-chord discretization) and recognize an
    //    exact radius-10 cylinder whose surface proves both circles via `curve_on_surfaces`.
    let c0 = Curve::from(
        Ellipse::new_circle(
            &k,
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Extent1d::from_min_max(0.0, 360.0),
            10.0,
            &EllipseOptions::default(),
        )
        .unwrap(),
    );
    let c1 = Curve::from(
        Ellipse::new_circle(
            &k,
            Point3::new(0.0, 0.0, 3.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Extent1d::from_min_max(0.0, 360.0),
            10.0,
            &EllipseOptions::default(),
        )
        .unwrap(),
    );
    let wall = build_step_wall_surface(
        &k,
        &c0,
        c0.natural_interval(),
        &c1,
        c1.natural_interval(),
        1e-6,
    )
    .unwrap()
    .surface;
    let SurfaceKind::Cone(cyl) = wall.kind() else {
        panic!("step wall between coaxial circles must recognize an exact cylinder");
    };
    assert!(cyl.is_cylinder());
    assert!((cyl.bot_radius() - 10.0).abs() < 1e-12);
    assert!((cyl.height(&k).unwrap() - 3.0).abs() < 1e-12);
    // Prove both circular rails lie on the exact rational NURB of the cylindrical step wall
    // (no chordal approximation).
    let wall_nurb = Surface::from(
        solidcore::topology::brep::p3::with_nurb(&k, &wall)
            .unwrap()
            .unwrap()
            .into_owned(),
    );
    assert!(curve_on_surfaces(
        &k,
        &c0,
        c0.natural_interval(),
        [&wall_nurb, &wall_nurb],
        1e-6
    )
    .unwrap());
    assert!(curve_on_surfaces(
        &k,
        &c1,
        c1.natural_interval(),
        [&wall_nurb, &wall_nurb],
        1e-6
    )
    .unwrap());

    // 2. Partial 270° circular arc rails (r = 8 at z = 0 and z = 2) also stay exact.
    let a0 = Curve::from(
        Ellipse::new_circle(
            &k,
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Extent1d::from_min_max(0.0, 270.0),
            8.0,
            &EllipseOptions::default(),
        )
        .unwrap(),
    );
    let a1 = Curve::from(
        Ellipse::new_circle(
            &k,
            Point3::new(0.0, 0.0, 2.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Extent1d::from_min_max(0.0, 270.0),
            8.0,
            &EllipseOptions::default(),
        )
        .unwrap(),
    );
    let arc_wall = build_step_wall_surface(
        &k,
        &a0,
        a0.natural_interval(),
        &a1,
        a1.natural_interval(),
        1e-6,
    )
    .unwrap()
    .surface;
    let arc_wall_nurb = Surface::from(
        solidcore::topology::brep::p3::with_nurb(&k, &arc_wall)
            .unwrap()
            .unwrap()
            .into_owned(),
    );
    assert!(curve_on_surfaces(
        &k,
        &a0,
        a0.natural_interval(),
        [&arc_wall_nurb, &arc_wall_nurb],
        1e-6
    )
    .unwrap());
    assert!(curve_on_surfaces(
        &k,
        &a1,
        a1.natural_interval(),
        [&arc_wall_nurb, &arc_wall_nurb],
        1e-6
    )
    .unwrap());

    // 3. Parabolic thicken step wall at z = 0 between certified rails d1 = -1 and d2 = 1:
    //    recognizes an exact Plane at z = 0 containing both rails within tolerance.
    let mut sheet = parabola_sheet(&mut k, false);
    let tol = sheet.tolerance();
    let plan = build_offset_sheets(
        &k,
        &mut sheet,
        &OffsetSpec::Thicken { d1: -1.0, d2: 1.0 },
        &MitreOptions::default(),
    )
    .unwrap();
    let fwd = plan
        .sheets
        .iter()
        .find(|s| s.side == SheetSide::Forward)
        .unwrap();
    let rev = plan
        .sheets
        .iter()
        .find(|s| s.side == SheetSide::Reversed)
        .unwrap();
    let fu = face::p2::outer_faceuse(&sheet, fwd.source_face)
        .unwrap()
        .unwrap();
    let mut z0_eu = None;
    for lu in sheet.faceuse(fu).unwrap().loopuses.clone() {
        if !loopuse::is_edge_loopuse(&sheet, lu).unwrap() {
            continue;
        }
        for eu in eu1::loopuse_edgeuses(&sheet, lu).unwrap() {
            let e_id = eu1::edge(&sheet, eu).unwrap().unwrap();
            let c = sheet.edge(e_id).unwrap().curve.as_ref().unwrap();
            let ivl = sheet.edge(e_id).unwrap().interval;
            let p0 = c.evaluate_point(&k, ivl.min()).unwrap();
            let p1 = c.evaluate_point(&k, ivl.max()).unwrap();
            if p0.z.abs() < 1e-9 && p1.z.abs() < 1e-9 {
                z0_eu = Some(eu);
                break;
            }
        }
    }
    let eu = z0_eu.expect("parabola sheet z = 0 boundary edge");
    let r_fwd = offset_edge_curve(&k, &mut sheet, eu, fwd, tol).unwrap();
    let r_rev = offset_edge_curve(&k, &mut sheet, eu, rev, tol).unwrap();
    let p_wall = build_step_wall_surface(
        &k,
        &r_fwd.curve,
        r_fwd.interval,
        &r_rev.curve,
        r_rev.interval,
        tol,
    )
    .unwrap()
    .surface;
    // Verify the parabolic thicken end step wall lies identically in the plane z = 0 and
    // proves both certified offset rails via `curve_on_surfaces`.
    let p_dom = p_wall.natural_uv_domain_with_nurb(&k).unwrap();
    for i in 0..=8 {
        for j in 0..=4 {
            let uv = solidcore::math::Point2::new(
                p_dom.min().x + (p_dom.max().x - p_dom.min().x) * f64::from(i) / 8.0,
                p_dom.min().y + (p_dom.max().y - p_dom.min().y) * f64::from(j) / 4.0,
            );
            let p = p_wall.evaluate_point(&k, uv).unwrap();
            assert!(
                p.z.abs() < 1e-12,
                "parabolic thicken end step wall must lie in z = 0, got z = {}",
                p.z
            );
        }
    }
    assert!(curve_on_surfaces(&k, &r_fwd.curve, r_fwd.interval, [&p_wall, &p_wall], tol).unwrap());
    assert!(curve_on_surfaces(&k, &r_rev.curve, r_rev.interval, [&p_wall, &p_wall], tol).unwrap());

    // 4. Rotated-seam closed circular rails (c0 starts at +X, c1_rot starts 180° away at -X):
    //    build_step_wall_surface must align the closed rail seams before ruling, recognizing
    //    an untwisted exact radius-10 cylinder that proves both rails.
    let c1_rot = Curve::from(
        Ellipse::new_circle(
            &k,
            Point3::new(0.0, 0.0, 3.0),
            Vec3::new(-1.0, 0.0, 0.0),
            Vec3::new(0.0, -1.0, 0.0),
            Extent1d::from_min_max(0.0, 360.0),
            10.0,
            &EllipseOptions::default(),
        )
        .unwrap(),
    );
    let aligned_wall = build_step_wall_surface(
        &k,
        &c0,
        c0.natural_interval(),
        &c1_rot,
        c1_rot.natural_interval(),
        1e-6,
    )
    .unwrap()
    .surface;
    let SurfaceKind::Cone(aligned_cyl) = aligned_wall.kind() else {
        panic!("rotated-seam circular rails must align and recognize an exact cylinder");
    };
    assert!(aligned_cyl.is_cylinder());
    assert!((aligned_cyl.bot_radius() - 10.0).abs() < 1e-12);
    let aligned_nurb = Surface::from(
        solidcore::topology::brep::p3::with_nurb(&k, &aligned_wall)
            .unwrap()
            .unwrap()
            .into_owned(),
    );
    assert!(curve_on_surfaces(
        &k,
        &c0,
        c0.natural_interval(),
        [&aligned_nurb, &aligned_nurb],
        1e-6
    )
    .unwrap());
    assert!(curve_on_surfaces(
        &k,
        &c1_rot,
        c1_rot.natural_interval(),
        [&aligned_nurb, &aligned_nurb],
        1e-6
    )
    .unwrap());

    // 5. Analytic recognition guard: a localized out-of-plane bump strictly inside (0.12, 0.24)
    //    (invisible to coarse 4x4 grids) must NOT be collapsed to a flat Plane; the exact ruled
    //    BSplineSurface must be preserved and prove both rails via `curve_on_surfaces`.
    let bump_knots = [
        0.0, 0.0, 0.0, 0.0, 0.12, 0.15, 0.18, 0.21, 0.24, 1.0, 1.0, 1.0, 1.0,
    ];
    let mut bump_pts = Vec::with_capacity(9);
    let mut flat_pts = Vec::with_capacity(9);
    for i in 0..9 {
        let x = 10.0 * (bump_knots[i + 1] + bump_knots[i + 2] + bump_knots[i + 3]) / 3.0;
        let z = if i == 4 { 0.5 } else { 0.0 };
        bump_pts.push(CPoint::new(x, 0.0, z, 1.0));
        flat_pts.push(CPoint::new(x, 4.0, 0.0, 1.0));
    }
    let bump_rail = Curve::from(
        solidcore::nurbs::b_spline_curve::p1::BSplineCurve::from_data(
            3,
            8,
            bump_knots.len() - 1,
            3,
            &bump_pts,
            &bump_knots,
        )
        .unwrap(),
    );
    let flat_rail = Curve::from(
        solidcore::nurbs::b_spline_curve::p1::BSplineCurve::from_data(
            3,
            8,
            bump_knots.len() - 1,
            3,
            &flat_pts,
            &bump_knots,
        )
        .unwrap(),
    );
    let bump_wall = build_step_wall_surface(
        &k,
        &bump_rail,
        bump_rail.natural_interval(),
        &flat_rail,
        flat_rail.natural_interval(),
        1e-5,
    )
    .unwrap()
    .surface;
    assert!(
        !matches!(bump_wall.kind(), SurfaceKind::Plane(_)),
        "localized out-of-plane bump on rail must not collapse to a flat Plane"
    );
    assert!(curve_on_surfaces(
        &k,
        &bump_rail,
        bump_rail.natural_interval(),
        [&bump_wall, &bump_wall],
        1e-5,
    )
    .unwrap());
    assert!(curve_on_surfaces(
        &k,
        &flat_rail,
        flat_rail.natural_interval(),
        [&bump_wall, &bump_wall],
        1e-5,
    )
    .unwrap());

    // 6. Rotated-seam + opposite-winding closed circle aligns seam and reverses winding;
    //    closed-vs-open rail mismatch is refused.
    let c1_rot_rev = Curve::from(
        Ellipse::new_circle(
            &k,
            Point3::new(0.0, 0.0, 3.0),
            Vec3::new(-1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Extent1d::from_min_max(0.0, 360.0),
            10.0,
            &EllipseOptions::default(),
        )
        .unwrap(),
    );
    let rev_wall = build_step_wall_surface(
        &k,
        &c0,
        c0.natural_interval(),
        &c1_rot_rev,
        c1_rot_rev.natural_interval(),
        1e-6,
    )
    .unwrap()
    .surface;
    let SurfaceKind::Cone(rev_cyl) = rev_wall.kind() else {
        panic!("opposite-winding rotated-seam circles must align and recognize an exact cylinder");
    };
    assert!(rev_cyl.is_cylinder());
    assert!((rev_cyl.bot_radius() - 10.0).abs() < 1e-12);
    assert!(
        build_step_wall_surface(
            &k,
            &c0,
            c0.natural_interval(),
            &a0,
            a0.natural_interval(),
            1e-6,
        )
        .is_err(),
        "closed-vs-open step-wall rail mismatch must be refused"
    );
}

/// A step-wall rail whose ends meet only because it is shorter than the seam test (10 `tol`)
/// has collapsed to a point, and is said so; a closed circle beside an open arc is still a
/// closed rail beside an open one.
#[test]
fn s2b_a_collapsed_step_wall_rail_is_said_collapsed_not_closed() {
    use solidcore::curve::curve::Curve;
    use solidcore::curve::ellipse::{Ellipse, EllipseOptions};
    use solidcore::curve::line::Line;
    use solidcore::geom::extent1d::Extent1d;
    use solidcore::math::{Point3, Vec3};
    use solidcore::offset::construction::mitres::edges::{
        build_step_wall_surface, STEP_WALL_RAIL_COLLAPSED,
    };
    let k = Kernel::default();
    let tol = 1e-5;
    let why = |a: &Curve, b: &Curve| {
        let e = build_step_wall_surface(&k, a, a.natural_interval(), b, b.natural_interval(), tol)
            .unwrap_err();
        match e.offset_failure() {
            Some(OffsetFailure::Defect { why }) => *why,
            _ => panic!("a defect: {e:?}"),
        }
    };
    let p = Point3::new;
    let open = Curve::from(Line::from_points(p(0.0, 0.0, 40.0), p(50.0, 0.0, 40.0), 3));
    // 5.3e-5 long, as leg a's free edge moved 2.2e-5 past its limit (the L at 45° by -20.7107)
    let point = Curve::from(Line::from_points(
        p(50.0, 20.0, 40.0),
        p(50.0 - 5.3e-5, 20.0, 40.0),
        3,
    ));
    assert_eq!(why(&open, &point), STEP_WALL_RAIL_COLLAPSED);
    assert_eq!(why(&point, &open), STEP_WALL_RAIL_COLLAPSED);
    let circle = Curve::from(
        Ellipse::new_circle(
            &k,
            p(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(1.0, 0.0, 0.0),
            Extent1d::from_min_max(0.0, 360.0),
            10.0,
            &EllipseOptions::default(),
        )
        .unwrap(),
    );
    assert_eq!(
        why(&circle, &open),
        "step-wall rails must either both be closed or both be open"
    );
}

// ---- Stage S2 part (c): per-vertex mitre graphs and full Σ assembly (#13827) ----

#[test]
fn s2c_box_shell_and_solid_offset_close_exactly() {
    use offset_fixture::planar_faces_at;
    use solidcore::math::Point3;
    use solidcore::offset::construction::mitres::{
        build_raw_offset_surface, MitreOptions, OffsetSpec,
    };
    use solidcore::primitive::api_primitives::create_box;
    use std::collections::BTreeSet;

    let mut k = Kernel::default();
    let mut body = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 10.0).unwrap();
    body.refresh_cached_topology();

    // 1. Closed inward shell by -2.0: 6 sheets, 12 edges, 8 vertices on [2, 38] x [2, 28] x [2, 8].
    let closed_spec = OffsetSpec::Shell {
        thickness: -2.0,
        open_faces: BTreeSet::new(),
    };
    let raw =
        build_raw_offset_surface(&k, &mut body, &closed_spec, &MitreOptions::default()).unwrap();
    let report = raw.verify_closed(&k).unwrap();
    assert!(
        report.is_closed(),
        "closed shell defects: {:?}",
        report.defects
    );
    assert_eq!(raw.sheets.len(), 6);
    assert_eq!(raw.edges.len(), 12);
    assert_eq!(raw.vertices.len(), 8);
    assert!(
        report.max_endpoint_gap < 1e-9,
        "gap {}",
        report.max_endpoint_gap
    );

    let (mut min_x, mut max_x) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut min_y, mut max_y) = (f64::INFINITY, f64::NEG_INFINITY);
    let (mut min_z, mut max_z) = (f64::INFINITY, f64::NEG_INFINITY);
    for v in &raw.vertices {
        min_x = min_x.min(v.point.x);
        max_x = max_x.max(v.point.x);
        min_y = min_y.min(v.point.y);
        max_y = max_y.max(v.point.y);
        min_z = min_z.min(v.point.z);
        max_z = max_z.max(v.point.z);
    }
    assert!((min_x - 2.0).abs() < 1e-9 && (max_x - 38.0).abs() < 1e-9);
    assert!((min_y - 2.0).abs() < 1e-9 && (max_y - 28.0).abs() < 1e-9);
    assert!((min_z - 2.0).abs() < 1e-9 && (max_z - 8.0).abs() < 1e-9);

    // 2. Open-top inward shell by -2.0: top stays at z = 10, bottom at z = 2.
    let top = planar_faces_at(&k, &body, 2, 10.0);
    assert_eq!(top.len(), 1);
    let open_spec = OffsetSpec::Shell {
        thickness: -2.0,
        open_faces: top.into_iter().collect(),
    };
    let raw_open =
        build_raw_offset_surface(&k, &mut body, &open_spec, &MitreOptions::default()).unwrap();
    let rep_open = raw_open.verify_closed(&k).unwrap();
    assert!(
        rep_open.is_closed(),
        "open shell defects: {:?}",
        rep_open.defects
    );
    let max_open_z = raw_open
        .vertices
        .iter()
        .map(|v| v.point.z)
        .fold(f64::NEG_INFINITY, f64::max);
    let min_open_z = raw_open
        .vertices
        .iter()
        .map(|v| v.point.z)
        .fold(f64::INFINITY, f64::min);
    assert!((max_open_z - 10.0).abs() < 1e-9 && (min_open_z - 2.0).abs() < 1e-9);

    // 3. Outward solid offset by +2.0: vertices on [-2, 42] x [-2, 32] x [-2, 12].
    let out_spec = OffsetSpec::SolidOffset { distance: 2.0 };
    let raw_out =
        build_raw_offset_surface(&k, &mut body, &out_spec, &MitreOptions::default()).unwrap();
    let rep_out = raw_out.verify_closed(&k).unwrap();
    assert!(
        rep_out.is_closed(),
        "outward offset defects: {:?}",
        rep_out.defects
    );
    let min_out_x = raw_out
        .vertices
        .iter()
        .map(|v| v.point.x)
        .fold(f64::INFINITY, f64::min);
    let max_out_x = raw_out
        .vertices
        .iter()
        .map(|v| v.point.x)
        .fold(f64::NEG_INFINITY, f64::max);
    assert!((min_out_x - (-2.0)).abs() < 1e-9 && (max_out_x - 42.0).abs() < 1e-9);
}

#[test]
fn s2c_analytic_solids_cylinder_sphere_torus_close_and_collapse() {
    use offset_fixture::planar_faces_at;
    use solidcore::math::Point3;
    use solidcore::offset::construction::mitres::{
        build_raw_offset_surface, MitreOptions, OffsetSpec, SheetRole,
    };
    use solidcore::offset::construction::sheets::SheetClass;
    use solidcore::primitive::api_primitives::{create_cylinder, create_sphere, create_torus};
    use std::collections::BTreeSet;

    let mut k = Kernel::default();

    // 1. Cylinder cup (r=10, h=20, open top, t=-2).
    let mut cyl = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 20.0).unwrap();
    cyl.refresh_cached_topology();
    let cyl_top = planar_faces_at(&k, &cyl, 2, 20.0);
    assert_eq!(cyl_top.len(), 1);
    let raw_cyl = build_raw_offset_surface(
        &k,
        &mut cyl,
        &OffsetSpec::Shell {
            thickness: -2.0,
            open_faces: cyl_top.into_iter().collect(),
        },
        &MitreOptions::default(),
    )
    .unwrap();
    let rep_cyl = raw_cyl.verify_closed(&k).unwrap();
    assert!(
        rep_cyl.is_closed(),
        "cylinder cup defects: {:?}",
        rep_cyl.defects
    );

    // 2. Closed sphere (R=10): t=-2 closes; t=-10 collapses to spine -> Collapses refusal.
    let mut sph = create_sphere(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0).unwrap();
    sph.refresh_cached_topology();
    let raw_sph = build_raw_offset_surface(
        &k,
        &mut sph,
        &OffsetSpec::Shell {
            thickness: -2.0,
            open_faces: BTreeSet::new(),
        },
        &MitreOptions::default(),
    )
    .unwrap();
    let rep_sph = raw_sph.verify_closed(&k).unwrap();
    assert!(rep_sph.is_closed(), "sphere defects: {:?}", rep_sph.defects);

    let err_sph = build_raw_offset_surface(
        &k,
        &mut sph,
        &OffsetSpec::Shell {
            thickness: -10.0,
            open_faces: BTreeSet::new(),
        },
        &MitreOptions::default(),
    )
    .unwrap_err();
    assert!(
        matches!(
            err_sph.failure().map(|f| &f.reason),
            Some(Reason::Offset(OffsetFailure::Collapses { .. }))
        ),
        "expected Collapses at r + d = 0, got {err_sph:?}"
    );

    // 3. Closed torus (R=20, r=5): t=-1 Regular, t=-5 Collapses (Spine), t=-7 Inverted swallowtail.
    let mut tor = create_torus(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 5.0).unwrap();
    tor.refresh_cached_topology();
    let raw_tor = build_raw_offset_surface(
        &k,
        &mut tor,
        &OffsetSpec::Shell {
            thickness: -1.0,
            open_faces: BTreeSet::new(),
        },
        &MitreOptions::default(),
    )
    .unwrap();
    let rep_tor = raw_tor.verify_closed(&k).unwrap();
    assert!(
        rep_tor.is_closed(),
        "torus t=-1 defects: {:?}",
        rep_tor.defects
    );

    let err_tor = build_raw_offset_surface(
        &k,
        &mut tor,
        &OffsetSpec::Shell {
            thickness: -5.0,
            open_faces: BTreeSet::new(),
        },
        &MitreOptions::default(),
    )
    .unwrap_err();
    assert!(
        matches!(
            err_tor.failure().map(|f| &f.reason),
            Some(Reason::Offset(OffsetFailure::Collapses { .. }))
        ),
        "expected torus Collapses at r + d = 0, got {err_tor:?}"
    );

    let raw_tor_inv = build_raw_offset_surface(
        &k,
        &mut tor,
        &OffsetSpec::Shell {
            thickness: -7.0,
            open_faces: BTreeSet::new(),
        },
        &MitreOptions::default(),
    )
    .unwrap();
    assert!(raw_tor_inv.sheets.iter().any(|s| matches!(
        s.role,
        SheetRole::OffsetFace {
            class: SheetClass::Inverted,
            ..
        }
    )));
    let rep_tor_inv = raw_tor_inv.verify_closed(&k).unwrap();
    assert!(
        rep_tor_inv.is_closed(),
        "inverted torus defects: {:?}",
        rep_tor_inv.defects
    );
}

#[test]
fn s2c_parabolic_sheet_thicken_one_sided_symmetric_and_fold_refusal() {
    use solidcore::offset::construction::mitres::{
        build_raw_offset_surface, MitreOptions, OffsetSpec, SheetRole,
    };

    let mut k = Kernel::default();
    for two_spans in [false, true] {
        let mut sheet = parabola_sheet(&mut k, two_spans);

        // One-sided thicken (0, 2) and symmetric thicken (-1, 1) in one pass (§1.5).
        for (d1, d2) in [(0.0, 2.0), (-2.0, 0.0), (-1.0, 1.0)] {
            let raw = build_raw_offset_surface(
                &k,
                &mut sheet,
                &OffsetSpec::Thicken { d1, d2 },
                &MitreOptions::default(),
            )
            .unwrap();
            let report = raw.verify_closed(&k).unwrap();
            assert!(
                report.is_closed(),
                "two_spans={two_spans} ({d1}, {d2}) defects: {:?}",
                report.defects
            );
            assert_eq!(raw.sheets.len(), 6, "2 offset sheets + 4 step walls");
            let step_count = raw
                .sheets
                .iter()
                .filter(|s| matches!(s.role, SheetRole::StepWall { .. }))
                .count();
            assert_eq!(step_count, 4);
        }

        // Fold refusal at t = 11 toward centre of curvature (apex radius = 10, D5);
        // the opposite displacement moves away from curvature and must close cleanly.
        let sheet_face = solidcore::topology::brep::p1::faces(&sheet, None).unwrap()[0];
        let sheet_fu = sheet.face(sheet_face).unwrap().faceuse.unwrap();
        let fu_orient = sheet.faceuse(sheet_fu).unwrap().orientation;
        let surf = sheet.face(sheet_face).unwrap().surface.as_ref().unwrap();
        let dom = surf.natural_uv_domain_with_nurb(&k).unwrap();
        let mut n_apex = surf
            .evaluate_normal(
                &k,
                dom.evaluate(0.5, 0.5),
                solidcore::nurbs::knots::Side::Right,
                solidcore::nurbs::knots::Side::Right,
            )
            .unwrap();
        if fu_orient == solidcore::nurbs::b_spline_surface_n_lib::p2::OrientType::Opposite {
            n_apex = -n_apex;
        }
        // Centre of curvature of `parabola_sheet` lies in `-y`.
        let toward_is_pos = n_apex.y < 0.0;

        let r_neg = build_raw_offset_surface(
            &k,
            &mut sheet,
            &OffsetSpec::Thicken { d1: -11.0, d2: 0.0 },
            &MitreOptions::default(),
        );
        let r_pos = build_raw_offset_surface(
            &k,
            &mut sheet,
            &OffsetSpec::Thicken { d1: 0.0, d2: 11.0 },
            &MitreOptions::default(),
        );
        let (r_toward, r_away) = if toward_is_pos {
            (r_pos, r_neg)
        } else {
            (r_neg, r_pos)
        };
        let fold_err = r_toward.expect_err("toward-curvature direction must fold at t=11");
        let Some(&Reason::Offset(OffsetFailure::Folds { largest, .. })) =
            fold_err.failure().map(|f| &f.reason)
        else {
            panic!("expected OffsetFailure::Folds naming 10, got {fold_err:?}");
        };
        assert!((largest - 10.0).abs() < 1e-2, "largest={largest}");

        let raw_away = r_away.expect("away-from-curvature direction must never fold");
        let away_rep = raw_away.verify_closed(&k).unwrap();
        assert!(
            away_rep.is_closed(),
            "two_spans={two_spans} away-from-curvature defects: {:?}",
            away_rep.defects
        );
    }
}

#[test]
fn s2c_k4_vertex_mitre_graph_splits_non_concurring_apex() {
    use solidcore::math::Point3;
    use solidcore::offset::construction::mitres::{
        build_raw_offset_surface, MitreKind, MitreOptions, OffsetSpec,
    };
    use solidcore::primitive::api_primitives::create_pyramid;
    use solidcore::topology::brep::p1 as bp1;
    use std::collections::BTreeMap;

    let mut k = Kernel::default();
    let mut pyr = create_pyramid(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 15.0).unwrap();
    pyr.refresh_cached_topology();

    // Assign unequal inward displacements to opposite pairs of side faces so the 4 sloped
    // planes no longer meet at a single apex point, forcing a k = 4 vertex mitre graph split.
    let mut displacements = BTreeMap::new();
    for f in bp1::faces(&pyr, None).unwrap() {
        let surf = pyr.face(f).unwrap().surface.as_ref().unwrap();
        if let solidcore::surface::surface::p2::SurfaceKind::Plane(pl) = surf.kind() {
            let (_, n, _) = pl.is_planar();
            let d = if n.z.abs() > 0.99 {
                -1.0 // base
            } else if n.x.abs() > n.y.abs() {
                -2.0 // E/W sides
            } else {
                -1.0 // N/S sides
            };
            displacements.insert(f, d);
        }
    }

    let raw = build_raw_offset_surface(
        &k,
        &mut pyr,
        &OffsetSpec::PerFace { displacements },
        &MitreOptions::default(),
    )
    .unwrap();
    let report = raw.verify_closed(&k).unwrap();
    assert!(
        report.is_closed(),
        "k=4 pyramid defects: {:?}",
        report.defects
    );
    let ridge_edges = raw
        .edges
        .iter()
        .filter(|e| e.kind == MitreKind::VertexGraph)
        .count();
    assert_eq!(
        ridge_edges, 1,
        "expected 1 newly minted ridge edge from k=4 apex split"
    );
    assert_eq!(
        raw.vertices.len(),
        6,
        "4 base corners + 2 split apex vertices"
    );
}

#[test]
fn s2c_rig_316_step_walls_collapsed_spine_and_inverted_round_close() {
    use offset_fixture::planar_faces_at;
    use solidcore::blend::fillet_executive::api::fillet_edges;
    use solidcore::math::Point3;
    use solidcore::offset::construction::mitres::{
        build_raw_offset_surface, MitreKind, MitreOptions, OffsetSpec, SheetRole,
    };
    use solidcore::offset::construction::sheets::SheetClass;
    use solidcore::primitive::api_primitives::create_box;
    use std::collections::BTreeSet;

    // 40 x 30 x 10 box with bottom outline filleted at radius `r`, shelled `t = -2.0` open
    // at the bottom (tangency-labs/solidcraft#316, ruling D1).
    for (r, expect_steps, expect_spines, expect_inverted) in [
        (2.4_f64, 4usize, 0usize, false),
        (2.0_f64, 0usize, 4usize, false),
        (1.5_f64, 4usize, 0usize, true),
    ] {
        let mut k = Kernel {
            fixes: solidcore::kernel::UpstreamFixes::all(),
            ..Default::default()
        };
        let mut body = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 10.0).unwrap();
        let bottom_edges: Vec<_> = body
            .edges()
            .iter()
            .filter(|(_, e)| {
                let c = e.curve.as_ref().unwrap();
                [e.interval.min(), e.interval.max()].into_iter().all(|u| {
                    let p = c.evaluate_point(&k, u).unwrap();
                    p.z.abs() < 1e-9
                })
            })
            .map(|(id, _)| id)
            .collect();
        assert_eq!(bottom_edges.len(), 4);
        fillet_edges(&mut k, &mut body, &bottom_edges, r, 1, 1, 1.0).unwrap();
        body.refresh_cached_topology();

        let bottom = planar_faces_at(&k, &body, 2, 0.0);
        assert_eq!(bottom.len(), 1);
        let open_faces: BTreeSet<FaceId> = bottom.into_iter().collect();

        let raw = build_raw_offset_surface(
            &k,
            &mut body,
            &OffsetSpec::Shell {
                thickness: -2.0,
                open_faces,
            },
            &MitreOptions::default(),
        )
        .unwrap();
        let report = raw.verify_closed(&k).unwrap();
        assert!(
            report.is_closed(),
            "316 r={r} defects: {:?}",
            report.defects
        );
        let step_count = raw
            .sheets
            .iter()
            .filter(|s| matches!(s.role, SheetRole::StepWall { .. }))
            .count();
        assert_eq!(step_count, expect_steps, "316 r={r}: step wall count");
        assert_eq!(
            raw.dropped_spines.len(),
            expect_spines,
            "316 r={r}: spine count"
        );
        let has_inv = raw.sheets.iter().any(|s| {
            matches!(
                s.role,
                SheetRole::OffsetFace {
                    class: SheetClass::Inverted,
                    ..
                }
            )
        });
        assert_eq!(has_inv, expect_inverted, "316 r={r}: inverted sheet flag");
        if expect_spines > 0 {
            assert!(
                raw.edges.iter().any(|e| e.kind == MitreKind::AcrossSpine),
                "316 r={r}: expected AcrossSpine mitre edges"
            );
        }
    }
}

#[test]
fn s2c_rig_cov_shell_again_step_walls_splice_into_sharp_neighbours() {
    use offset_fixture::{planar_faces_at, shell};
    use solidcore::blend::fillet_executive::api::fillet_edges;
    use solidcore::math::Point3;
    use solidcore::offset::construction::mitres::{
        build_raw_offset_surface, MitreOptions, OffsetSpec, SheetRole,
    };
    use solidcore::primitive::api_primitives::create_box;
    use std::collections::BTreeSet;

    // 70 x 50 x 30 box with R6 vertical rounds, shelled 2 mm open on top, then Stage S2 run
    // for a second 0.5 mm shell open at the inner flat wall y = -23 (D2).
    let mut k = Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..Default::default()
    };
    let mut box_body =
        create_box(&mut k, Point3::new(-35.0, -25.0, 0.0), 70.0, 50.0, 30.0).unwrap();
    let vertical_edges: Vec<_> = box_body
        .edges()
        .iter()
        .filter(|(_, e)| {
            let c = e.curve.as_ref().unwrap();
            let p0 = c.evaluate_point(&k, e.interval.min()).unwrap();
            let p1 = c.evaluate_point(&k, e.interval.max()).unwrap();
            (p0.x - p1.x).abs() < 1e-9 && (p0.y - p1.y).abs() < 1e-9 && (p0.z - p1.z).abs() > 1.0
        })
        .map(|(id, _)| id)
        .collect();
    assert_eq!(vertical_edges.len(), 4);
    fillet_edges(&mut k, &mut box_body, &vertical_edges, 6.0, 1, 1, 1.0).unwrap();
    box_body.refresh_cached_topology();

    let top = planar_faces_at(&k, &box_body, 2, 30.0);
    assert_eq!(top.len(), 1);
    let mut shelled = shell(&mut k, box_body, -2.0, &top).unwrap();
    shelled.refresh_cached_topology();

    let inner_wall = planar_faces_at(&k, &shelled, 1, -23.0);
    assert_eq!(inner_wall.len(), 1);
    let open_faces: BTreeSet<FaceId> = inner_wall.into_iter().collect();

    let raw = build_raw_offset_surface(
        &k,
        &mut shelled,
        &OffsetSpec::Shell {
            thickness: -0.5,
            open_faces,
        },
        &MitreOptions::default(),
    )
    .unwrap();
    let report = raw.verify_closed(&k).unwrap();
    assert!(
        report.is_closed(),
        "cov-shell-again defects: {:?}",
        report.defects
    );
    let step_count = raw
        .sheets
        .iter()
        .filter(|s| matches!(s.role, SheetRole::StepWall { .. }))
        .count();
    assert_eq!(
        step_count, 2,
        "expected 2 vertical step walls along the inner flat's tangent edges"
    );
}

#[test]
fn s2c_shell_rig_sweep_closes_across_varied_solids() {
    use offset_fixture::planar_faces_at;
    use solidcore::blend::fillet_executive::api::fillet_edges;
    use solidcore::math::Point3;
    use solidcore::offset::construction::mitres::{
        build_raw_offset_surface, MitreKind, MitreOptions, OffsetSpec, SheetRole,
    };
    use solidcore::offset::construction::sheets::SheetClass;
    use solidcore::primitive::api_primitives::{create_box, create_cone, create_wedge};
    use std::collections::BTreeSet;

    let mut k = Kernel {
        fixes: solidcore::kernel::UpstreamFixes::all(),
        ..Default::default()
    };

    // 1. Cone frustum (r_bot=10, r_top=4, h=15): open bottom, open top, inward/outward solid offset.
    let mut cone = create_cone(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 4.0, 15.0).unwrap();
    cone.refresh_cached_topology();
    let cone_bot = planar_faces_at(&k, &cone, 2, 0.0);
    let cone_top = planar_faces_at(&k, &cone, 2, 15.0);
    assert_eq!(cone_bot.len(), 1);
    assert_eq!(cone_top.len(), 1);

    for (label, spec) in [
        (
            "cone open bottom",
            OffsetSpec::Shell {
                thickness: -1.5,
                open_faces: cone_bot.iter().copied().collect(),
            },
        ),
        (
            "cone open top",
            OffsetSpec::Shell {
                thickness: -1.5,
                open_faces: cone_top.iter().copied().collect(),
            },
        ),
        (
            "cone inward solid",
            OffsetSpec::SolidOffset { distance: -1.0 },
        ),
        (
            "cone outward solid",
            OffsetSpec::SolidOffset { distance: 1.0 },
        ),
    ] {
        let raw = build_raw_offset_surface(&k, &mut cone, &spec, &MitreOptions::default()).unwrap();
        let rep = raw.verify_closed(&k).unwrap();
        assert!(rep.is_closed(), "{label} defects: {:?}", rep.defects);
    }

    // 2. Wedge (sloped planes): shell open at y=0 and outward solid offset.
    let mut wedge = create_wedge(
        &mut k,
        Point3::new(0.0, 0.0, 0.0),
        [30.0, 20.0, 15.0],
        [5.0, 25.0],
        [3.0, 12.0],
    )
    .unwrap();
    wedge.refresh_cached_topology();
    let wedge_base = planar_faces_at(&k, &wedge, 1, 0.0);
    assert_eq!(wedge_base.len(), 1);
    for (label, spec) in [
        (
            "wedge shell",
            OffsetSpec::Shell {
                thickness: -1.5,
                open_faces: wedge_base.into_iter().collect(),
            },
        ),
        ("wedge outward", OffsetSpec::SolidOffset { distance: 1.5 }),
    ] {
        let raw =
            build_raw_offset_surface(&k, &mut wedge, &spec, &MitreOptions::default()).unwrap();
        let rep = raw.verify_closed(&k).unwrap();
        assert!(rep.is_closed(), "{label} defects: {:?}", rep.defects);
    }

    // 3. Through-tube box (open on both z=0 and z=10).
    let mut tube_box = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 30.0, 20.0, 10.0).unwrap();
    tube_box.refresh_cached_topology();
    let mut open_both: BTreeSet<FaceId> = BTreeSet::new();
    open_both.extend(planar_faces_at(&k, &tube_box, 2, 0.0));
    open_both.extend(planar_faces_at(&k, &tube_box, 2, 10.0));
    assert_eq!(open_both.len(), 2);
    let raw_tube = build_raw_offset_surface(
        &k,
        &mut tube_box,
        &OffsetSpec::Shell {
            thickness: -2.0,
            open_faces: open_both,
        },
        &MitreOptions::default(),
    )
    .unwrap();
    let rep_tube = raw_tube.verify_closed(&k).unwrap();
    assert!(
        rep_tube.is_closed(),
        "through-tube defects: {:?}",
        rep_tube.defects
    );

    // 4. Vertical-filleted box (r=4 on all 4 vertical edges, open top z=10) swept through
    //    regular (t=-2), collapsed spine (t=-4), and inverted swallowtail (t=-5).
    let mut fbox = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 10.0).unwrap();
    let vertical_edges: Vec<_> = fbox
        .edges()
        .iter()
        .filter(|(_, e)| {
            let c = e.curve.as_ref().unwrap();
            let p0 = c.evaluate_point(&k, e.interval.min()).unwrap();
            let p1 = c.evaluate_point(&k, e.interval.max()).unwrap();
            (p0.x - p1.x).abs() < 1e-9 && (p0.y - p1.y).abs() < 1e-9 && (p0.z - p1.z).abs() > 1.0
        })
        .map(|(id, _)| id)
        .collect();
    assert_eq!(vertical_edges.len(), 4);
    fillet_edges(&mut k, &mut fbox, &vertical_edges, 4.0, 1, 1, 1.0).unwrap();
    fbox.refresh_cached_topology();
    let top: BTreeSet<FaceId> = planar_faces_at(&k, &fbox, 2, 10.0).into_iter().collect();
    assert_eq!(top.len(), 1);

    for (thickness, expect_spines, expect_inverted) in [
        (-2.0_f64, 0usize, false),
        (-4.0_f64, 4usize, false),
        (-5.0_f64, 0usize, true),
    ] {
        let raw = build_raw_offset_surface(
            &k,
            &mut fbox,
            &OffsetSpec::Shell {
                thickness,
                open_faces: top.clone(),
            },
            &MitreOptions::default(),
        )
        .unwrap();
        let rep = raw.verify_closed(&k).unwrap();
        assert!(
            rep.is_closed(),
            "vertical-fillet box t={thickness} defects: {:?}",
            rep.defects
        );
        assert_eq!(raw.dropped_spines.len(), expect_spines);
        let has_inv = raw.sheets.iter().any(|s| {
            matches!(
                s.role,
                SheetRole::OffsetFace {
                    class: SheetClass::Inverted,
                    ..
                }
            )
        });
        assert_eq!(has_inv, expect_inverted);
        if expect_spines > 0 {
            assert!(raw.edges.iter().any(|e| e.kind == MitreKind::AcrossSpine));
        }
    }
}

#[test]
fn s2c_vertices_strict_refusals_and_rank2_two_tangent_edge_split() {
    use solidcore::curve::curve::Curve;
    use solidcore::curve::line::Line;
    use solidcore::geom::extent2d::Extent2d;
    use solidcore::geom::vector2d::Vec2;
    use solidcore::math::{Point3, Vec3};
    use solidcore::offset::construction::mitres::sheets::PreparedSheet;
    use solidcore::offset::construction::mitres::vertices::{
        intersect_curve_with_sheet, solve_vertex_mitre,
    };
    use solidcore::offset::construction::mitres::{MitreOptions, SheetId, SheetSide};
    use solidcore::offset::construction::sheets::SheetClass;
    use solidcore::offset::curve_on_surfaces::curve_on_surfaces;
    use solidcore::surface::plane::Plane;
    use solidcore::topology::FaceuseId;
    use std::collections::BTreeSet;

    let k = Kernel::default();
    let tol = 1e-5;
    let domain = Extent2d::from_bounds(-20.0, -20.0, 20.0, 20.0);
    let make_plane_sheet = |id: usize, o: Point3, x: Vec3, y: Vec3| -> PreparedSheet {
        let mut pl = Plane::new(o, x, y, Vec2::new(1.0, 1.0), &domain);
        pl.make_nurb().unwrap();
        let s = Surface::from(pl);
        PreparedSheet {
            id: SheetId(id),
            source_face: FaceId::from_index(id as u32),
            source_faceuse: FaceuseId::from_index(id as u32),
            side: SheetSide::Forward,
            displacement: 0.0,
            class: SheetClass::Regular,
            base_surface: s.clone(),
            extended_surface: s.clone(),
            tolerance: 0.0,
            source_surface: s,
            source_fu_opposite: false,
            outward_reversed: false,
            extension_margin: 0.0,
        }
    };

    // 1. Parallel line and plane in `intersect_curve_with_sheet` returns `Ok(None)` (never falls
    //    back to projecting onto the curve), and hits strictly outside `ivl` return `Ok(None)`.
    let z10 = make_plane_sheet(
        0,
        Point3::new(0.0, 0.0, 10.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
    );
    let par_line = Curve::from(Line::from_points(
        Point3::new(0.0, 0.0, 5.0),
        Point3::new(10.0, 0.0, 5.0),
        3,
    ));
    let hit_none = intersect_curve_with_sheet(
        &k,
        &par_line,
        par_line.natural_interval(),
        &z10,
        Point3::new(5.0, 0.0, 5.0),
        tol,
    )
    .unwrap();
    assert!(
        hit_none.is_none(),
        "parallel line and plane must return Ok(None)"
    );

    let x_seg = Curve::from(Line::from_points(
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(1.0, 0.0, 0.0),
        3,
    ));
    let plane_x2 = make_plane_sheet(
        90,
        Point3::new(2.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
    );
    assert!(
        intersect_curve_with_sheet(
            &k,
            &x_seg,
            x_seg.natural_interval(),
            &plane_x2,
            Point3::new(1.0, 0.0, 0.0),
            tol,
        )
        .unwrap()
        .is_none(),
        "out-of-interval line-plane hit (x=2 for [0,1]) must return Ok(None)"
    );
    let plane_x1 = make_plane_sheet(
        91,
        Point3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
    );
    let hit_end = intersect_curve_with_sheet(
        &k,
        &x_seg,
        x_seg.natural_interval(),
        &plane_x1,
        Point3::new(1.0, 0.0, 0.0),
        tol,
    )
    .unwrap()
    .expect("endpoint hit (x=1 for [0,1]) must succeed");
    assert!(hit_end.distance(Point3::new(1.0, 0.0, 0.0)) < 1e-9);

    let plane_x_mid = make_plane_sheet(
        92,
        Point3::new(0.5, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
    );
    let hit_mid = intersect_curve_with_sheet(
        &k,
        &x_seg,
        x_seg.natural_interval(),
        &plane_x_mid,
        Point3::new(0.5, 0.0, 0.0),
        tol,
    )
    .unwrap()
    .expect("interior hit (x=0.5 for [0,1]) must succeed");
    assert!(hit_mid.distance(Point3::new(0.5, 0.0, 0.0)) < 1e-9);

    // 2. Empty incident sheets keeps `VertexNotGiven`, whereas a parallel-pencil of 3 supplied
    //    planes returns `FacesApart` (not `VertexNotGiven`).
    let empty_err = solve_vertex_mitre(
        &k,
        Point3::new(0.0, 0.0, 0.0),
        &[],
        &BTreeSet::new(),
        &[],
        tol,
        &MitreOptions::default(),
    )
    .unwrap_err();
    assert!(
        matches!(
            empty_err.failure().map(|f| &f.reason),
            Some(Reason::Offset(OffsetFailure::VertexNotGiven))
        ),
        "empty vertex input must return VertexNotGiven, got {empty_err:?}"
    );

    let p_x = make_plane_sheet(
        1,
        Point3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
    );
    let p_y = make_plane_sheet(
        2,
        Point3::new(0.0, 1.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
        Vec3::new(1.0, 0.0, 0.0),
    );
    let p_xy = make_plane_sheet(
        3,
        Point3::new(0.0, 0.0, 0.0),
        Vec3::new(-1.0, 1.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
    );
    let pencil_err = solve_vertex_mitre(
        &k,
        Point3::new(0.0, 0.0, 0.0),
        &[&p_x, &p_y, &p_xy],
        &BTreeSet::new(),
        &[],
        tol,
        &MitreOptions::default(),
    )
    .unwrap_err();
    assert!(
        matches!(
            pencil_err.failure().map(|f| &f.reason),
            Some(Reason::Offset(OffsetFailure::FacesApart { .. }))
        ),
        "parallel pencil of 3 supplied planes must refuse with FacesApart, got {pencil_err:?}"
    );

    // 3. `VertexSolution::vertex_for_pair` returns `None` for unknown sheet pairs.
    let corner_sol = solve_vertex_mitre(
        &k,
        Point3::new(0.0, 0.0, 0.0),
        &[&p_x, &p_y, &z10],
        &BTreeSet::new(),
        &[],
        tol,
        &MitreOptions::default(),
    )
    .unwrap();
    assert_eq!(corner_sol.vertex_for_pair(SheetId(1), SheetId(2)), Some(0));
    assert_eq!(corner_sol.vertex_for_pair(SheetId(1), SheetId(99)), None);

    // 4. Rank-2 k = 4 two-tangent-edge split (#20432 topology): two tangent pairs (s_c0, s_c1)
    //    and (s_w0, s_w1) whose tangent rails meet the opposite pair at distinct points
    //    (1, 0, 0) and (4, 0, 0) split into 2 vertices joined by 1 certified `LocalGraphEdge`.
    let s_c0 = make_plane_sheet(
        10,
        Point3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
    );
    let s_c1 = make_plane_sheet(
        11,
        Point3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
    );
    let s_w0 = make_plane_sheet(
        12,
        Point3::new(0.0, 0.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
        Vec3::new(1.0, 0.0, 0.0),
    );
    let s_w1 = make_plane_sheet(
        13,
        Point3::new(0.0, 0.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
        Vec3::new(1.0, 0.0, 0.0),
    );
    let adj_pairs: BTreeSet<(SheetId, SheetId)> = [
        (SheetId(10), SheetId(11)),
        (SheetId(11), SheetId(13)),
        (SheetId(12), SheetId(13)),
        (SheetId(10), SheetId(12)),
    ]
    .into_iter()
    .collect();
    let rail_g0 = Curve::from(Line::from_points(
        Point3::new(1.0, -5.0, 0.0),
        Point3::new(1.0, 5.0, 0.0),
        3,
    ));
    let rail_g1 = Curve::from(Line::from_points(
        Point3::new(4.0, 0.0, -5.0),
        Point3::new(4.0, 0.0, 5.0),
        3,
    ));
    let inc_curves = [
        (
            SheetId(10),
            SheetId(11),
            &rail_g0,
            rail_g0.natural_interval(),
        ),
        (
            SheetId(12),
            SheetId(13),
            &rail_g1,
            rail_g1.natural_interval(),
        ),
    ];
    let split_sol = solve_vertex_mitre(
        &k,
        Point3::new(0.0, 0.0, 0.0),
        &[&s_c0, &s_c1, &s_w1, &s_w0],
        &adj_pairs,
        &inc_curves,
        tol,
        &MitreOptions::default(),
    )
    .unwrap();
    assert_eq!(
        split_sol.vertices.len(),
        2,
        "rank-2 two-tangent-edge vertex must split into 2 vertices"
    );
    assert_eq!(
        split_sol.graph_edges.len(),
        1,
        "expected 1 minted connecting edge on diagonal sheet pair"
    );
    let ge = &split_sol.graph_edges[0];
    assert!(
        (ge.curve_3d
            .evaluate_point(&k, ge.interval.min())
            .unwrap()
            .distance(Point3::new(1.0, 0.0, 0.0)))
            < 1e-9
    );
    assert!(
        (ge.curve_3d
            .evaluate_point(&k, ge.interval.max())
            .unwrap()
            .distance(Point3::new(4.0, 0.0, 0.0)))
            < 1e-9
    );
    assert!(curve_on_surfaces(
        &k,
        &ge.curve_3d,
        ge.interval,
        [&s_c1.extended_surface, &s_w0.extended_surface],
        tol,
    )
    .unwrap());

    // 5. High-valence corner budget: 40 concurring planes solve in O(k) via fast concurrence,
    //    while 40 non-concurring planes exceed the bounded triple work budget with `NotCertified`.
    let apex_pt = Point3::new(0.0, 0.0, 5.0);
    let make_plane_with_normal = |id: usize, pt: Point3, n: Vec3| -> PreparedSheet {
        let u = if n.z.abs() < 0.9 {
            Vec3::new(-n.y, n.x, 0.0).unitize().unwrap()
        } else {
            Vec3::new(1.0, 0.0, 0.0)
        };
        let v = n.cross(u).unitize().unwrap();
        make_plane_sheet(id, pt, u, v)
    };
    let conc_sheets: Vec<PreparedSheet> = (0..40)
        .map(|i| {
            let th = 2.0 * std::f64::consts::PI * (i as f64) / 40.0;
            let n = Vec3::new(det::cos(th), det::sin(th), 0.7)
                .unitize()
                .unwrap();
            make_plane_with_normal(200 + i, apex_pt, n)
        })
        .collect();
    let conc_refs: Vec<&PreparedSheet> = conc_sheets.iter().collect();
    let conc_sol = solve_vertex_mitre(
        &k,
        apex_pt,
        &conc_refs,
        &BTreeSet::new(),
        &[],
        tol,
        &MitreOptions::default(),
    )
    .unwrap();
    assert_eq!(conc_sol.vertices.len(), 1);
    assert!(conc_sol.vertices[0].point.distance(apex_pt) < 1e-9);

    let non_conc_sheets: Vec<PreparedSheet> = (0..40)
        .map(|i| {
            let th = 2.0 * std::f64::consts::PI * (i as f64) / 40.0;
            let n = Vec3::new(det::cos(th), det::sin(th), 0.7)
                .unitize()
                .unwrap();
            let pt = apex_pt + Vec3::new(0.0, 0.0, (i as f64) * 0.05);
            make_plane_with_normal(300 + i, pt, n)
        })
        .collect();
    let non_conc_refs: Vec<&PreparedSheet> = non_conc_sheets.iter().collect();
    let budget_err = solve_vertex_mitre(
        &k,
        apex_pt,
        &non_conc_refs,
        &BTreeSet::new(),
        &[],
        tol,
        &MitreOptions::default(),
    )
    .unwrap_err();
    assert!(
        matches!(
            budget_err.failure().map(|f| &f.reason),
            Some(Reason::Offset(OffsetFailure::NotCertified { .. }))
        ),
        "non-concurring 40-plane arrangement must stop cleanly with NotCertified, got {budget_err:?}"
    );
}

#[test]
fn s2c_k5_pentagonal_pyramid_multi_edge_vertex_graph_splice() {
    use solidcore::curve::curve::Curve;
    use solidcore::curve::line::Line;
    use solidcore::math::Point3;
    use solidcore::offset::construction::mitres::{
        build_raw_offset_surface, MitreKind, MitreOptions, OffsetSpec, SheetRole,
    };
    use solidcore::query::brep::BrepIdentity;
    use solidcore::topology::brep::p1 as bp1;
    use solidcore::topology::brep::p2::caller_cache_key;
    use solidcore::topology::brep::p5::{stitch_and_orient_with_identity, StitchAndOrientOptions};
    use solidcore::topology::brep::p8::create_planar_face_with_3d_curves;
    use std::collections::BTreeMap;

    let mut k = Kernel::default();
    let mut brep = new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).unwrap();
    let region = brep.infinite_region();

    let mut state = ArenaNotifyState::new(&brep);
    let mut env = state.env(None);
    let mut marks = Marks::default();
    let this_face = |f: FaceId| notify_ref(EntityRef::Face(f));
    let mut fenv = FaceBuildEnv {
        env: &mut env,
        marks: &mut marks,
        this_face: &this_face,
    };

    let base_pts: Vec<Point3> = (0..5)
        .map(|i| {
            let th = 2.0 * std::f64::consts::PI * f64::from(i) / 5.0;
            Point3::new(10.0 * det::cos(th), 10.0 * det::sin(th), 0.0)
        })
        .collect();
    let apex = Point3::new(0.0, 0.0, 15.0);
    let mut polygons: Vec<Vec<Point3>> = vec![base_pts.clone()];
    for i in 0..5 {
        polygons.push(vec![base_pts[i], base_pts[(i + 1) % 5], apex]);
    }
    for poly in &polygons {
        let mut loop_curves = Vec::new();
        for (a, b) in poly.iter().zip(poly.iter().cycle().skip(1)) {
            loop_curves.push(Curve::from(
                Line::create_line_segment(3, *a, *b, None).unwrap(),
            ));
        }
        create_planar_face_with_3d_curves(&mut k, &mut brep, region, &loop_curves, 1e-5, &mut fenv)
            .unwrap();
    }

    let keys = |object| caller_cache_key(env.key_of, object);
    stitch_and_orient_with_identity(
        &mut k,
        &mut brep,
        &StitchAndOrientOptions::default(),
        Some(BrepIdentity {
            keys: &keys,
            ..BrepIdentity::default()
        }),
    )
    .unwrap();
    brep.refresh_cached_topology();

    // Select side face A (the one whose outward normal has maximum +x) for a deeper inward
    // offset (-2.5), keeping base and the other 4 sides B..E at -1.0. Because A slices across
    // the 4-plane apex wedge, A's trimmed loop must splice 2 consecutive `VertexGraph` edges.
    let mut max_nx_face = None;
    let mut max_nx = f64::NEG_INFINITY;
    let mut displacements = BTreeMap::new();
    for f in bp1::faces(&brep, None).unwrap() {
        let fu = brep.face(f).unwrap().faceuse.unwrap();
        let orient = brep.faceuse(fu).unwrap().orientation;
        let surf = brep.face(f).unwrap().surface.as_ref().unwrap();
        let dom = surf.natural_uv_domain_with_nurb(&k).unwrap();
        let mut n = surf
            .evaluate_normal(
                &k,
                dom.evaluate(0.5, 0.5),
                solidcore::nurbs::knots::Side::Right,
                solidcore::nurbs::knots::Side::Right,
            )
            .unwrap();
        if orient == solidcore::nurbs::b_spline_surface_n_lib::p2::OrientType::Opposite {
            n = -n;
        }
        displacements.insert(f, -1.0);
        if n.z > -0.5 && n.x > max_nx {
            max_nx = n.x;
            max_nx_face = Some(f);
        }
    }
    let deeper_face = max_nx_face.expect("pentagonal pyramid must have side faces");
    displacements.insert(deeper_face, -2.5);

    let raw = build_raw_offset_surface(
        &k,
        &mut brep,
        &OffsetSpec::PerFace { displacements },
        &MitreOptions::default(),
    )
    .unwrap();
    let report = raw.verify_closed(&k).unwrap();
    assert!(
        report.is_closed(),
        "k=5 pentagonal pyramid defects: {:?}",
        report.defects
    );

    let vg_edges: Vec<_> = raw
        .edges
        .iter()
        .filter(|e| e.kind == MitreKind::VertexGraph)
        .collect();
    assert_eq!(
        vg_edges.len(),
        2,
        "expected 2 minted VertexGraph edges on split k=5 apex"
    );
    assert_eq!(
        raw.vertices.len(),
        8,
        "5 base corners + 3 split apex vertices"
    );

    let deeper_sheet = raw
        .sheets
        .iter()
        .find(|s| matches!(s.role, SheetRole::OffsetFace { source, .. } if source == deeper_face))
        .expect("deeper face sheet must exist");
    let deeper_vg_count: usize = deeper_sheet
        .loops
        .iter()
        .flat_map(|l| l.edges.iter())
        .filter(|oe| raw.edges[oe.edge.0].kind == MitreKind::VertexGraph)
        .count();
    assert_eq!(
        deeper_vg_count, 2,
        "deeper face loop must splice both consecutive VertexGraph edges"
    );
}

#[test]
fn s2c_review_regressions_near_parallel_tilted_and_midpoint() {
    use solidcore::curve::curve::CurveKind;
    use solidcore::geom::extent2d::Extent2d;
    use solidcore::geom::vector2d::Vec2;
    use solidcore::math::{Point3, Vec3};
    use solidcore::offset::construction::mitres::edges::expected_edge_midpoint;
    use solidcore::offset::construction::mitres::sheets::PreparedSheet;
    use solidcore::offset::construction::mitres::vertices::solve_vertex_mitre;
    use solidcore::offset::construction::mitres::{MitreOptions, SheetId, SheetSide};
    use solidcore::offset::construction::sheets::SheetClass;
    use solidcore::offset::curve_on_surfaces::curve_on_surfaces;
    use solidcore::primitive::api_primitives::create_cylinder;
    use solidcore::surface::plane::Plane;
    use solidcore::topology::brep::p1 as bp1;
    use solidcore::topology::edgeuse::{p1 as eu1, p3 as eu3};
    use solidcore::topology::{edge, FaceuseId};
    use std::collections::BTreeSet;

    let k = Kernel::default();
    let domain = Extent2d::from_bounds(-20.0, -20.0, 20.0, 20.0);
    let make_plane_sheet_with_normal = |id: usize, pt: Point3, n: Vec3| -> PreparedSheet {
        let seed = if n.z.abs() < 0.9 {
            Vec3::new(-n.y, n.x, 0.0)
        } else {
            Vec3::new(1.0, 0.0, 0.0)
        };
        let u = (seed - n * n.dot(seed)).unitize().unwrap();
        let v = n.cross(u).unitize().unwrap();
        let mut pl = Plane::new(pt, u, v, Vec2::new(1.0, 1.0), &domain);
        pl.make_nurb().unwrap();
        let s = Surface::from(pl);
        PreparedSheet {
            id: SheetId(id),
            source_face: FaceId::from_index(id as u32),
            source_faceuse: FaceuseId::from_index(id as u32),
            side: SheetSide::Forward,
            displacement: 0.0,
            class: SheetClass::Regular,
            base_surface: s.clone(),
            extended_surface: s.clone(),
            tolerance: 0.0,
            source_surface: s,
            source_fu_opposite: false,
            outward_reversed: false,
            extension_margin: 0.0,
        }
    };

    // 1. Third-plane parallel check must follow datum tolerance rather than cutting off at 1e-6:
    //    exact +X, +Y, and normalized (0.6, 0.8, 5e-7) through the origin meet cleanly at tol=1e-9,
    //    while a genuinely dependent triple +X, +Y, (0.6, 0.8, 0) refuses with FacesApart.
    let origin = Point3::new(0.0, 0.0, 0.0);
    let s_px = make_plane_sheet_with_normal(1, origin, Vec3::new(1.0, 0.0, 0.0));
    let s_py = make_plane_sheet_with_normal(2, origin, Vec3::new(0.0, 1.0, 0.0));
    let s_near =
        make_plane_sheet_with_normal(3, origin, Vec3::new(0.6, 0.8, 5e-7).unitize().unwrap());
    let near_sol = solve_vertex_mitre(
        &k,
        origin,
        &[&s_px, &s_py, &s_near],
        &BTreeSet::new(),
        &[],
        1e-9,
        &MitreOptions::default(),
    )
    .unwrap();
    assert_eq!(near_sol.vertices.len(), 1);
    assert!(
        near_sol.vertices[0].point.distance(origin) < 1e-9,
        "near-parallel valid triple must solve at origin, got {:?}",
        near_sol.vertices[0].point
    );

    let s_dep =
        make_plane_sheet_with_normal(4, origin, Vec3::new(0.6, 0.8, 0.0).unitize().unwrap());
    let dep_err = solve_vertex_mitre(
        &k,
        origin,
        &[&s_px, &s_py, &s_dep],
        &BTreeSet::new(),
        &[],
        1e-9,
        &MitreOptions::default(),
    )
    .unwrap_err();
    assert!(
        matches!(
            dep_err.failure().map(|f| &f.reason),
            Some(Reason::Offset(OffsetFailure::FacesApart { .. }))
        ),
        "genuinely dependent triple must return FacesApart, got {dep_err:?}"
    );

    // 2. Tilted 4-plane corner (x=10, y=0, z=0, z=0.001x) at tol=1e-5 must preserve distinct
    //    halfspace constraints and resolve both (0,0,0) and (10,0,0) connected along y=z=0.
    let tol_tilt = 1e-5;
    let p_x10 =
        make_plane_sheet_with_normal(10, Point3::new(10.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0));
    let p_y0 = make_plane_sheet_with_normal(11, origin, Vec3::new(0.0, 1.0, 0.0));
    let p_z0 = make_plane_sheet_with_normal(12, origin, Vec3::new(0.0, 0.0, 1.0));
    let p_ztilt =
        make_plane_sheet_with_normal(13, origin, Vec3::new(-0.001, 0.0, 1.0).unitize().unwrap());
    let split4 = solve_vertex_mitre(
        &k,
        origin,
        &[&p_z0, &p_ztilt, &p_x10, &p_y0],
        &BTreeSet::new(),
        &[],
        tol_tilt,
        &MitreOptions::default(),
    )
    .unwrap();
    assert_eq!(
        split4.vertices.len(),
        2,
        "tilted 4-plane corner must produce 2 feasible vertices"
    );
    assert_eq!(split4.graph_edges.len(), 1);
    let has_origin = split4
        .vertices
        .iter()
        .any(|v| v.point.distance(origin) < 1e-6);
    let has_x10 = split4
        .vertices
        .iter()
        .any(|v| v.point.distance(Point3::new(10.0, 0.0, 0.0)) < 1e-6);
    assert!(
        has_origin && has_x10,
        "missing expected vertices in {split4:?}"
    );
    let ge4 = &split4.graph_edges[0];
    assert!(curve_on_surfaces(
        &k,
        &ge4.curve_3d,
        ge4.interval,
        [&p_y0.extended_surface, &p_z0.extended_surface],
        tol_tilt,
    )
    .unwrap());

    // 3. Tilted 5-plane corner (x=0, x=10, y=0, z=0, z=0.001x) at tol=1e-5 must attach the
    //    slanted sheet (SheetId(13)) ONLY at (0,0,0), never at (10,0,0).
    let p_x0 = make_plane_sheet_with_normal(14, origin, Vec3::new(-1.0, 0.0, 0.0));
    let split5 = solve_vertex_mitre(
        &k,
        origin,
        &[&p_z0, &p_ztilt, &p_x0, &p_x10, &p_y0],
        &BTreeSet::new(),
        &[],
        tol_tilt,
        &MitreOptions::default(),
    )
    .unwrap();
    assert_eq!(split5.vertices.len(), 2);
    assert_eq!(split5.graph_edges.len(), 1);
    let v_origin = split5
        .vertices
        .iter()
        .find(|v| v.point.distance(origin) < 1e-6)
        .expect("vertex at (0,0,0)");
    let v_x10 = split5
        .vertices
        .iter()
        .find(|v| v.point.distance(Point3::new(10.0, 0.0, 0.0)) < 1e-6)
        .expect("vertex at (10,0,0)");
    assert!(
        v_origin.sheets.contains(&SheetId(13)),
        "origin vertex must carry slanted sheet"
    );
    assert!(
        !v_x10.sheets.contains(&SheetId(13)),
        "(10,0,0) vertex must NOT carry slanted sheet"
    );
    let ge5 = &split5.graph_edges[0];
    assert_eq!(
        (ge5.sheet_a, ge5.sheet_b),
        (SheetId(11), SheetId(12)),
        "only (y=0, z=0) edge must be minted"
    );

    // 4. Direct regression test for `expected_edge_midpoint`: pick two edgeuses `eu_a` (line
    //    seam [0, 1]) and `eu_b` (circular rim [0, 2*pi]) whose edge midpoint parameters differ.
    let mut k_mut = Kernel::default();
    let mut cyl = create_cylinder(&mut k_mut, Point3::new(0.0, 0.0, 0.0), 10.0, 20.0).unwrap();
    cyl.refresh_cached_topology();
    let mut seam_eu = None;
    let mut rim_eu = None;
    for e_id in bp1::edges(&cyl, None).unwrap() {
        let Some(curve) = edge::curve(&cyl, e_id).unwrap() else {
            continue;
        };
        let eus = edge::edgeuses(&cyl, e_id, None, None).unwrap();
        let Some(&eu) = eus.first() else {
            continue;
        };
        match curve.kind() {
            CurveKind::Line(_) if seam_eu.is_none() => seam_eu = Some((e_id, eu)),
            CurveKind::Ellipse(_) if rim_eu.is_none() => rim_eu = Some((e_id, eu)),
            _ => {}
        }
    }
    let (ea_id, eu_a) = seam_eu.expect("cylinder must have line seam edge");
    let (eb_id, eu_b) = rim_eu.expect("cylinder must have circular rim edge");
    let mid_a = edge::interval(&cyl, ea_id).unwrap().evaluate(0.5);
    let mid_b = edge::interval(&cyl, eb_id).unwrap().evaluate(0.5);
    assert!(
        (mid_a - mid_b).abs() > 1.0,
        "test requires distinct midpoint parameters: {mid_a} vs {mid_b}"
    );
    let d_a = -1.5;
    let d_b = -2.5;
    let opts = eu3::BinormalOptions::default();
    let ba = eu3::evaluate_binormal(&k_mut, &mut cyl, eu_a, mid_a, false, &opts).unwrap();
    let bb = eu3::evaluate_binormal(&k_mut, &mut cyl, eu_b, mid_b, false, &opts).unwrap();
    let bb_buggy = eu3::evaluate_binormal(&k_mut, &mut cyl, eu_b, mid_a, false, &opts).unwrap();
    let pa = ba.point + ba.face_normal.unitize().unwrap() * d_a;
    let pb = bb.point + bb.face_normal.unitize().unwrap() * d_b;
    let pb_buggy = bb_buggy.point + bb_buggy.face_normal.unitize().unwrap() * d_b;
    let expected = Point3::new(
        0.5 * (pa.x + pb.x),
        0.5 * (pa.y + pb.y),
        0.5 * (pa.z + pb.z),
    );
    let buggy = Point3::new(
        0.5 * (pa.x + pb_buggy.x),
        0.5 * (pa.y + pb_buggy.y),
        0.5 * (pa.z + pb_buggy.z),
    );
    assert!(
        expected.distance(buggy) > 1.0,
        "reusing mid_param_a for eu_b must produce a distinct point"
    );
    let got = expected_edge_midpoint(&k_mut, &mut cyl, eu_a, d_a, eu_b, d_b).unwrap();
    assert!(
        got.distance(expected) < 1e-9,
        "expected_edge_midpoint mismatch: got {got:?} vs expected {expected:?}"
    );
    assert!(
        got.distance(buggy) > 1.0,
        "expected_edge_midpoint must not reuse mid_param_a for eu_b"
    );
    let _ = eu1::edge(&cyl, eu_a).unwrap();
}

#[test]
fn s3_box_shell_closed_and_open_top_arrangement_and_windings() {
    use offset_fixture::planar_faces_at;
    use solidcore::math::Point3;
    use solidcore::offset::construction::arrangement::{build_arrangement, ArrangementOptions};
    use solidcore::offset::construction::mitres::{
        build_raw_offset_surface, MitreOptions, OffsetSpec,
    };
    use solidcore::primitive::api_primitives::create_box;
    use std::collections::BTreeSet;

    let mut k = Kernel::default();

    // 1. Closed box shell (40 x 30 x 20, t = -2): 3 cells -> (0,0), (1,0), (1,1).
    let mut b_closed = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 20.0).unwrap();
    b_closed.refresh_cached_topology();
    let raw_closed = build_raw_offset_surface(
        &k,
        &mut b_closed,
        &OffsetSpec::Shell {
            thickness: -2.0,
            open_faces: BTreeSet::new(),
        },
        &MitreOptions::default(),
    )
    .unwrap();
    let arr_closed = build_arrangement(
        &mut k,
        Some(&b_closed),
        &raw_closed,
        &ArrangementOptions::default(),
    )
    .unwrap();
    let mut w_closed = arr_closed.verify_winding_consistency().unwrap();
    w_closed.sort_unstable();
    assert_eq!(w_closed, vec![(0, 0), (1, 0), (1, 1)]);

    // 2. Open-top box shell (z = 20 open, t = -2): opening piece has (mult_b = +-1, mult_sigma = mult_b),
    //    rim pieces have mult_sigma = 0.
    let mut b_open = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 20.0).unwrap();
    b_open.refresh_cached_topology();
    let top_faces: BTreeSet<FaceId> = planar_faces_at(&k, &b_open, 2, 20.0).into_iter().collect();
    assert_eq!(top_faces.len(), 1);
    let raw_open = build_raw_offset_surface(
        &k,
        &mut b_open,
        &OffsetSpec::Shell {
            thickness: -2.0,
            open_faces: top_faces,
        },
        &MitreOptions::default(),
    )
    .unwrap();
    let arr_open = build_arrangement(
        &mut k,
        Some(&b_open),
        &raw_open,
        &ArrangementOptions::default(),
    )
    .unwrap();
    let mut w_open = arr_open.verify_winding_consistency().unwrap();
    w_open.sort_unstable();
    assert_eq!(w_open, vec![(0, 0), (1, 0), (1, 1)]);

    let opening_pieces: Vec<_> = arr_open
        .pieces
        .iter()
        .filter(|p| p.mult_b.abs() == 1 && p.mult_sigma == p.mult_b)
        .collect();
    assert_eq!(
        opening_pieces.len(),
        1,
        "open-top shell must have 1 opening piece where B and Sigma coincide"
    );
    let rim_pieces: Vec<_> = arr_open
        .pieces
        .iter()
        .filter(|p| p.mult_b.abs() == 1 && p.mult_sigma == 0)
        .collect();
    assert_eq!(
        rim_pieces.len(),
        6,
        "5 unmoved box walls + 1 outer z=20 rim piece must have mult_b=+-1, mult_sigma=0"
    );
}

#[test]
fn s3_thin_floor_coincident_planes_cancel_multiplicity() {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::math::Point3;
    use solidcore::offset::construction::arrangement::{build_arrangement, ArrangementOptions};
    use solidcore::offset::construction::mitres::{
        build_raw_offset_surface, MitreOptions, OffsetSpec,
    };
    use solidcore::primitive::api_primitives::create_box;
    use std::collections::BTreeSet;

    let mut k = Kernel::default();
    let base = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 30.0, 20.0, 10.0).unwrap();
    let pocket = create_box(&mut k, Point3::new(5.0, 5.0, 4.0), 20.0, 10.0, 8.0).unwrap();
    let mut block = boolean_difference(&mut k, base, pocket).unwrap();
    block.refresh_cached_topology();

    // At thickness = -2 on a 4 mm floor (z=0 and z=4), both floor offsets land at z = 2
    // with opposite outward orientations, so their overlapping patch cancels to mult_sigma = 0.
    let raw = build_raw_offset_surface(
        &k,
        &mut block,
        &OffsetSpec::Shell {
            thickness: -2.0,
            open_faces: BTreeSet::new(),
        },
        &MitreOptions::default(),
    )
    .unwrap();
    let arr =
        build_arrangement(&mut k, Some(&block), &raw, &ArrangementOptions::default()).unwrap();
    let windings = arr.verify_winding_consistency().unwrap();

    assert!(
        arr.pieces
            .iter()
            .any(|p| p.sources_sigma.len() == 2 && p.mult_sigma == 0),
        "coincident opposite floor offsets at z=2 must cancel to mult_sigma == 0"
    );
    assert!(windings.contains(&(1, 0)), "solid walls must have (1, 0)");
    assert!(
        windings.contains(&(1, 1)),
        "thick-wall cavity ring must have (1, 1)"
    );
}

#[test]
fn s3_plate_with_hole_and_crossing_offsets_no_skip_list() {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::math::Point3;
    use solidcore::offset::construction::arrangement::{build_arrangement, ArrangementOptions};
    use solidcore::offset::construction::mitres::{
        build_raw_offset_surface, MitreOptions, OffsetSpec,
    };
    use solidcore::primitive::api_primitives::{create_box, create_cylinder};
    use std::collections::BTreeSet;

    let mut k = Kernel::default();
    let base = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 12.0).unwrap();
    let cyl = create_cylinder(&mut k, Point3::new(10.0, 15.0, -2.0), 4.0, 16.0).unwrap();
    let mut plate = boolean_difference(&mut k, base, cyl).unwrap();
    plate.refresh_cached_topology();

    // Outer x=0 face moves to x=4 while hole (radius 4 at x=10) expands to radius 8 (x=2),
    // forcing non-adjacent offset sheets to intersect globally with no skip list.
    let raw = build_raw_offset_surface(
        &k,
        &mut plate,
        &OffsetSpec::Shell {
            thickness: -4.0,
            open_faces: BTreeSet::new(),
        },
        &MitreOptions::default(),
    )
    .unwrap();
    let arr =
        build_arrangement(&mut k, Some(&plate), &raw, &ArrangementOptions::default()).unwrap();
    let windings = arr.verify_winding_consistency().unwrap();

    assert!(windings.contains(&(0, 0)), "windings={windings:?}");
    assert!(windings.contains(&(1, 0)), "windings={windings:?}");
    assert!(windings.contains(&(1, 1)), "windings={windings:?}");
    assert!(
        windings.contains(&(1, -1)),
        "crossed crescent where expanded hole exceeds outer x=4 wall must yield (1, -1), got {windings:?}"
    );
    assert!(
        arr.pieces
            .iter()
            .any(|p| p.sources_sigma.len() >= 2 && p.mult_sigma == 0),
        "non-crossing hole interior of decomposed planar sheet must cancel (+1) + (-1) to mult_sigma == 0"
    );
}

#[test]
fn s3_thicken_parabolic_sheet_and_analytic_solids_arrangement() {
    use solidcore::math::Point3;
    use solidcore::offset::construction::arrangement::{build_arrangement, ArrangementOptions};
    use solidcore::offset::construction::mitres::{
        build_raw_offset_surface, MitreOptions, OffsetSpec,
    };
    use solidcore::primitive::api_primitives::{create_sphere, create_torus};
    use std::collections::BTreeSet;

    let mut k = Kernel::default();

    // 1. Parabolic sheet thicken (-1, 1): source_brep = None -> cells (0,0) and (0,1).
    let mut sheet = parabola_sheet(&mut k, false);
    let raw_thicken = build_raw_offset_surface(
        &k,
        &mut sheet,
        &OffsetSpec::Thicken { d1: -1.0, d2: 1.0 },
        &MitreOptions::default(),
    )
    .unwrap();
    let arr_thicken =
        build_arrangement(&mut k, None, &raw_thicken, &ArrangementOptions::default()).unwrap();
    let mut w_thicken = arr_thicken.verify_winding_consistency().unwrap();
    w_thicken.sort_unstable();
    assert_eq!(w_thicken, vec![(0, 0), (0, 1)]);

    // 2. Closed sphere (R = 10, t = -2) -> (0,0), (1,0), (1,1).
    let mut sph = create_sphere(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0).unwrap();
    sph.refresh_cached_topology();
    let raw_sph = build_raw_offset_surface(
        &k,
        &mut sph,
        &OffsetSpec::Shell {
            thickness: -2.0,
            open_faces: BTreeSet::new(),
        },
        &MitreOptions::default(),
    )
    .unwrap();
    let arr_sph =
        build_arrangement(&mut k, Some(&sph), &raw_sph, &ArrangementOptions::default()).unwrap();
    let mut w_sph = arr_sph.verify_winding_consistency().unwrap();
    w_sph.sort_unstable();
    assert_eq!(w_sph, vec![(0, 0), (1, 0), (1, 1)]);

    // 3. Regular torus (R = 20, r = 5, t = -1) -> (0,0), (1,0), (1,1).
    let mut tor = create_torus(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 5.0).unwrap();
    tor.refresh_cached_topology();
    let raw_tor_reg = build_raw_offset_surface(
        &k,
        &mut tor,
        &OffsetSpec::Shell {
            thickness: -1.0,
            open_faces: BTreeSet::new(),
        },
        &MitreOptions::default(),
    )
    .unwrap();
    let arr_tor_reg = build_arrangement(
        &mut k,
        Some(&tor),
        &raw_tor_reg,
        &ArrangementOptions::default(),
    )
    .unwrap();
    let mut w_tor_reg = arr_tor_reg.verify_winding_consistency().unwrap();
    w_tor_reg.sort_unstable();
    assert_eq!(w_tor_reg, vec![(0, 0), (1, 0), (1, 1)]);

    // 4. Inverted swallowtail torus (R = 20, r = 5, t = -7) -> inverted sheet gives w_Sigma = -1,
    //    so no cavity cell (1, >= 1) exists.
    let raw_tor_inv = build_raw_offset_surface(
        &k,
        &mut tor,
        &OffsetSpec::Shell {
            thickness: -7.0,
            open_faces: BTreeSet::new(),
        },
        &MitreOptions::default(),
    )
    .unwrap();
    let arr_tor_inv = build_arrangement(
        &mut k,
        Some(&tor),
        &raw_tor_inv,
        &ArrangementOptions::default(),
    )
    .unwrap();
    let mut w_tor_inv = arr_tor_inv.verify_winding_consistency().unwrap();
    w_tor_inv.sort_unstable();
    assert_eq!(w_tor_inv, vec![(0, 0), (1, -1), (1, 0)]);
}

#[test]
fn s4_shell_box_closed_open_top_and_outward_labels_and_shells() {
    use solidcore::math::Point3;
    use solidcore::offset::construction::arrangement::{build_arrangement, ArrangementOptions};
    use solidcore::offset::construction::labels::{label_arrangement, CellLabel, PieceRole};
    use solidcore::offset::construction::mitres::{
        build_raw_offset_surface, MitreOptions, OffsetSpec,
    };
    use solidcore::primitive::api_primitives::create_box;
    use solidcore::query::api_queries::face_bounding_box;
    use solidcore::topology::brep::p1 as bp1;
    use std::collections::BTreeSet;

    let mut k = Kernel::default();
    let mut box_b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 20.0, 20.0).unwrap();
    box_b.refresh_cached_topology();

    // 1. Closed box shelled -2.0 -> 2 boundary shells, 1 sealed void, 0 openings.
    let spec_closed = OffsetSpec::Shell {
        thickness: -2.0,
        open_faces: BTreeSet::new(),
    };
    let raw_closed =
        build_raw_offset_surface(&k, &mut box_b, &spec_closed, &MitreOptions::default()).unwrap();
    let arr_closed = build_arrangement(
        &mut k,
        Some(&box_b),
        &raw_closed,
        &ArrangementOptions::default(),
    )
    .unwrap();
    let lbl_closed = label_arrangement(&k, &arr_closed, Some(&raw_closed), &spec_closed).unwrap();
    assert_eq!(lbl_closed.boundary_shells.len(), 2);
    assert_eq!(lbl_closed.sealed_void_count(), 1);
    assert_eq!(lbl_closed.opening_piece_count(), 0);
    assert_eq!(lbl_closed.material_components.len(), 1);
    assert_eq!(lbl_closed.cavity_components.len(), 1);
    assert!(!lbl_closed.cavity_components[0].is_open);

    // Pick top face z == 20.
    let mut open_faces = BTreeSet::new();
    for f in bp1::faces(&box_b, None).unwrap() {
        let bb = face_bounding_box(&k, &box_b, f, true).unwrap();
        if bb.min().z > 19.9 && bb.max().z > 19.9 {
            open_faces.insert(f);
        }
    }
    assert_eq!(open_faces.len(), 1);

    // 2. Open-top box shelled -2.0 -> 1 boundary shell, 0 sealed voids, 1 open cavity + opening.
    let spec_open = OffsetSpec::Shell {
        thickness: -2.0,
        open_faces: open_faces.clone(),
    };
    let raw_open =
        build_raw_offset_surface(&k, &mut box_b, &spec_open, &MitreOptions::default()).unwrap();
    let arr_open = build_arrangement(
        &mut k,
        Some(&box_b),
        &raw_open,
        &ArrangementOptions::default(),
    )
    .unwrap();
    let lbl_open = label_arrangement(&k, &arr_open, Some(&raw_open), &spec_open).unwrap();
    assert_eq!(lbl_open.boundary_shells.len(), 1);
    assert_eq!(lbl_open.sealed_void_count(), 0);
    assert_eq!(lbl_open.cavity_components.len(), 1);
    assert!(lbl_open.cavity_components[0].is_open);
    assert_eq!(lbl_open.opening_piece_count(), 1);
    assert_eq!(lbl_open.material_components.len(), 1);
    assert!(lbl_open
        .cells
        .iter()
        .any(|c| c.w_b == 1 && c.w_sigma == 0 && c.label == CellLabel::Material));
    assert!(lbl_open
        .cells
        .iter()
        .any(|c| c.w_b == 1 && c.w_sigma == 1 && c.label == CellLabel::Cavity));
    assert!(lbl_open
        .pieces
        .iter()
        .any(|p| matches!(p.role, PieceRole::Opening)));

    // 3. Outward shell +2.0 open at top -> 1 boundary shell, 0 sealed voids, 1 open cavity.
    let spec_out = OffsetSpec::Shell {
        thickness: 2.0,
        open_faces,
    };
    let raw_out =
        build_raw_offset_surface(&k, &mut box_b, &spec_out, &MitreOptions::default()).unwrap();
    let arr_out = build_arrangement(
        &mut k,
        Some(&box_b),
        &raw_out,
        &ArrangementOptions::default(),
    )
    .unwrap();
    let lbl_out = label_arrangement(&k, &arr_out, Some(&raw_out), &spec_out).unwrap();
    assert_eq!(lbl_out.boundary_shells.len(), 1);
    assert_eq!(lbl_out.sealed_void_count(), 0);
    assert_eq!(lbl_out.cavity_components.len(), 1);
    assert!(lbl_out.cavity_components[0].is_open);
    assert_eq!(lbl_out.opening_piece_count(), 1);
    assert_eq!(lbl_out.material_components.len(), 1);
    assert!(lbl_out
        .cells
        .iter()
        .any(|c| c.w_b == 0 && c.w_sigma == 1 && c.label == CellLabel::Material));
}

#[test]
fn s4_no_room_refusal_cube_and_swallowtail_torus() {
    use solidcore::error::offset::OffsetFailure;
    use solidcore::error::{ErrorKind, Reason, SM_ERR_INVALID_INPUT};
    use solidcore::math::Point3;
    use solidcore::offset::construction::arrangement::{build_arrangement, ArrangementOptions};
    use solidcore::offset::construction::labels::label_arrangement;
    use solidcore::offset::construction::mitres::{
        build_raw_offset_surface, MitreOptions, OffsetSpec,
    };
    use solidcore::primitive::api_primitives::{create_box, create_torus};
    use std::collections::BTreeSet;

    let mut k = Kernel::default();
    let mut cube = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
    cube.refresh_cached_topology();

    // 1. Cube of side 10 shelled at exact half-width (-5.0) collapses all offset edges to (5,5,5) -> NO_ROOM in S2.
    {
        let spec_half = OffsetSpec::Shell {
            thickness: -5.0,
            open_faces: BTreeSet::new(),
        };
        let err = build_raw_offset_surface(&k, &mut cube, &spec_half, &MitreOptions::default())
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::OffsetCollapses, "{err:?}");
        assert_eq!(err.sm_status(), Some(SM_ERR_INVALID_INPUT), "{err:?}");
        assert!(
            matches!(
                err.failure().map(|f| &f.reason),
                Some(Reason::Offset(OffsetFailure::ShellLeavesNoCavity { distance }))
                    if (*distance + 5.0).abs() <= 1e-12
            ),
            "{err:?}"
        );
    }

    // 2. Cube shelled -6.0 (inverted inner cube, w_Sigma = -1) -> NO_ROOM in S4.
    {
        let spec_over = OffsetSpec::Shell {
            thickness: -6.0,
            open_faces: BTreeSet::new(),
        };
        let raw =
            build_raw_offset_surface(&k, &mut cube, &spec_over, &MitreOptions::default()).unwrap();
        let arr =
            build_arrangement(&mut k, Some(&cube), &raw, &ArrangementOptions::default()).unwrap();
        let err = label_arrangement(&k, &arr, Some(&raw), &spec_over).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::OffsetCollapses, "{err:?}");
        assert_eq!(err.sm_status(), Some(SM_ERR_INVALID_INPUT), "{err:?}");
        assert!(
            matches!(
                err.failure().map(|f| &f.reason),
                Some(Reason::Offset(OffsetFailure::ShellLeavesNoCavity { distance }))
                    if (*distance + 6.0).abs() <= 1e-12
            ),
            "{err:?}"
        );
    }

    // 3. Uniform 4 mm thick cup shelled -2.0 closed leaves zero cavity (all walls cancel to (1,0)) -> NO_ROOM in S4.
    {
        use solidcore::boolean::api_brep::boolean_difference;
        let outer = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 20.0, 10.0).unwrap();
        let pocket = create_box(&mut k, Point3::new(4.0, 4.0, 4.0), 12.0, 12.0, 8.0).unwrap();
        let mut cup = boolean_difference(&mut k, outer, pocket).unwrap();
        cup.refresh_cached_topology();
        let spec_cup = OffsetSpec::Shell {
            thickness: -2.0,
            open_faces: BTreeSet::new(),
        };
        let raw =
            build_raw_offset_surface(&k, &mut cup, &spec_cup, &MitreOptions::default()).unwrap();
        let arr =
            build_arrangement(&mut k, Some(&cup), &raw, &ArrangementOptions::default()).unwrap();
        let err = label_arrangement(&k, &arr, Some(&raw), &spec_cup).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::OffsetCollapses, "{err:?}");
        assert_eq!(err.sm_status(), Some(SM_ERR_INVALID_INPUT), "{err:?}");
        assert!(
            matches!(
                err.failure().map(|f| &f.reason),
                Some(Reason::Offset(OffsetFailure::ShellLeavesNoCavity { distance }))
                    if (*distance + 2.0).abs() <= 1e-12
            ),
            "{err:?}"
        );
    }

    // 4. Torus (R = 20, r = 5) shelled -7.0 (swallowtail w_Sigma = -1) -> NO_ROOM in S4.
    let mut tor = create_torus(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 5.0).unwrap();
    tor.refresh_cached_topology();
    let spec_tor = OffsetSpec::Shell {
        thickness: -7.0,
        open_faces: BTreeSet::new(),
    };
    let raw_tor =
        build_raw_offset_surface(&k, &mut tor, &spec_tor, &MitreOptions::default()).unwrap();
    let arr_tor =
        build_arrangement(&mut k, Some(&tor), &raw_tor, &ArrangementOptions::default()).unwrap();
    let err_tor = label_arrangement(&k, &arr_tor, Some(&raw_tor), &spec_tor).unwrap_err();
    assert_eq!(err_tor.kind(), ErrorKind::OffsetCollapses, "{err_tor:?}");
    assert_eq!(
        err_tor.sm_status(),
        Some(SM_ERR_INVALID_INPUT),
        "{err_tor:?}"
    );
    assert!(
        matches!(
            err_tor.failure().map(|f| &f.reason),
            Some(Reason::Offset(OffsetFailure::ShellLeavesNoCavity { distance }))
                if (*distance + 7.0).abs() <= 1e-12
        ),
        "{err_tor:?}"
    );
}

#[test]
fn s4_thin_floor_545_and_crossing_plate_labels() {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::math::Point3;
    use solidcore::offset::construction::arrangement::{build_arrangement, ArrangementOptions};
    use solidcore::offset::construction::labels::{label_arrangement, CellLabel, PieceRole};
    use solidcore::offset::construction::mitres::{
        build_raw_offset_surface, MitreOptions, OffsetSpec,
    };
    use solidcore::primitive::api_primitives::{create_box, create_cylinder};
    use std::collections::BTreeSet;

    let mut k = Kernel::default();

    // 1. Rig 545 thin floor (4 mm floor, 5 mm side walls shelled -2.0 closed): cancelled floor
    //    pieces are InternalMaterial; side walls form 1 sealed void; 2 boundary shells.
    let outer = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 30.0, 20.0, 10.0).unwrap();
    let pocket = create_box(&mut k, Point3::new(5.0, 5.0, 4.0), 20.0, 10.0, 8.0).unwrap();
    let mut block = boolean_difference(&mut k, outer, pocket).unwrap();
    block.refresh_cached_topology();
    let spec_545 = OffsetSpec::Shell {
        thickness: -2.0,
        open_faces: BTreeSet::new(),
    };
    let raw_545 =
        build_raw_offset_surface(&k, &mut block, &spec_545, &MitreOptions::default()).unwrap();
    let arr_545 = build_arrangement(
        &mut k,
        Some(&block),
        &raw_545,
        &ArrangementOptions::default(),
    )
    .unwrap();
    let lbl_545 = label_arrangement(&k, &arr_545, Some(&raw_545), &spec_545).unwrap();
    assert_eq!(lbl_545.sealed_void_count(), 1);
    assert_eq!(lbl_545.boundary_shells.len(), 2);
    assert!(
        arr_545
            .pieces
            .iter()
            .zip(&lbl_545.pieces)
            .any(|(p, lp)| p.sources_sigma.len() == 2
                && p.mult_sigma == 0
                && matches!(lp.role, PieceRole::InternalMaterial)),
        "cancelled z=2 floor pieces must be InternalMaterial"
    );

    // 2. Plate with hole and crossing offsets shelled -4.0 closed: crossed crescent (1, -1)
    //    stays Material while main (1, 1) becomes a sealed Cavity; 2 boundary shells.
    let base = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 12.0).unwrap();
    let cyl = create_cylinder(&mut k, Point3::new(10.0, 15.0, -2.0), 4.0, 16.0).unwrap();
    let mut plate = boolean_difference(&mut k, base, cyl).unwrap();
    plate.refresh_cached_topology();
    let spec_plate = OffsetSpec::Shell {
        thickness: -4.0,
        open_faces: BTreeSet::new(),
    };
    let raw_plate =
        build_raw_offset_surface(&k, &mut plate, &spec_plate, &MitreOptions::default()).unwrap();
    let arr_plate = build_arrangement(
        &mut k,
        Some(&plate),
        &raw_plate,
        &ArrangementOptions::default(),
    )
    .unwrap();
    let lbl_plate = label_arrangement(&k, &arr_plate, Some(&raw_plate), &spec_plate).unwrap();
    assert!(lbl_plate
        .cells
        .iter()
        .any(|c| c.w_b == 1 && c.w_sigma == -1 && c.label == CellLabel::Material));
    assert!(lbl_plate
        .cells
        .iter()
        .any(|c| c.w_b == 1 && c.w_sigma == 1 && c.label == CellLabel::Cavity));
    assert_eq!(lbl_plate.sealed_void_count(), 1);
    assert_eq!(lbl_plate.boundary_shells.len(), 2);
}

#[test]
fn s4_walls_touch_rig_4711_and_non_manifold_vertex() {
    use solidcore::boolean::api_brep::{boolean_difference, piecewise_merge};
    use solidcore::error::offset::{OffsetFailure, WallContact};
    use solidcore::error::{ErrorKind, SM_ERR_OFFSET_WALLS_TOUCH};
    use solidcore::math::Point3;
    use solidcore::nurbs::b_spline_surface_n_lib::p2::OrientType;
    use solidcore::offset::construction::arrangement::{
        build_arrangement, Arrangement, ArrangementCell, ArrangementOptions, ArrangementPiece,
        CellId, PieceId,
    };
    use solidcore::offset::construction::labels::label_arrangement;
    use solidcore::offset::construction::mitres::{
        build_raw_offset_surface, MitreOptions, OffsetSpec,
    };
    use solidcore::primitive::api_primitives::{create_box, create_cylinder};
    use solidcore::query::api_queries::face_bounding_box;
    use solidcore::topology::brep::p1 as bp1;
    use solidcore::topology::edgeuse::p1 as eu1;
    use solidcore::topology::face::p2 as face2;
    use std::collections::{BTreeMap, BTreeSet};

    // 1. Rig 4711: 60x40x10 block minus r3 hole at (22.5, 7) and 10x10 notch (x=25..35, front),
    //    shelled open at z == 0. At t = -2.0 the hole wall offset (r=5) touches the front wall
    //    offset (y=2) along x=22.5 -> WALLS_TOUCH; at -1.5 and -2.5 it succeeds.
    let make_4711 = |k: &mut Kernel| {
        let block = create_box(k, Point3::new(0.0, 0.0, 0.0), 60.0, 40.0, 10.0).unwrap();
        let pin = create_cylinder(k, Point3::new(22.5, 7.0, -5.0), 3.0, 20.0).unwrap();
        let notch = create_box(k, Point3::new(25.0, -5.0, -5.0), 10.0, 10.0, 20.0).unwrap();
        let holed = boolean_difference(k, block, pin).unwrap();
        let mut part = boolean_difference(k, holed, notch).unwrap();
        part.refresh_cached_topology();
        let mut open = BTreeSet::new();
        for f in bp1::faces(&part, None).unwrap() {
            let bb = face_bounding_box(k, &part, f, true).unwrap();
            if bb.min().z.abs() < 1e-6 && bb.max().z.abs() < 1e-6 {
                open.insert(f);
            }
        }
        assert_eq!(open.len(), 1);
        (part, open)
    };

    {
        let mut k = Kernel::default();
        let (mut part, open) = make_4711(&mut k);
        let spec_touch = OffsetSpec::Shell {
            thickness: -2.0,
            open_faces: open,
        };
        let raw_touch =
            build_raw_offset_surface(&k, &mut part, &spec_touch, &MitreOptions::default()).unwrap();
        let arr_touch = build_arrangement(
            &mut k,
            Some(&part),
            &raw_touch,
            &ArrangementOptions::default(),
        )
        .unwrap();
        let err = label_arrangement(&k, &arr_touch, Some(&raw_touch), &spec_touch).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::OffsetWallsTouch, "{err:?}");
        assert_eq!(err.sm_status(), Some(SM_ERR_OFFSET_WALLS_TOUCH), "{err:?}");
        assert!(
            matches!(
                err.failure().map(|f| &f.reason),
                Some(Reason::Offset(OffsetFailure::WallsTouch {
                    face: Some(_),
                    contact: WallContact::Touch,
                }))
            ),
            "{err:?}"
        );
    }

    for thickness in [-1.5, -2.5] {
        let mut k = Kernel::default();
        let (mut part, open) = make_4711(&mut k);
        let spec = OffsetSpec::Shell {
            thickness,
            open_faces: open,
        };
        let raw = build_raw_offset_surface(&k, &mut part, &spec, &MitreOptions::default()).unwrap();
        let arr =
            build_arrangement(&mut k, Some(&part), &raw, &ArrangementOptions::default()).unwrap();
        let lbl = label_arrangement(&k, &arr, Some(&raw), &spec).unwrap();
        assert_eq!(lbl.cavity_components.len(), 1, "t={thickness}");
        assert!(lbl.cavity_components[0].is_open, "t={thickness}");
        assert_eq!(lbl.sealed_void_count(), 0, "t={thickness}");
        assert_eq!(lbl.boundary_shells.len(), 1, "t={thickness}");
    }

    // 2. Non-manifold vertex pinch: two unit cubes [0,10]^3 and [10,20]^3 merged into one complex
    //    sharing only the single vertex (10,10,10) and zero edges (every edge has degree 2).
    let mut k = Kernel::default();
    let mut b1 = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
    let mut b2 = create_box(&mut k, Point3::new(10.0, 10.0, 10.0), 10.0, 10.0, 10.0).unwrap();
    b1.set_editing_enabled(true);
    b2.set_editing_enabled(true);
    let mut merged = piecewise_merge(&mut k, b1, b2, true).unwrap().result;
    merged.refresh_cached_topology();

    let regions = bp1::regions(&merged, None).unwrap();
    let inf = merged.infinite_region().unwrap();
    let mut reg_to_cell = BTreeMap::new();
    let mut cells = Vec::new();
    let mut unbounded = CellId(0);
    for r in regions {
        let cid = CellId(cells.len());
        let is_unb = r == inf;
        if is_unb {
            unbounded = cid;
        }
        reg_to_cell.insert(r, cid);
        cells.push(ArrangementCell {
            id: cid,
            region: r,
            is_unbounded: is_unb,
            boundary_pieces: Vec::new(),
        });
    }
    let mut pieces = Vec::new();
    for f in bp1::faces(&merged, None).unwrap() {
        let (fu1, fu2) = face2::faceuses(&merged, f).unwrap();
        let mut pos = None;
        let mut neg = None;
        let mut rev = false;
        for fu in [fu1, fu2].into_iter().flatten() {
            let r = eu1::faceuse_region(&merged, fu).unwrap().unwrap();
            let cid = reg_to_cell[&r];
            let orient = merged.faceuse(fu).unwrap().orientation;
            if r == inf {
                rev = orient == OrientType::Opposite;
            }
            match orient {
                OrientType::Same => pos = Some(cid),
                OrientType::Opposite => neg = Some(cid),
                OrientType::Unknown => panic!("unknown faceuse orientation"),
            }
        }
        let pid = PieceId(pieces.len());
        let (pc, nc) = (pos.unwrap(), neg.unwrap());
        pieces.push(ArrangementPiece {
            id: pid,
            face: f,
            pos_cell: pc,
            neg_cell: nc,
            mult_b: 0,
            mult_sigma: if rev { -1 } else { 1 },
            sources_b: Vec::new(),
            sources_sigma: Vec::new(),
            hole_sigma_sheets: BTreeSet::new(),
            sigma_winding: Vec::new(),
        });
        cells[pc.0].boundary_pieces.push(pid);
        cells[nc.0].boundary_pieces.push(pid);
    }
    let mut edge_face_counts: BTreeMap<solidcore::topology::EdgeId, usize> = BTreeMap::new();
    for p in &pieces {
        for e in solidcore::topology::face::p4::edges(&merged, p.face, None, false, None).unwrap() {
            *edge_face_counts.entry(e).or_insert(0) += 1;
        }
    }
    assert!(!edge_face_counts.is_empty());
    assert!(
        edge_face_counts.values().all(|&c| c == 2),
        "every edge in pinch_arr must be strictly 2-manifold so WallsTouch comes from the pinched vertex: {edge_face_counts:?}"
    );
    let pinch_arr = Arrangement {
        complex: merged,
        unbounded_cell: unbounded,
        cells,
        pieces,
        tolerance: 1e-6,
    };
    let err_pinch = label_arrangement(
        &k,
        &pinch_arr,
        None,
        &OffsetSpec::Thicken { d1: -1.0, d2: 1.0 },
    )
    .unwrap_err();
    assert_eq!(
        err_pinch.kind(),
        ErrorKind::OffsetWallsTouch,
        "{err_pinch:?}"
    );
    assert_eq!(
        err_pinch.sm_status(),
        Some(SM_ERR_OFFSET_WALLS_TOUCH),
        "{err_pinch:?}"
    );
}

#[test]
fn s4_thicken_parabolic_sheet_and_solid_offset_labels() {
    use solidcore::math::Point3;
    use solidcore::offset::construction::arrangement::{build_arrangement, ArrangementOptions};
    use solidcore::offset::construction::labels::label_arrangement;
    use solidcore::offset::construction::mitres::{
        build_raw_offset_surface, MitreOptions, OffsetSpec,
    };
    use solidcore::primitive::api_primitives::create_box;

    let mut k = Kernel::default();

    // 1. Parabolic sheet thicken (-1.0, 1.0) -> 1 material component, 0 cavities, 1 shell, 6 faces.
    let mut sheet = parabola_sheet(&mut k, false);
    let spec_thicken = OffsetSpec::Thicken { d1: -1.0, d2: 1.0 };
    let raw_thicken =
        build_raw_offset_surface(&k, &mut sheet, &spec_thicken, &MitreOptions::default()).unwrap();
    let arr_thicken =
        build_arrangement(&mut k, None, &raw_thicken, &ArrangementOptions::default()).unwrap();
    let lbl_thicken =
        label_arrangement(&k, &arr_thicken, Some(&raw_thicken), &spec_thicken).unwrap();
    assert_eq!(lbl_thicken.material_components.len(), 1);
    assert_eq!(lbl_thicken.cavity_components.len(), 0);
    assert_eq!(lbl_thicken.boundary_shells.len(), 1);
    assert_eq!(lbl_thicken.material_boundary_pieces().count(), 6);

    // 2. SolidOffset both inward (-2.0) and outward (+2.0) on [0, 20]^3.
    let mut box_b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 20.0, 20.0).unwrap();
    box_b.refresh_cached_topology();
    for distance in [-2.0, 2.0] {
        let spec = OffsetSpec::SolidOffset { distance };
        let raw =
            build_raw_offset_surface(&k, &mut box_b, &spec, &MitreOptions::default()).unwrap();
        let arr =
            build_arrangement(&mut k, Some(&box_b), &raw, &ArrangementOptions::default()).unwrap();
        let lbl = label_arrangement(&k, &arr, Some(&raw), &spec).unwrap();
        assert_eq!(lbl.material_components.len(), 1, "d={distance}");
        assert_eq!(lbl.cavity_components.len(), 0, "d={distance}");
        assert_eq!(lbl.boundary_shells.len(), 1, "d={distance}");
        assert_eq!(lbl.material_boundary_pieces().count(), 6, "d={distance}");
    }
}

/// An open sheet bent in an L along the z axis (tangency-labs/solidcraft#32027): leg a in
/// x = 0 (y 0..50) with its top at z = 10, leg b in y = 0 (x 0..80) with its top at
/// z = 10 + x / 2 when `slant` (else z = 10), both from z = 0. The legs meet square at the
/// sharp edge x = y = 0, z 0..10.
fn slanted_l_sheet(k: &mut Kernel, slant: bool) -> Brep {
    l_sheet_with_top(k, 10.0, if slant { 0.5 } else { 0.0 })
}

/// The side an L sheet ([`l_sheet_with_top`], [`slanted_alike_l_sheet`]) faces, read from the
/// input before any offset: `s` where leg a (x = 0) faces (s, 0, 0) and leg b (y = 0) faces
/// (0, s, 0), each its surface's normal turned by its outer faceuse's orientation, the normal
/// a thicken displaces along. A one-sided thicken by `d` (the request's nonzero side) puts
/// the offset legs on x = s d and y = s d, so its corner on the mitre x = y = s d.
fn l_sheet_facing(k: &Kernel, sheet: &Brep) -> f64 {
    use solidcore::nurbs::b_spline_surface_n_lib::p2::OrientType;
    use solidcore::nurbs::knots::Side;
    use solidcore::topology::brep::p1::faces;
    use solidcore::topology::face;

    let (mut leg_a, mut leg_b) = (None, None);
    for f in faces(sheet, None).unwrap() {
        let rec = sheet.face(f).unwrap();
        let fu = face::p2::outer_faceuse(sheet, f)
            .unwrap()
            .or(rec.faceuse)
            .unwrap();
        let surf = rec.surface.as_ref().unwrap();
        let dom = surf.natural_uv_domain_with_nurb(k).unwrap();
        let mut n = surf
            .evaluate_normal(k, dom.evaluate(0.5, 0.5), Side::Right, Side::Right)
            .unwrap();
        if sheet.faceuse(fu).unwrap().orientation == OrientType::Opposite {
            n = -n;
        }
        let n = n.unitize().unwrap();
        let (leg, s) = if n.x.abs() > 1.0 - 1e-6 {
            (&mut leg_a, n.x.signum())
        } else if n.y.abs() > 1.0 - 1e-6 {
            (&mut leg_b, n.y.signum())
        } else {
            panic!("an L sheet's faces are its legs: normal {n:?}");
        };
        if let Some(before) = leg.replace(s) {
            assert_eq!(before, s, "a leg's faces face alike");
        }
    }
    let (a, b) = (leg_a.unwrap(), leg_b.unwrap());
    assert_eq!(a, b, "the L's legs face alike");
    a
}

/// The L of [`slanted_l_sheet`] `height` tall: leg a's top at z = `height`, leg b's at
/// z = `height` + `slope` x (`slope` at most 0.5), so the sharp edge is x = y = 0,
/// z 0..`height`.
fn l_sheet_with_top(k: &mut Kernel, height: f64, slope: f64) -> Brep {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::curve::curve::Curve;
    use solidcore::math::{Point3, Vec3};
    use solidcore::primitive::api_curves::create_line_segment;
    use solidcore::sweep::api_brep::create_linear_sweep;

    let line = |p: Point3, q: Point3| Curve::from(create_line_segment(p, q).unwrap());
    let a = line(Point3::new(0.0, 50.0, 0.0), Point3::new(0.0, 0.0, 0.0));
    let b = line(Point3::new(0.0, 0.0, 0.0), Point3::new(80.0, 0.0, 0.0));
    let sheet = create_linear_sweep(
        k,
        &[Some(&a), Some(&b)],
        Vec3::new(0.0, 0.0, 1.0),
        height + 50.0,
        false,
    )
    .unwrap();

    // Cut away everything above the top: a prism over the xz profile, swept along y.
    let top = |x: f64| height + slope * x;
    let corners = [
        Point3::new(-10.0, -10.0, top(-10.0)),
        Point3::new(90.0, -10.0, top(90.0)),
        Point3::new(90.0, -10.0, height + 90.0),
        Point3::new(-10.0, -10.0, height + 90.0),
    ];
    let sides: Vec<Curve> = (0..4)
        .map(|i| line(corners[i], corners[(i + 1) % 4]))
        .collect();
    let refs: Vec<Option<&Curve>> = sides.iter().map(Some).collect();
    let cutter = create_linear_sweep(k, &refs, Vec3::new(0.0, 1.0, 0.0), 80.0, true).unwrap();
    let mut l = boolean_difference(k, sheet, cutter).unwrap();
    l.refresh_cached_topology();
    l
}

/// tangency-labs/solidcraft#32027, convention (α): where a sheet's free edge meets a sharp
/// edge at a slant, each face's rail meets the shared mitre at its own point. The slanted L
/// thickened by (0, d): leg a's rail (z = 10) meets the mitre x = y = c (c = ±d, by the
/// sheet's normal) at z = 10, leg b's (z = 10 + x / 2) at z = 10 + c / 2. The shared mitre
/// ends at the nearer point, the leg reaching further keeps the free segment between them,
/// and one planar corner step, the triangle (0, 0, 10), (c, c, 10), (c, c, 10 + c / 2), closes
/// `Σ` (the d = 0 side meets at the input vertex). Thickened by (-1, 1) both sides split with
/// the far leg changing sides, so the walls' end rulings cross at (0, 0, 10): each is split
/// there and each side's step is its own triangle. The square L has no corner step, and nor
/// has an L whose tops slant alike: there the rails cross the mitre at one point, which is the
/// corner's vertex. (Whether the thickened solids' volumes are right is checked through
/// Surface Offset's sheet route, #32027's second PR.)
/// A corner step from a straight segment to an apex is a plane through the segment and the
/// apex (tangency-labs/solidcraft#32027): its ruled net collapses a rail onto the apex, which
/// the plane recogniser cannot read, so the plane is made from the three points. The plane's
/// domain covers the triangle.
#[test]
fn s2c_corner_step_from_a_straight_segment_to_an_apex_is_a_plane() {
    use solidcore::curve::curve::Curve;
    use solidcore::curve::line::Line;
    use solidcore::geom::vector2d::Point2;
    use solidcore::math::Point3;
    use solidcore::offset::construction::mitres::edges::{
        build_corner_step_surface, CornerStepRail,
    };
    use solidcore::surface::surface::p2::SurfaceKind;
    let k = Kernel::default();
    let tol = 1e-6;
    let (p0, p1, apex) = (
        Point3::new(0.0, 0.0, 10.0),
        Point3::new(2.0, 2.0, 10.0),
        Point3::new(1.0, -1.0, 9.5),
    );
    let curve = Curve::from(Line::from_points(p0, p1, 3));
    let segment = CornerStepRail::Segment {
        interval: curve.natural_interval(),
        curve: Box::new(curve),
    };
    for (one, two) in [
        (segment.clone(), CornerStepRail::Apex(apex)),
        (CornerStepRail::Apex(apex), segment),
    ] {
        let surface = build_corner_step_surface(&k, &one, &two, tol).unwrap();
        let SurfaceKind::Plane(plane) = surface.kind() else {
            panic!("{:?}", surface.kind());
        };
        let (o, n) = (plane.position().origin(), plane.position().z_axis());
        for q in [p0, p1, apex] {
            assert!((q - o).dot(n).abs() <= 1e-12, "{q:?} off the plane");
        }
        // unit scales: a point's (u, v) is its offset along the frame's axes
        let dom = surface.natural_uv_domain_with_nurb(&k).unwrap();
        let (x, y) = (plane.position().x_axis(), plane.position().y_axis());
        for q in [p0, p1, apex] {
            let uv = Point2::new((q - o).dot(x), (q - o).dot(y));
            assert!(
                dom.contains_point(uv, 0.0),
                "{q:?} at {uv:?} outside {dom:?}"
            );
        }
    }
}

/// A step wall whose rails' nets lie in one plane is that plane though not a rectangle (a
/// slanted lamina corner's trapezoid, tangency-labs/solidcraft#32027), and one whose nets
/// twist is not, near the origin or far from it. Flatness is judged in the net's own frame and
/// the wall records the bound it proved (the distance plus its rounding, `64 ε` times the net's
/// extent), so a net so long that the rounding alone passes `tol` gets no plane: a wall 1e9
/// long warped by 1e-5 out of its plane (10 `tol`) stays ruled (review of #32958; the
/// exact branch accepted it to `64 ε` times the length, 1.4e-5, and the wall recorded 0).
#[test]
fn s2c_a_flat_trapezoid_step_wall_is_a_plane_and_a_twisted_one_is_not() {
    use solidcore::curve::curve::Curve;
    use solidcore::curve::line::Line;
    use solidcore::math::Point3;
    use solidcore::offset::construction::mitres::edges::build_step_wall_surface;
    use solidcore::surface::surface::p2::SurfaceKind;
    let k = Kernel::default();
    let tol = 1e-6;
    let wall = |a0: Point3, a1: Point3, b0: Point3, b1: Point3| {
        let (ra, rb) = (
            Curve::from(Line::from_points(a0, a1, 3)),
            Curve::from(Line::from_points(b0, b1, 3)),
        );
        build_step_wall_surface(
            &k,
            &ra,
            ra.natural_interval(),
            &rb,
            rb.natural_interval(),
            tol,
        )
        .unwrap()
    };
    let p = Point3::new;
    let trapezoid = wall(
        p(0.0, 0.0, 10.0),
        p(0.0, 50.0, 10.0),
        p(-2.0, -2.0, 10.0),
        p(-2.0, 50.0, 10.0),
    );
    assert!(
        matches!(trapezoid.surface.kind(), SurfaceKind::Plane(_)),
        "{:?}",
        trapezoid.surface.kind()
    );
    // Its bound: the rounding of a net about 52 long, well inside `tol`.
    assert!(
        (0.0..=1e-12).contains(&trapezoid.tolerance),
        "{}",
        trapezoid.tolerance
    );
    let warped_long = wall(
        p(0.0, 0.0, 0.0),
        p(1e9, 0.0, 0.0),
        p(0.0, 4.0, 0.0),
        p(8e8, 4.0, 1e-5),
    );
    assert!(
        !matches!(warped_long.surface.kind(), SurfaceKind::Plane(_)),
        "a wall 1e-5 out of its plane must not be a plane recorded within {}",
        warped_long.tolerance
    );
    assert_eq!(warped_long.tolerance, tol);
    for x in [0.0, 1e12] {
        let twisted = wall(
            p(x, 0.0, 0.0),
            p(x + 10.0, 0.0, 0.0),
            p(x, 4.0, 0.0),
            p(x + 10.0, 4.0, 0.001),
        );
        assert!(
            !matches!(twisted.surface.kind(), SurfaceKind::Plane(_)),
            "at x = {x}"
        );
    }
}

/// A flat step wall over a rational rail records the rounding of its net's division by the
/// weights (review of #32958): the rail's last point (0.1, 0.1, 1e5) with weight 0.1 divides
/// to z = 1e6 exactly in floating point, the other three points are at z = 1e6, but the true
/// point is about 5.55e-11 below. The plane z = 1e6 is still within `tol`, and the wall's
/// bound must reach that point, where the frame's rounding alone gave about 2.8e-14.
#[test]
fn s2c_a_flat_step_wall_bound_holds_its_rational_rails_rounding() {
    use solidcore::curve::curve::Curve;
    use solidcore::nurbs::b_spline_curve::p1::BSplineCurve;
    use solidcore::offset::construction::mitres::edges::build_step_wall_surface;
    use solidcore::surface::surface::p2::SurfaceKind;
    let k = Kernel::default();
    let tol = 1e-6;
    let knots = [0.0, 0.0, 1.0, 1.0];
    let rail = |a: CPoint, b: CPoint| {
        Curve::from(BSplineCurve::from_data(3, 1, 3, 1, &[a, b], &knots).unwrap())
    };
    let w = 0.1;
    let ra = rail(
        CPoint::new(0.0, 0.0, 1e6, 1.0),
        CPoint::new(2.0, 0.0, 1e6, 1.0),
    );
    let rb = rail(
        CPoint::new(0.0, 1.0, 1e6, 1.0),
        CPoint::new(0.1, 0.1, 1e5, w),
    );
    assert_eq!(1e5 / w, 1e6, "the division rounds onto the plane");
    // 1e6 - 1e5 / w, exactly (1e6 w - 1e5) / w; the product's remainder from one fused step
    let below = w.mul_add(1e6, -1e5) / w;
    assert!((5.5e-11..5.6e-11).contains(&below), "{below}");
    let wall = build_step_wall_surface(
        &k,
        &ra,
        ra.natural_interval(),
        &rb,
        rb.natural_interval(),
        tol,
    )
    .unwrap();
    let SurfaceKind::Plane(plane) = wall.surface.kind() else {
        panic!(
            "a net within tol of a plane is that plane: {:?}",
            wall.surface.kind()
        );
    };
    let (o, n) = (plane.position().origin(), plane.position().z_axis());
    assert!(o.z == 1e6 && n.x == 0.0 && n.y == 0.0, "{o:?}, {n:?}");
    assert!(
        (below..=tol).contains(&wall.tolerance),
        "the bound {} must reach the true point {below} below the plane",
        wall.tolerance
    );
}

/// A corner step whose rail has a negative weight keeps its ruled surface: the curve need not
/// lie in its control points' hull, so their lying within `tol` of a plane proves nothing (the
/// rail's middle is 4.5 `tol` off it here).
#[test]
fn s2c_a_corner_step_rail_with_a_negative_weight_is_not_taken_flat() {
    use solidcore::curve::curve::Curve;
    use solidcore::curve::line::Line;
    use solidcore::math::Point3;
    use solidcore::nurbs::b_spline_curve::p1::BSplineCurve;
    use solidcore::offset::construction::mitres::edges::{
        build_corner_step_surface, CornerStepRail,
    };
    use solidcore::surface::surface::p2::SurfaceKind;
    let k = Kernel::default();
    let tol = 1e-6;
    // (0, 0, 0), (5, 0, 0.5e-6), (10, 0, 0) with weights 1, -0.9, 1, stored homogeneous
    let w = -0.9;
    let cpw = [
        CPoint::new(0.0, 0.0, 0.0, 1.0),
        CPoint::new(5.0 * w, 0.0, 0.5e-6 * w, w),
        CPoint::new(10.0, 0.0, 0.0, 1.0),
    ];
    let bent = Curve::from(
        BSplineCurve::from_data(3, 2, 5, 2, &cpw, &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap(),
    );
    let straight = Curve::from(Line::from_points(
        Point3::new(0.0, 4.0, 0.0),
        Point3::new(10.0, 4.0, 0.0),
        3,
    ));
    let side = |c: Curve| CornerStepRail::Segment {
        interval: c.natural_interval(),
        curve: Box::new(c),
    };
    let surface = build_corner_step_surface(&k, &side(bent), &side(straight), tol).unwrap();
    assert!(
        !matches!(surface.kind(), SurfaceKind::Plane(_)),
        "{:?}",
        surface.kind()
    );
}

#[test]
fn s2c_thicken_slanted_lamina_corner_closes_with_a_corner_step() {
    use solidcore::math::Point3;
    use solidcore::offset::construction::arrangement::{build_arrangement, ArrangementOptions};
    use solidcore::offset::construction::labels::label_arrangement;
    use solidcore::offset::construction::mitres::{
        build_raw_offset_surface, EdgeDirection, MitreKind, MitreOptions, OffsetSpec,
        RawOffsetSurface, SheetRole,
    };
    use solidcore::surface::surface::SurfaceKind;

    // Each corner step's loop, as the points its edges start at: a plane, one simple loop
    // (no vertex twice).
    fn step_loops(raw: &RawOffsetSurface) -> Vec<Vec<Point3>> {
        raw.sheets
            .iter()
            .filter(|s| matches!(s.role, SheetRole::CornerStep { .. }))
            .map(|step| {
                assert!(
                    matches!(step.surface.kind(), SurfaceKind::Plane(_)),
                    "a corner step between straight mitre segments is a plane"
                );
                assert_eq!(step.loops.len(), 1);
                let starts: Vec<_> = step.loops[0]
                    .edges
                    .iter()
                    .map(|oe| match oe.direction {
                        EdgeDirection::Forward => raw.edges[oe.edge.0].start,
                        EdgeDirection::Reversed => raw.edges[oe.edge.0].end,
                    })
                    .collect();
                let distinct: std::collections::BTreeSet<_> = starts.iter().collect();
                assert_eq!(
                    distinct.len(),
                    starts.len(),
                    "a corner step's loop is simple"
                );
                starts.iter().map(|v| raw.vertices[v.0].point).collect()
            })
            .collect()
    }

    fn step_points(raw: &RawOffsetSurface) -> Vec<Point3> {
        let loops = step_loops(raw);
        assert_eq!(loops.len(), 1, "one corner step");
        loops.into_iter().next().unwrap()
    }

    fn same_points(got: &[Point3], want: &[Point3]) -> bool {
        got.len() == want.len()
            && want
                .iter()
                .all(|w| got.iter().any(|g| g.distance(*w) < 1e-6))
    }

    let mut k = Kernel::default();
    let mut sheet = slanted_l_sheet(&mut k, true);
    let facing = l_sheet_facing(&k, &sheet);
    let tri = |c: f64| {
        vec![
            Point3::new(0.0, 0.0, 10.0),
            Point3::new(c, c, 10.0),
            Point3::new(c, c, 10.0 + c / 2.0),
        ]
    };

    // One-sided both ways: each request's own triangle, on the side its nonzero distance
    // moves the legs to (x = y = c).
    for (d1, d2) in [(0.0, 2.0), (-2.0, 0.0)] {
        let c: f64 = facing * (d1 + d2);
        let spec = OffsetSpec::Thicken { d1, d2 };
        let raw = build_raw_offset_surface(&k, &mut sheet, &spec, &MitreOptions::default())
            .unwrap_or_else(|e| panic!("({d1}, {d2}): {e:?}"));
        let report = raw.verify_closed(&k).unwrap();
        assert!(report.is_closed(), "({d1}, {d2}): {:?}", report.defects);
        // The convention solved both lamina corners; none fell back to the vertex graph.
        assert_eq!(raw.vertex_graph_corners, Vec::new(), "({d1}, {d2})");
        assert_eq!(
            raw.sheets.len(),
            11,
            "({d1}, {d2}): 4 offset sheets, 6 step walls, 1 corner step"
        );
        assert_eq!(
            raw.edges
                .iter()
                .filter(|e| e.kind == MitreKind::CornerStep)
                .count(),
            1,
            "({d1}, {d2}): one free mitre segment"
        );
        let pts = step_points(&raw);
        assert!(
            same_points(&pts, &tri(c)),
            "({d1}, {d2}): corner step {pts:?}, want {:?}",
            tri(c)
        );

        // The face reaching further keeps the free segment: leg a (the plane x = c) where leg
        // b's rail meets the mitre lower (c < 0), leg b (y = c) otherwise; the shared mitre
        // ends at the nearer point, z = 10 + min(c / 2, 0).
        let free = raw
            .edges
            .iter()
            .find(|e| e.kind == MitreKind::CornerStep)
            .unwrap()
            .id;
        let keeper = raw
            .sheets
            .iter()
            .find(|s| {
                matches!(s.role, SheetRole::OffsetFace { .. })
                    && s.loops
                        .iter()
                        .any(|l| l.edges.iter().any(|oe| oe.edge == free))
            })
            .unwrap_or_else(|| panic!("({d1}, {d2}): no face keeps the free segment"));
        let SurfaceKind::Plane(plane) = keeper.surface.kind() else {
            panic!("({d1}, {d2}): the keeper is a plane");
        };
        let n = plane.position().z_axis();
        let along = if c < 0.0 { n.x } else { n.y };
        assert!(
            along.abs() > 1.0 - 1e-9,
            "({d1}, {d2}): the free segment is on the wrong leg (normal {n:?})"
        );
        let z_end = 10.0 + (c / 2.0).min(0.0);
        let shared_ends_there = raw.edges.iter().any(|e| {
            e.kind == MitreKind::Sharp
                && [e.start, e.end]
                    .iter()
                    .any(|v| raw.vertices[v.0].point.distance(Point3::new(c, c, z_end)) < 1e-6)
        });
        assert!(
            shared_ends_there,
            "({d1}, {d2}): the shared mitre ends at z = {z_end}"
        );

        let arr = build_arrangement(&mut k, None, &raw, &ArrangementOptions::default()).unwrap();
        let mut w = arr.verify_winding_consistency().unwrap();
        w.sort_unstable();
        assert_eq!(w, vec![(0, 0), (0, 1)], "({d1}, {d2})");
        let lbl = label_arrangement(&k, &arr, Some(&raw), &spec).unwrap();
        assert_eq!(lbl.material_components.len(), 1, "({d1}, {d2})");
        assert_eq!(lbl.cavity_components.len(), 0, "({d1}, {d2})");
        assert_eq!(lbl.boundary_shells.len(), 1, "({d1}, {d2})");
    }

    // Symmetric: both sides split, and the far leg differs between them (leg b reaches
    // further at c = 1, leg a at c = -1), so the walls' end rulings, (-1, -1, 10) to
    // (1, 1, 10) and (-1, -1, 9.5) to (1, 1, 10.5), cross at (0, 0, 10). Both are split
    // there, and each side has its own triangular step (one step over all four corners would
    // be a bow tie).
    let spec = OffsetSpec::Thicken { d1: -1.0, d2: 1.0 };
    let raw = build_raw_offset_surface(&k, &mut sheet, &spec, &MitreOptions::default()).unwrap();
    let report = raw.verify_closed(&k).unwrap();
    assert!(report.is_closed(), "(-1, 1): {:?}", report.defects);
    assert_eq!(
        raw.sheets.len(),
        12,
        "(-1, 1): 4 offset sheets, 6 walls, 2 corner steps"
    );
    assert_eq!(
        raw.edges
            .iter()
            .filter(|e| e.kind == MitreKind::CornerStep)
            .count(),
        2,
        "(-1, 1): a free segment on each side"
    );
    let crossing = Point3::new(0.0, 0.0, 10.0);
    let mut loops = step_loops(&raw);
    assert_eq!(loops.len(), 2, "(-1, 1): a step on each side");
    loops.sort_by(|p, q| p[0].x.min(p[1].x).total_cmp(&q[0].x.min(q[1].x)));
    for (pts, c) in loops.iter().zip([-1.0, 1.0]) {
        let tri = [
            crossing,
            Point3::new(c, c, 10.0),
            Point3::new(c, c, 10.0 + c / 2.0),
        ];
        assert!(same_points(pts, &tri), "(-1, 1): side {c} step {pts:?}");
    }
    // Each wall's end ruling at the corner is split at the crossing: four ruling pieces meet
    // there, and the two steps.
    let at_crossing = raw
        .edges
        .iter()
        .filter(|e| {
            [e.start, e.end]
                .iter()
                .any(|v| raw.vertices[v.0].point.distance(crossing) < 1e-9)
        })
        .count();
    assert_eq!(
        at_crossing, 4,
        "(-1, 1): the rulings' pieces at the crossing"
    );
    let arr = build_arrangement(&mut k, None, &raw, &ArrangementOptions::default()).unwrap();
    let lbl = label_arrangement(&k, &arr, Some(&raw), &spec).unwrap();
    assert_eq!(lbl.material_components.len(), 1);
    assert_eq!(lbl.boundary_shells.len(), 1);

    // Square corner: the rails meet the mitre at one point, as before.
    let mut square = slanted_l_sheet(&mut k, false);
    for (d1, d2) in [(0.0, 2.0), (-2.0, 0.0), (-1.0, 1.0)] {
        let raw = build_raw_offset_surface(
            &k,
            &mut square,
            &OffsetSpec::Thicken { d1, d2 },
            &MitreOptions::default(),
        )
        .unwrap();
        assert!(
            raw.verify_closed(&k).unwrap().is_closed(),
            "square ({d1}, {d2})"
        );
        assert_eq!(raw.sheets.len(), 10, "square ({d1}, {d2}): no corner step");
        assert!(
            !raw.sheets
                .iter()
                .any(|s| matches!(s.role, SheetRole::CornerStep { .. })),
            "square ({d1}, {d2})"
        );
    }

    // Both tops slanting alike (z = 10 + (x + y) / 2): the rails cross the mitre at one point,
    // (c, c, 10 + c / 2), which is the corner's vertex; the input vertex's projection
    // (c, c, 10) is not on either rail.
    let mut alike = slanted_alike_l_sheet(&mut k);
    let alike_facing = l_sheet_facing(&k, &alike);
    for (d1, d2) in [(0.0, 2.0), (-2.0, 0.0)] {
        let raw = build_raw_offset_surface(
            &k,
            &mut alike,
            &OffsetSpec::Thicken { d1, d2 },
            &MitreOptions::default(),
        )
        .unwrap_or_else(|e| panic!("alike ({d1}, {d2}): {e:?}"));
        let report = raw.verify_closed(&k).unwrap();
        assert!(
            report.is_closed(),
            "alike ({d1}, {d2}): {:?}",
            report.defects
        );
        assert_eq!(raw.sheets.len(), 10, "alike ({d1}, {d2}): no corner step");
        let c: f64 = alike_facing * (d1 + d2);
        let at = |p: Point3| raw.vertices.iter().any(|v| v.point.distance(p) < 1e-6);
        assert!(
            at(Point3::new(c, c, 10.0 + c / 2.0)),
            "alike ({d1}, {d2}): no vertex where the rails cross, at x = y = {c}"
        );
        assert!(
            !at(Point3::new(c, c, 10.0)),
            "alike ({d1}, {d2}): a vertex at the input vertex's projection"
        );
    }
}

/// A slanted lamina corner whose free segment is short against a long mitre
/// (tangency-labs/solidcraft#32027): the L of [`l_sheet_with_top`] 100 tall, leg b's top
/// rising as z = 100 + x / 4000, thickened by (0, 2) and (-2, 0). The rails meet the mitre
/// x = y = c (c = ±2) at z = 100 and z = 100 + c / 4000, 5e-4 apart: far past the 2 tol that
/// joins them, so the corner splits. The mitre is the line through the 100-long sharp edge,
/// reaching at least 4 spans each way (at least 800 long) and parametrised on [0, 1], so the
/// free segment spans at most 6.25e-7 of its parameter: under the 2e-6 the line trim once took
/// for a collapse, which refused this corner. The corner builds, its free segment 5e-4 long and
/// its step the triangle (0, 0, 100), (c, c, 100), (c, c, 100 + c / 4000).
#[test]
fn s2c_thicken_slanted_corner_keeps_a_short_free_segment_on_a_long_mitre() {
    use solidcore::math::Point3;
    use solidcore::offset::construction::mitres::{
        build_raw_offset_surface, EdgeDirection, MitreKind, MitreOptions, OffsetSpec, SheetRole,
    };
    use solidcore::surface::surface::SurfaceKind;

    let (height, slope) = (100.0, 2.5e-4);
    let mut k = Kernel::default();
    let mut sheet = l_sheet_with_top(&mut k, height, slope);
    let tol = sheet.tolerance();
    let facing = l_sheet_facing(&k, &sheet);
    for (d1, d2) in [(0.0, 2.0), (-2.0, 0.0)] {
        // The request's side: the corner at x = y = c.
        let c: f64 = facing * (d1 + d2);
        let spec = OffsetSpec::Thicken { d1, d2 };
        let raw = build_raw_offset_surface(&k, &mut sheet, &spec, &MitreOptions::default())
            .unwrap_or_else(|e| panic!("({d1}, {d2}): {e:?}"));
        let report = raw.verify_closed(&k).unwrap();
        assert!(report.is_closed(), "({d1}, {d2}): {:?}", report.defects);
        assert_eq!(raw.vertex_graph_corners, Vec::new(), "({d1}, {d2})");

        // The free segment: from (c, c, 100) to (c, c, 100 + c / 4000).
        let free: Vec<_> = raw
            .edges
            .iter()
            .filter(|e| e.kind == MitreKind::CornerStep)
            .collect();
        assert_eq!(free.len(), 1, "({d1}, {d2}): one free mitre segment");
        let ends = [free[0].start, free[0].end].map(|v| raw.vertices[v.0].point);
        let gap = 2.0 * slope;
        assert!(gap > 2.0 * tol, "the crossings must not join (tol {tol})");
        let want = [
            Point3::new(c, c, height),
            Point3::new(c, c, height + c * slope),
        ];
        assert!(
            want.iter()
                .all(|w| ends.iter().any(|e| e.distance(*w) < 1e-6)),
            "({d1}, {d2}): free segment {ends:?}, want {want:?}"
        );
        assert!(
            (ends[0].distance(ends[1]) - gap).abs() < 1e-7,
            "({d1}, {d2}): free segment {ends:?}"
        );

        // One corner step, the plane triangle on the input vertex and the free segment.
        let steps: Vec<_> = raw
            .sheets
            .iter()
            .filter(|s| matches!(s.role, SheetRole::CornerStep { .. }))
            .collect();
        assert_eq!(steps.len(), 1, "({d1}, {d2}): one corner step");
        assert!(
            matches!(steps[0].surface.kind(), SurfaceKind::Plane(_)),
            "({d1}, {d2}): {:?}",
            steps[0].surface.kind()
        );
        let tri = [Point3::new(0.0, 0.0, height), want[0], want[1]];
        let pts: Vec<_> = steps[0].loops[0]
            .edges
            .iter()
            .map(|oe| {
                let e = &raw.edges[oe.edge.0];
                let v = match oe.direction {
                    EdgeDirection::Forward => e.start,
                    EdgeDirection::Reversed => e.end,
                };
                raw.vertices[v.0].point
            })
            .collect();
        assert!(
            pts.len() == 3
                && tri
                    .iter()
                    .all(|t| pts.iter().any(|p| p.distance(*t) < 1e-6)),
            "({d1}, {d2}): corner step {pts:?}"
        );
    }
}

/// The L of [`slanted_l_sheet`] with both tops slanting alike: cut above the plane
/// z = 10 + (x + y) / 2, so leg a's top is z = 10 + y / 2 and leg b's z = 10 + x / 2.
fn slanted_alike_l_sheet(k: &mut Kernel) -> Brep {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::curve::curve::Curve;
    use solidcore::math::{Point3, Vec3};
    use solidcore::primitive::api_curves::create_line_segment;
    use solidcore::sweep::api_brep::create_linear_sweep;

    let line = |p: Point3, q: Point3| Curve::from(create_line_segment(p, q).unwrap());
    let a = line(Point3::new(0.0, 50.0, 0.0), Point3::new(0.0, 0.0, 0.0));
    let b = line(Point3::new(0.0, 0.0, 0.0), Point3::new(80.0, 0.0, 0.0));
    let sheet = create_linear_sweep(
        k,
        &[Some(&a), Some(&b)],
        Vec3::new(0.0, 0.0, 1.0),
        60.0,
        false,
    )
    .unwrap();

    // A prism over the profile in y = -10 (its bottom on the plane), swept along the plane's
    // y slope (0, 1, 1/2) past y = 80.
    let top = |x: f64| 10.0 + (x - 10.0) / 2.0;
    let corners = [
        Point3::new(-10.0, -10.0, top(-10.0)),
        Point3::new(90.0, -10.0, top(90.0)),
        Point3::new(90.0, -10.0, 150.0),
        Point3::new(-10.0, -10.0, 150.0),
    ];
    let sides: Vec<Curve> = (0..4)
        .map(|i| line(corners[i], corners[(i + 1) % 4]))
        .collect();
    let refs: Vec<Option<&Curve>> = sides.iter().map(Some).collect();
    let dir = Vec3::new(0.0, 1.0, 0.5);
    let length = 100.0 * dir.length();
    let cutter = create_linear_sweep(k, &refs, dir.unitize().unwrap(), length, true).unwrap();
    let mut l = boolean_difference(k, sheet, cutter).unwrap();
    l.refresh_cached_topology();
    l
}

#[test]
fn s5_shell_box_closed_open_top_outward_and_solid_offset() {
    use offset_fixture::planar_faces_at;
    use solidcore::math::Point3;
    use solidcore::offset::construction::extract::{construct_offset_solid, ConstructionOptions};
    use solidcore::offset::construction::mitres::OffsetSpec;
    use solidcore::primitive::api_primitives::create_box;
    use solidcore::query::api_queries::brep_material_census;
    use solidcore::topology::brep::p1 as bp1;
    use std::collections::BTreeSet;

    let mut k = Kernel::default();
    let opts = ConstructionOptions::default();

    // 1. Closed box 40 x 30 x 20 shelled -2: (1, 1), V = 24000 - 36*26*16 = 9024, 12 faces.
    let mut b_closed = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 20.0).unwrap();
    b_closed.refresh_cached_topology();
    let mut out_closed = construct_offset_solid(
        &mut k,
        &mut b_closed,
        &OffsetSpec::Shell {
            thickness: -2.0,
            open_faces: BTreeSet::new(),
        },
        &opts,
    )
    .unwrap();
    assert!(brep_is_manifold_solid(&out_closed).unwrap());
    assert_eq!(
        check_brep(&mut k, &mut out_closed, CheckLevel::Level2)
            .unwrap()
            .failures()
            .count(),
        0
    );
    assert_eq!(brep_material_census(&out_closed).unwrap(), (1, 1));
    assert_eq!(bp1::faces(&out_closed, None).unwrap().len(), 12);
    let vol_closed = volume(&k, &mut out_closed).unwrap();
    assert!(
        (vol_closed - 9024.0).abs() <= 1e-6,
        "closed box shell vol {vol_closed} vs 9024"
    );

    // 2. Open-top box 40 x 30 x 20 shelled -2: (1, 0), V = 24000 - 36*26*18 = 7152, 11 faces.
    let top = planar_faces_at(&k, &b_closed, 2, 20.0);
    assert_eq!(top.len(), 1);
    let mut out_open = construct_offset_solid(
        &mut k,
        &mut b_closed,
        &OffsetSpec::Shell {
            thickness: -2.0,
            open_faces: top.iter().copied().collect(),
        },
        &opts,
    )
    .unwrap();
    assert!(brep_is_manifold_solid(&out_open).unwrap());
    assert_eq!(
        check_brep(&mut k, &mut out_open, CheckLevel::Level2)
            .unwrap()
            .failures()
            .count(),
        0
    );
    assert_eq!(brep_material_census(&out_open).unwrap(), (1, 0));
    assert_eq!(bp1::faces(&out_open, None).unwrap().len(), 11);
    let vol_open = volume(&k, &mut out_open).unwrap();
    assert!(
        (vol_open - 7152.0).abs() <= 1e-6,
        "open box shell vol {vol_open} vs 7152"
    );

    // 3. Outward closed box 40 x 30 x 20 shelled +2: (1, 1), V = 44*34*24 - 24000 = 11904.
    let mut out_outward = construct_offset_solid(
        &mut k,
        &mut b_closed,
        &OffsetSpec::Shell {
            thickness: 2.0,
            open_faces: BTreeSet::new(),
        },
        &opts,
    )
    .unwrap();
    assert!(brep_is_manifold_solid(&out_outward).unwrap());
    assert_eq!(
        check_brep(&mut k, &mut out_outward, CheckLevel::Level2)
            .unwrap()
            .failures()
            .count(),
        0
    );
    assert_eq!(brep_material_census(&out_outward).unwrap(), (1, 1));
    assert_eq!(bp1::faces(&out_outward, None).unwrap().len(), 12);
    let vol_outward = volume(&k, &mut out_outward).unwrap();
    assert!(
        (vol_outward - 11904.0).abs() <= 1e-6,
        "outward box shell vol {vol_outward} vs 11904"
    );

    // 4. SolidOffset inward (-2) and outward (+2) on [0, 20]^3 -> (1, 0), 6 faces, exact cubes.
    let mut cube = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 20.0, 20.0).unwrap();
    cube.refresh_cached_topology();
    for (d, want) in [(-2.0, 4096.0), (2.0, 13824.0)] {
        let mut solid = construct_offset_solid(
            &mut k,
            &mut cube,
            &OffsetSpec::SolidOffset { distance: d },
            &opts,
        )
        .unwrap();
        assert!(brep_is_manifold_solid(&solid).unwrap());
        assert_eq!(
            check_brep(&mut k, &mut solid, CheckLevel::Level2)
                .unwrap()
                .failures()
                .count(),
            0
        );
        assert_eq!(brep_material_census(&solid).unwrap(), (1, 0));
        assert_eq!(bp1::faces(&solid, None).unwrap().len(), 6);
        let got = volume(&k, &mut solid).unwrap();
        assert!(
            (got - want).abs() <= 1e-6,
            "SolidOffset d={d}: {got} vs {want}"
        );
    }
}

#[test]
fn s5_analytic_solids_cup_sphere_torus_and_disc_rounds() {
    use offset_fixture::planar_faces_at;
    use solidcore::blend::fillet_executive::api::fillet_edges;
    use solidcore::curve::curve::CurveKind;
    use solidcore::error::{ErrorKind, Reason, SM_ERR_INVALID_INPUT};
    use solidcore::math::Point3;
    use solidcore::offset::construction::extract::{construct_offset_solid, ConstructionOptions};
    use solidcore::offset::construction::mitres::OffsetSpec;
    use solidcore::primitive::api_primitives::{
        create_box, create_cylinder, create_sphere, create_torus,
    };
    use solidcore::query::api_queries::brep_material_census;
    use std::collections::BTreeSet;
    use std::f64::consts::PI;

    let opts = ConstructionOptions::default();

    // 1. cov-shell-cylinder-cup: r=10, h=20, t=-2 open top -> pi*(100*20 - 64*18) = 2664.070570.
    {
        let mut k = Kernel::default();
        let mut cyl = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 20.0).unwrap();
        cyl.refresh_cached_topology();
        let top = planar_faces_at(&k, &cyl, 2, 20.0);
        assert_eq!(top.len(), 1);
        let mut cup = construct_offset_solid(
            &mut k,
            &mut cyl,
            &OffsetSpec::Shell {
                thickness: -2.0,
                open_faces: top.into_iter().collect(),
            },
            &opts,
        )
        .unwrap();
        assert!(brep_is_manifold_solid(&cup).unwrap());
        assert_eq!(
            check_brep(&mut k, &mut cup, CheckLevel::Level2)
                .unwrap()
                .failures()
                .count(),
            0
        );
        assert_eq!(brep_material_census(&cup).unwrap(), (1, 0));
        let want = PI * (100.0 * 20.0 - 64.0 * 18.0);
        let got = volume(&k, &mut cup).unwrap();
        assert!((got - want).abs() <= 1e-4, "cup vol {got} vs {want}");
    }

    // 2. cov-shell-closed-sphere: R=10, t=-2 closed -> 4/3*pi*(1000 - 512) = 2044.129620, (1, 1).
    {
        let mut k = Kernel::default();
        let mut sph = create_sphere(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0).unwrap();
        sph.refresh_cached_topology();
        let mut out = construct_offset_solid(
            &mut k,
            &mut sph,
            &OffsetSpec::Shell {
                thickness: -2.0,
                open_faces: BTreeSet::new(),
            },
            &opts,
        )
        .unwrap();
        assert!(brep_is_manifold_solid(&out).unwrap());
        assert_eq!(brep_material_census(&out).unwrap(), (1, 1));
        let want = (4.0 / 3.0) * PI * (1000.0 - 512.0);
        let got = volume(&k, &mut out).unwrap();
        assert!((got - want).abs() <= 1e-4, "sphere vol {got} vs {want}");
    }

    // 3. cov-shell-closed-torus: R=20, r=5, t=-1 closed -> 2*pi^2*20*(25 - 16) = 3553.057584, (1, 1).
    //    At t=-5 (r + d = 0), refused with ShellLeavesNoCavity.
    {
        let mut k = Kernel::default();
        let mut tor = create_torus(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 5.0).unwrap();
        tor.refresh_cached_topology();
        let mut out = construct_offset_solid(
            &mut k,
            &mut tor,
            &OffsetSpec::Shell {
                thickness: -1.0,
                open_faces: BTreeSet::new(),
            },
            &opts,
        )
        .unwrap();
        assert!(brep_is_manifold_solid(&out).unwrap());
        assert_eq!(brep_material_census(&out).unwrap(), (1, 1));
        let want = 2.0 * PI * PI * 20.0 * (25.0 - 16.0);
        let got = volume(&k, &mut out).unwrap();
        assert!((got - want).abs() <= 1e-3, "torus vol {got} vs {want}");

        let err = construct_offset_solid(
            &mut k,
            &mut tor,
            &OffsetSpec::Shell {
                thickness: -5.0,
                open_faces: BTreeSet::new(),
            },
            &opts,
        )
        .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::OffsetCollapses, "{err:?}");
        assert!(
            matches!(
                err.failure().map(|f| &f.reason),
                Some(Reason::Offset(OffsetFailure::Collapses { radius, .. }))
                    if (*radius - 5.0).abs() <= 1e-9
            ),
            "expected torus t=-5 Collapses naming radius 5, got {err:?}"
        );

        let err_over = construct_offset_solid(
            &mut k,
            &mut tor,
            &OffsetSpec::Shell {
                thickness: -7.0,
                open_faces: BTreeSet::new(),
            },
            &opts,
        )
        .unwrap_err();
        assert_eq!(err_over.kind(), ErrorKind::OffsetCollapses, "{err_over:?}");
        assert_eq!(
            err_over.sm_status(),
            Some(SM_ERR_INVALID_INPUT),
            "{err_over:?}"
        );
        assert!(matches!(
            err_over.failure().map(|f| &f.reason),
            Some(Reason::Offset(OffsetFailure::ShellLeavesNoCavity { .. }))
        ));
    }

    // 4. cov-shell-disc-top-round-r3 (4212.755217) & r1.5 (4363.701718): cylinder R=20, h=10,
    //    top rim filleted r, shelled t=-2 open at bottom z=0.
    for (r, want) in [(3.0_f64, 4_212.755_217_f64), (1.5_f64, 4_363.701_718_f64)] {
        let mut k = Kernel {
            fixes: solidcore::kernel::UpstreamFixes::all(),
            ..Default::default()
        };
        let mut disc = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 10.0).unwrap();
        let top_edges: Vec<_> = disc
            .edges()
            .iter()
            .filter(|(_, e)| {
                let c = e.curve.as_ref().unwrap();
                matches!(c.kind(), CurveKind::Ellipse(_))
                    && c.evaluate_point(&k, e.interval.mid()).unwrap().z > 9.9
            })
            .map(|(id, _)| id)
            .collect();
        assert_eq!(top_edges.len(), 1, "disc r={r} must find 1 top rim edge");
        fillet_edges(&mut k, &mut disc, &top_edges, r, 1, 1, 1.0).unwrap();
        disc.refresh_cached_topology();
        let bottom = planar_faces_at(&k, &disc, 2, 0.0);
        assert_eq!(bottom.len(), 1);
        let mut out = construct_offset_solid(
            &mut k,
            &mut disc,
            &OffsetSpec::Shell {
                thickness: -2.0,
                open_faces: bottom.into_iter().collect(),
            },
            &opts,
        )
        .unwrap_or_else(|e| panic!("disc r={r}: {e:?}"));
        assert!(brep_is_manifold_solid(&out).unwrap(), "disc r={r}");
        assert_eq!(
            check_brep(&mut k, &mut out, CheckLevel::Level2)
                .unwrap()
                .failures()
                .count(),
            0,
            "disc r={r}"
        );
        assert_eq!(brep_material_census(&out).unwrap(), (1, 0), "disc r={r}");
        let got = volume(&k, &mut out).unwrap();
        assert!(
            (got - want).abs() <= 5e-4,
            "disc top round r={r}: got {got} vs want {want}"
        );
    }

    // Silence unused warning if create_box isn't needed in this block.
    let _ = create_box;
}

#[test]
fn s5_thicken_parabolic_sheet_one_sided_symmetric_two_spans_and_fold() {
    use solidcore::error::{ErrorKind, Reason};
    use solidcore::offset::construction::extract::{construct_offset_solid, ConstructionOptions};
    use solidcore::offset::construction::mitres::OffsetSpec;
    use solidcore::query::api_queries::brep_material_census;
    use solidcore::topology::brep::p1 as bp1;

    let opts = ConstructionOptions::default();

    // 1. One-sided thicken toward centre (+2 -> 855.403007, +5 -> 1902.888068), away (-2 -> 981.066713),
    //    symmetric (-1, 1 -> 918.234860), and two-span sheet (D3 -> 6 faces, 855.403007).
    let cases = [
        (false, 0.0, 2.0, tube(2.0, true)),
        (false, 0.0, 5.0, tube(5.0, true)),
        (false, -2.0, 0.0, tube(2.0, false)),
        (false, -1.0, 1.0, 20.0 * 2.0 * arc_length()),
        (true, 0.0, 2.0, tube(2.0, true)),
    ];
    for (two_spans, d1, d2, want) in cases {
        let mut k = Kernel::default();
        let mut sheet = parabola_sheet(&mut k, two_spans);
        let input_tol = sheet.tolerance();
        let mut solid =
            construct_offset_solid(&mut k, &mut sheet, &OffsetSpec::Thicken { d1, d2 }, &opts)
                .unwrap_or_else(|e| panic!("parabola ({d1}, {d2}, two_spans={two_spans}): {e:?}"));
        assert!(brep_is_manifold_solid(&solid).unwrap());
        assert_eq!(
            check_brep(&mut k, &mut solid, CheckLevel::Level2)
                .unwrap()
                .failures()
                .count(),
            0
        );
        assert_eq!(brep_material_census(&solid).unwrap(), (1, 0));
        assert_eq!(
            bp1::faces(&solid, None).unwrap().len(),
            6,
            "parabola thicken ({d1}, {d2}, two_spans={two_spans}) must produce 6 faces"
        );
        assert!(
            (solid.tolerance() - input_tol).abs() <= 1e-12,
            "parabola thicken ({d1}, {d2}, two_spans={two_spans}) widened tolerance: {} vs {}",
            solid.tolerance(),
            input_tol
        );
        let got = volume(&k, &mut solid).unwrap();
        let vol_tol = input_tol * 1500.0;
        assert!(
            (got - want).abs() <= vol_tol,
            "parabola ({d1}, {d2}, two_spans={two_spans}): got {got} vs want {want} (tol {vol_tol})"
        );
    }

    // 2. Fold refusal at d=11 toward the centre names largest working wall 10 (D5).
    let mut k = Kernel::default();
    let mut sheet = parabola_sheet(&mut k, false);
    let err = construct_offset_solid(
        &mut k,
        &mut sheet,
        &OffsetSpec::Thicken { d1: 0.0, d2: 11.0 },
        &opts,
    )
    .unwrap_err();
    assert_eq!(err.kind(), ErrorKind::OffsetFolds, "{err:?}");
    assert!(
        matches!(
            err.failure().map(|f| &f.reason),
            Some(Reason::Offset(OffsetFailure::Folds { largest, .. })) if (*largest - 10.0).abs() <= 1e-2
        ),
        "expected Folds naming ~10.0, got {err:?}"
    );
}

#[test]
fn s5_rigs_545_4711_316_cov_shell_again_and_crossing_plate() {
    use offset_fixture::{planar_faces_at, shell};
    use solidcore::blend::fillet_executive::api::fillet_edges;
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::error::{ErrorKind, SM_ERR_OFFSET_WALLS_TOUCH};
    use solidcore::math::Point3;
    use solidcore::offset::construction::extract::{construct_offset_solid, ConstructionOptions};
    use solidcore::offset::construction::mitres::OffsetSpec;
    use solidcore::primitive::api_primitives::{create_box, create_cylinder};
    use solidcore::query::api_queries::{brep_material_census, face_bounding_box};
    use solidcore::topology::brep::p1 as bp1;
    use std::collections::BTreeSet;
    use std::f64::consts::PI;

    let opts = ConstructionOptions::default();

    // 1. Rig 545-style thin-floor closed shell: 30x20x10 minus 20x10x6 pocket at (5,5,4), t=-2.
    //    Bottom floor cancels to solid material while side/top walls form a 480 mm^3 sealed void:
    //    (1, 1) census and V = 4800 - 480 = 4320.
    {
        let mut k = Kernel::default();
        let outer = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 30.0, 20.0, 10.0).unwrap();
        let pocket = create_box(&mut k, Point3::new(5.0, 5.0, 4.0), 20.0, 10.0, 8.0).unwrap();
        let mut block = boolean_difference(&mut k, outer, pocket).unwrap();
        block.refresh_cached_topology();
        let mut out = construct_offset_solid(
            &mut k,
            &mut block,
            &OffsetSpec::Shell {
                thickness: -2.0,
                open_faces: BTreeSet::new(),
            },
            &opts,
        )
        .unwrap();
        assert!(brep_is_manifold_solid(&out).unwrap());
        assert_eq!(
            check_brep(&mut k, &mut out, CheckLevel::Level2)
                .unwrap()
                .failures()
                .count(),
            0
        );
        assert_eq!(brep_material_census(&out).unwrap(), (1, 1));
        let got = volume(&k, &mut out).unwrap();
        assert!((got - 4320.0).abs() <= 1e-4, "thin-floor vol {got} vs 4320");
    }

    // 2. Rig 4711: -2.0 refused WallsTouch; -1.5 and -2.5 succeed as open manifold solids.
    let make_4711 = |k: &mut Kernel| {
        let block = create_box(k, Point3::new(0.0, 0.0, 0.0), 60.0, 40.0, 10.0).unwrap();
        let pin = create_cylinder(k, Point3::new(22.5, 7.0, -5.0), 3.0, 20.0).unwrap();
        let notch = create_box(k, Point3::new(25.0, -5.0, -5.0), 10.0, 10.0, 20.0).unwrap();
        let holed = boolean_difference(k, block, pin).unwrap();
        let mut part = boolean_difference(k, holed, notch).unwrap();
        part.refresh_cached_topology();
        let mut open = BTreeSet::new();
        for f in bp1::faces(&part, None).unwrap() {
            let bb = face_bounding_box(k, &part, f, true).unwrap();
            if bb.min().z.abs() < 1e-6 && bb.max().z.abs() < 1e-6 {
                open.insert(f);
            }
        }
        (part, open)
    };
    {
        let mut k = Kernel::default();
        let (mut part, open) = make_4711(&mut k);
        let err = construct_offset_solid(
            &mut k,
            &mut part,
            &OffsetSpec::Shell {
                thickness: -2.0,
                open_faces: open,
            },
            &opts,
        )
        .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::OffsetWallsTouch, "{err:?}");
        assert_eq!(err.sm_status(), Some(SM_ERR_OFFSET_WALLS_TOUCH), "{err:?}");
    }
    for t in [-1.5_f64, -2.5_f64] {
        let mut k = Kernel::default();
        let (mut part, open) = make_4711(&mut k);
        let mut out = construct_offset_solid(
            &mut k,
            &mut part,
            &OffsetSpec::Shell {
                thickness: t,
                open_faces: open,
            },
            &opts,
        )
        .unwrap();
        assert!(brep_is_manifold_solid(&out).unwrap(), "4711 t={t}");
        assert_eq!(
            check_brep(&mut k, &mut out, CheckLevel::Level2)
                .unwrap()
                .failures()
                .count(),
            0,
            "4711 t={t}"
        );
        assert_eq!(brep_material_census(&out).unwrap(), (1, 0), "4711 t={t}");
        let got = volume(&k, &mut out).unwrap();
        assert!(got > 0.0, "4711 t={t} volume must be positive: {got}");
    }

    // 3. Rig cov-shell-again (D2 revised): 70x50x30 box with R6 vertical rounds shelled -2 open
    //    on top, then shelled -0.5 open at inner wall y=-23 -> (1, 0), V = 9026.8074.
    {
        let mut k = Kernel {
            fixes: solidcore::kernel::UpstreamFixes::all(),
            ..Default::default()
        };
        let mut box_body =
            create_box(&mut k, Point3::new(-35.0, -25.0, 0.0), 70.0, 50.0, 30.0).unwrap();
        let vertical_edges: Vec<_> = box_body
            .edges()
            .iter()
            .filter(|(_, e)| {
                let c = e.curve.as_ref().unwrap();
                let p0 = c.evaluate_point(&k, e.interval.min()).unwrap();
                let p1 = c.evaluate_point(&k, e.interval.max()).unwrap();
                (p0.x - p1.x).abs() < 1e-9
                    && (p0.y - p1.y).abs() < 1e-9
                    && (p0.z - p1.z).abs() > 1.0
            })
            .map(|(id, _)| id)
            .collect();
        fillet_edges(&mut k, &mut box_body, &vertical_edges, 6.0, 1, 1, 1.0).unwrap();
        box_body.refresh_cached_topology();
        let top = planar_faces_at(&k, &box_body, 2, 30.0);
        let mut shelled = shell(&mut k, box_body, -2.0, &top).unwrap();
        shelled.refresh_cached_topology();
        let inner_wall = planar_faces_at(&k, &shelled, 1, -23.0);
        let mut out = construct_offset_solid(
            &mut k,
            &mut shelled,
            &OffsetSpec::Shell {
                thickness: -0.5,
                open_faces: inner_wall.into_iter().collect(),
            },
            &opts,
        )
        .unwrap();
        assert!(brep_is_manifold_solid(&out).unwrap(), "cov-shell-again");
        assert_eq!(
            check_brep(&mut k, &mut out, CheckLevel::Level2)
                .unwrap()
                .failures()
                .count(),
            0,
            "cov-shell-again"
        );
        assert_eq!(
            brep_material_census(&out).unwrap(),
            (1, 0),
            "cov-shell-again"
        );
        let got = volume(&k, &mut out).unwrap();
        assert!(
            (got - 9026.8074).abs() <= 1e-3,
            "cov-shell-again: vol {got} vs 9026.8074"
        );
    }

    // 4. Plate with hole & crossing offsets: 40x30x12 minus r=4 hole at (10, 15), t=-4.0 closed
    //    -> (1, 1) sealed void with crossed crescent retained as solid material.
    {
        let mut k = Kernel::default();
        let base = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 12.0).unwrap();
        let cyl = create_cylinder(&mut k, Point3::new(10.0, 15.0, -2.0), 4.0, 16.0).unwrap();
        let mut plate = boolean_difference(&mut k, base, cyl).unwrap();
        plate.refresh_cached_topology();
        let mut out = construct_offset_solid(
            &mut k,
            &mut plate,
            &OffsetSpec::Shell {
                thickness: -4.0,
                open_faces: BTreeSet::new(),
            },
            &opts,
        )
        .unwrap();
        assert!(brep_is_manifold_solid(&out).unwrap(), "crossing_plate");
        assert_eq!(
            check_brep(&mut k, &mut out, CheckLevel::Level2)
                .unwrap()
                .failures()
                .count(),
            0,
            "crossing_plate"
        );
        assert_eq!(
            brep_material_census(&out).unwrap(),
            (1, 1),
            "crossing_plate"
        );
        let got = volume(&k, &mut out).unwrap();
        let plate_vol = 40.0 * 30.0 * 12.0 - PI * 16.0 * 12.0;
        assert!(
            got > 0.0 && got < plate_vol,
            "crossing_plate: unexpected vol {got}"
        );
    }

    // 5. Rig 316 (r=2.0 -> 4394.890822, r=2.4 -> 4446.399483,
    //    r=1.5 -> inverted quarter-cylinders joining step walls to vertical walls).
    for (r, want_opt) in [
        (2.0_f64, Some(4_394.890_822_f64)),
        (2.4_f64, Some(4_446.399_483_f64)),
        (1.5_f64, None),
    ] {
        let mut k = Kernel {
            fixes: solidcore::kernel::UpstreamFixes::all(),
            ..Default::default()
        };
        let mut body = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 10.0).unwrap();
        let bottom_edges: Vec<_> = body
            .edges()
            .iter()
            .filter(|(_, e)| {
                let c = e.curve.as_ref().unwrap();
                [e.interval.min(), e.interval.max()].into_iter().all(|u| {
                    let p = c.evaluate_point(&k, u).unwrap();
                    p.z.abs() < 1e-9
                })
            })
            .map(|(id, _)| id)
            .collect();
        fillet_edges(&mut k, &mut body, &bottom_edges, r, 1, 1, 1.0).unwrap();
        body.refresh_cached_topology();
        let v_in = volume(&k, &mut body).unwrap();
        let bottom = planar_faces_at(&k, &body, 2, 0.0);
        let mut out = construct_offset_solid(
            &mut k,
            &mut body,
            &OffsetSpec::Shell {
                thickness: -2.0,
                open_faces: bottom.into_iter().collect(),
            },
            &opts,
        )
        .unwrap();
        assert!(brep_is_manifold_solid(&out).unwrap(), "316 r={r}");
        assert_eq!(
            check_brep(&mut k, &mut out, CheckLevel::Level2)
                .unwrap()
                .failures()
                .count(),
            0,
            "316 r={r}"
        );
        assert_eq!(brep_material_census(&out).unwrap(), (1, 0), "316 r={r}");
        let got = volume(&k, &mut out).unwrap();
        let want = want_opt.unwrap_or_else(|| {
            let v_cavity = 36.0 * 26.0 * 8.0
                + (37.0 * 27.0 - 36.0 * 26.0) * 1.5
                + 2.0 * (36.0 + 26.0) * (PI / 4.0) * 0.25
                + 4.0 * (PI / 2.0 - 2.0 / 3.0) * 0.125;
            v_in - v_cavity
        });
        assert!((got - want).abs() <= 5e-4, "316 r={r}: got {got} vs {want}");
    }
}

// ---- S5 on a sheet: the joined sheet offset (tangency-labs/solidcraft#32027) ---------------

/// A test tag for provenance: each source face carries its index, which the joined offset
/// hands on to the faces it makes of it.
const S6_TAG: u64 = 0x0032_027A;

/// The sheet of `curves` (one chain in a plane) swept `length` along `dir`
/// (`create_linear_sweep`): each face's normal is its curve's direction crossed with `dir`.
fn s6_swept(
    k: &mut Kernel,
    curves: &[solidcore::curve::curve::Curve],
    dir: solidcore::math::Vec3,
    length: f64,
) -> Brep {
    use solidcore::sweep::api_brep::create_linear_sweep;
    let refs: Vec<Option<&solidcore::curve::curve::Curve>> = curves.iter().map(Some).collect();
    let mut b = create_linear_sweep(k, &refs, dir, length, false).unwrap();
    b.refresh_cached_topology();
    b
}

/// The polyline through `points` in z = 0 swept 40 (or `h`) along +z.
fn s6_polyline(k: &mut Kernel, points: &[(f64, f64)], h: f64) -> Brep {
    use solidcore::curve::curve::Curve;
    use solidcore::math::{Point3, Vec3};
    use solidcore::primitive::api_curves::create_line_segment;
    let curves: Vec<Curve> = points
        .windows(2)
        .map(|w| {
            Curve::from(
                create_line_segment(
                    Point3::new(w[0].0, w[0].1, 0.0),
                    Point3::new(w[1].0, w[1].1, 0.0),
                )
                .unwrap(),
            )
        })
        .collect();
    s6_swept(k, &curves, Vec3::new(0.0, 0.0, 1.0), h)
}

/// The matrix's L: leg a (50 long, at `theta` degrees) into the corner, leg b (80) along x,
/// 40 high; the normals point away from the wedge, so a positive distance separates.
fn s6_l(k: &mut Kernel, theta: f64) -> Brep {
    let t = theta.to_radians();
    s6_polyline(
        k,
        &[
            (50.0 * det::cos(t), 50.0 * det::sin(t)),
            (0.0, 0.0),
            (80.0, 0.0),
        ],
        40.0,
    )
}

/// A block's faces with every face but those whose middles `keep` takes removed (a sheet of
/// the rest, facing out as the block's faces do).
fn s6_block_faces(k: &mut Kernel, size: [f64; 3], keep: impl Fn(&[f64; 3]) -> bool) -> Brep {
    use solidcore::math::Point3;
    use solidcore::primitive::api_primitives::create_box;
    use solidcore::topology::brep::p5 as bp5;
    let mut b = create_box(k, Point3::new(0.0, 0.0, 0.0), size[0], size[1], size[2]).unwrap();
    b.refresh_cached_topology();
    let drop: Vec<FaceId> = b
        .face_list()
        .iter()
        .copied()
        .filter(|&f| !keep(&s6_face_middle(k, &b, f)))
        .collect();
    b.set_editing_enabled(true);
    bp5::remove_faces(k, &mut b, true, &drop).unwrap();
    b.refresh_cached_topology();
    b
}

/// The point at the middle of face `f`'s parameter box.
fn s6_face_middle(k: &Kernel, b: &Brep, f: FaceId) -> [f64; 3] {
    let face = b.face(f).unwrap();
    let p = face
        .surface
        .as_ref()
        .unwrap()
        .evaluate_point(k, face.uv_domain.mid())
        .unwrap();
    [p.x, p.y, p.z]
}

/// The unit normal of the plane face `f` on the side the face faces (its upward use's).
fn s6_plane_side(b: &Brep, f: FaceId) -> [f64; 3] {
    use solidcore::nurbs::b_spline_surface_n_lib::p2::OrientType;
    use solidcore::surface::surface::SurfaceKind;
    use solidcore::topology::face::p2 as fp2;
    let face = b.face(f).unwrap();
    let SurfaceKind::Plane(plane) = face.surface.as_ref().unwrap().kind() else {
        panic!("face {f:?} is not a plane");
    };
    let n = plane.is_planar().1.unitize().unwrap();
    let up = fp2::upward_faceuse(b, f).unwrap().unwrap();
    let s = if b.faceuse(up).unwrap().orientation == OrientType::Same {
        1.0
    } else {
        -1.0
    };
    [s * n.x, s * n.y, s * n.z]
}

/// Tags each face of `b` with its index in `b`'s face list.
fn s6_tag(b: &mut Brep) {
    use solidcore::geom::attribute::{Attribute, Behavior};
    for (i, f) in b.face_list().to_vec().into_iter().enumerate() {
        b.add_attribute(
            EntityRef::Face(f),
            Attribute::long(S6_TAG, i64::try_from(i).unwrap(), Behavior::Copy),
        )
        .unwrap();
    }
}

/// The source indices face `f` of `b` carries ([`s6_tag`]), each once.
fn s6_tags(b: &Brep, f: FaceId) -> Vec<i64> {
    use solidcore::geom::attribute::AttributeValue;
    b.entity_attributes(EntityRef::Face(f))
        .into_iter()
        .filter(|(_, a)| a.attribute_id() == S6_TAG)
        .filter_map(|(_, a)| match a.value() {
            AttributeValue::Long(v) => Some(*v),
            _ => None,
        })
        .collect::<std::collections::BTreeSet<i64>>()
        .into_iter()
        .collect()
}

/// The joined sheet offset of `source` by `d` (the source tagged first).
fn s6_offset(k: &mut Kernel, source: &mut Brep, d: f64) -> solidcore::Result<Brep> {
    use solidcore::offset::construction::extract::ConstructionOptions;
    use solidcore::offset::construction::extract_sheet::construct_offset_sheet;
    s6_tag(source);
    construct_offset_sheet(k, source, d, &ConstructionOptions::default())
}

/// The area of `b` (each face once).
fn s6_area(k: &Kernel, b: &mut Brep) -> f64 {
    solidcore::mass::integrator::properties::brep_area(k, b, 1e-9).unwrap()
}

/// What every built row asserts: a valid body of `faces` faces and `edges` edges, a sheet (no
/// material region) unless `solid`, each face carrying exactly one source's tag with every
/// source face represented, and each plane face facing as its source does.
fn s6_check(
    k: &mut Kernel,
    source: &Brep,
    made: &mut Brep,
    faces: usize,
    edges: usize,
    solid: bool,
    what: &str,
) {
    use solidcore::query::api_queries::brep_material_census;
    use solidcore::surface::surface::SurfaceKind;
    use solidcore::topology::brep::p1 as bp1;
    assert_eq!(
        check_brep(k, made, CheckLevel::Level2)
            .unwrap()
            .failures()
            .count(),
        0,
        "{what}: valid"
    );
    assert_eq!(
        bp1::faces(made, None).unwrap().len(),
        faces,
        "{what}: faces"
    );
    assert_eq!(
        bp1::edges(made, None).unwrap().len(),
        edges,
        "{what}: edges"
    );
    let census = brep_material_census(made).unwrap();
    assert_eq!(census.0 > 0, solid, "{what}: material {census:?}");
    let sources = source.face_list().to_vec();
    let mut seen = std::collections::BTreeSet::new();
    for f in made.face_list().to_vec() {
        let tags = s6_tags(made, f);
        assert_eq!(tags.len(), 1, "{what}: face {f:?} tags {tags:?}");
        let src = sources[usize::try_from(tags[0]).unwrap()];
        seen.insert(src);
        let is_plane = |b: &Brep, f: FaceId| {
            matches!(
                b.face(f).unwrap().surface.as_ref().unwrap().kind(),
                SurfaceKind::Plane(_)
            )
        };
        if !solid && is_plane(made, f) && is_plane(source, src) {
            let (n, m) = (s6_plane_side(made, f), s6_plane_side(source, src));
            let dot = n[0] * m[0] + n[1] * m[1] + n[2] * m[2];
            assert!(
                dot > 1.0 - 1e-9,
                "{what}: face {f:?} faces {n:?}, its source {m:?}"
            );
        }
    }
    assert_eq!(seen.len(), sources.len(), "{what}: every source has a face");
}

/// Rows 1 to 3″, 14 and 15: the L at 90°, 45° and 135° offset by ±5 and ±2 joins at its
/// mitre: each leg grows by d cot(θ/2) where the offsets separate and shrinks by as much where
/// they cross, so the area is h (a + b + 2 d cot(θ/2)) (5600 / 4800 at 90° by ±5). Two faces,
/// one sheet, 7 edges. At 90° by +5 the mitre runs at x = y = -5, by -5 at x = y = 5. At 45°
/// by -20 leg a is 50 - 20 cot 22.5° = 1.7157 long (1337.2583); at 90° by +60 the legs grow by
/// 60 each (10000).
#[test]
fn s6_sheet_l_sheets_extend_or_trim_to_their_mitre() {
    let cot = |deg: f64| 1.0 / det::tan(deg.to_radians() / 2.0);
    let mut cases = Vec::new();
    for theta in [90.0, 45.0, 135.0] {
        for d in [5.0, -5.0, 2.0, -2.0] {
            cases.push((theta, d));
        }
    }
    cases.push((45.0, -20.0));
    cases.push((90.0, 60.0));
    for (theta, d) in cases {
        let what = format!("L {theta}° by {d}");
        let mut k = Kernel::default();
        let mut l = s6_l(&mut k, theta);
        let mut made = s6_offset(&mut k, &mut l, d).unwrap_or_else(|e| panic!("{what}: {e:?}"));
        s6_check(&mut k, &l, &mut made, 2, 7, false, &what);
        let want = 40.0 * (130.0 + 2.0 * d * cot(theta));
        let got = s6_area(&k, &mut made);
        assert!((got - want).abs() <= 1e-7 * want, "{what}: {got} vs {want}");
        if theta == 90.0 && d.abs() == 5.0 {
            let on_mitre = made.vertex_list().iter().any(|&v| {
                let p = made.vertex(v).unwrap().point;
                (p.x + d).abs() < 1e-9 && (p.y + d).abs() < 1e-9
            });
            assert!(on_mitre, "{what}: a vertex at x = y = {}", -d);
        }
    }
}

/// Rows 14′, 14″ and 15′: an inward offset that trims a face away is refused naming it past
/// the vanishing distance: the L at 45° by -21, the L at 90° by -60 (leg a, 50 long). At the
/// vanishing distance itself (45° by -20.7107, a tan 22.5°) leg a's mitre line collapses in S2,
/// so the faces are not joined, the collapse named (`SheetNotJoined`): the kernel's caller
/// moves them apart, saying so. The U channel (walls 40, bottom 6, 20 high) moved into the
/// channel by 2 keeps its bottom (20 (38 + 2 + 38) = 1560); by 4 the bottom (limit 3) vanishes.
#[test]
fn s6_sheet_a_face_trimmed_away_is_refused_naming_it() {
    let leg_a = |k: &Kernel, b: &Brep| {
        b.face_list()
            .iter()
            .copied()
            .find(|&f| {
                let m = s6_face_middle(k, b, f);
                m[1] > 1.0
            })
            .unwrap()
    };
    let limit = 50.0 * det::tan(22.5f64.to_radians());
    let mut k = Kernel::default();
    let mut l = s6_l(&mut k, 45.0);
    let e = s6_offset(&mut k, &mut l, -limit).unwrap_err();
    assert!(
        matches!(e.offset_failure(), Some(OffsetFailure::SheetNotJoined { defect, .. }) if defect.contains("collapsed")),
        "L 45° by {}: {e:?}",
        -limit
    );
    for (theta, d) in [(45.0, -21.0), (90.0, -60.0)] {
        let mut k = Kernel::default();
        let mut l = s6_l(&mut k, theta);
        let a = leg_a(&k, &l);
        let e = s6_offset(&mut k, &mut l, d).unwrap_err();
        assert!(
            matches!(
                e.offset_failure(),
                Some(OffsetFailure::SheetFaceVanishes { face, distance }) if *face == a && *distance == d
            ),
            "L {theta}° by {d}: {e:?}"
        );
    }

    let u = [(0.0, 40.0), (0.0, 0.0), (6.0, 0.0), (6.0, 40.0)];
    let mut k = Kernel::default();
    let mut channel = s6_polyline(&mut k, &u, 20.0);
    let mut made = s6_offset(&mut k, &mut channel, -2.0).unwrap();
    s6_check(&mut k, &channel, &mut made, 3, 10, false, "U by -2");
    let got = s6_area(&k, &mut made);
    assert!((got - 1560.0).abs() <= 1e-6, "U by -2: {got}");
    let mut k = Kernel::default();
    let mut channel = s6_polyline(&mut k, &u, 20.0);
    let bottom = channel
        .face_list()
        .iter()
        .copied()
        .find(|&f| s6_face_middle(&k, &channel, f)[1].abs() < 1e-9)
        .unwrap();
    let e = s6_offset(&mut k, &mut channel, -4.0).unwrap_err();
    assert!(
        matches!(e.offset_failure(), Some(OffsetFailure::SheetFaceVanishes { face, .. }) if *face == bottom),
        "U by -4: {e:?}"
    );
}

/// Row 14′ a hair past its limit: the L at 45° by -20.7107 (the limit 50 tan 22.5° rounded
/// out, 2.2e-5 past it) leaves leg a's moved free edges 5.3e-5 long, inside the step wall's
/// seam test. S2 stops on them as collapsed, as it stops on the mitre line at the limit
/// itself, so the faces are not joined and the collapse is named (not a closed rail beside an
/// open one); from 1e-4 past the limit the face is refused by name.
#[test]
fn s6_sheet_l_a_hair_past_its_limit_names_the_collapse() {
    use solidcore::offset::construction::mitres::edges::STEP_WALL_RAIL_COLLAPSED;
    let mut k = Kernel::default();
    let mut l = s6_l(&mut k, 45.0);
    let e = s6_offset(&mut k, &mut l, -20.7107).unwrap_err();
    assert!(
        matches!(
            e.offset_failure(),
            Some(OffsetFailure::SheetNotJoined { defect, .. }) if *defect == STEP_WALL_RAIL_COLLAPSED
        ),
        "{e:?}"
    );
    let mut k = Kernel::default();
    let mut l = s6_l(&mut k, 45.0);
    let e = s6_offset(&mut k, &mut l, -20.7108).unwrap_err();
    assert!(
        matches!(
            e.offset_failure(),
            Some(OffsetFailure::SheetFaceVanishes { .. })
        ),
        "{e:?}"
    );
}

/// Row 14‴: an edge turned over in faces that keep most of themselves. A hip roof, the wedge
/// 24 × 20 × 40 with its ridge from x 10 to 14 at z 20, its base taken away: the trapezoids
/// slope 45°, the end triangles 63.43° (rise 20 over 10). Moved in by d, each ridge end runs
/// along the ridge by d (√5 − √2) / 2 = 0.4112 d, so by -6 the ridge (4 long) has turned over
/// (by 0.93) while both trapezoids keep most of themselves and no face vanishes: not joined at
/// the ridge (`SheetNotJoined`, the edge turning over), naming a trapezoid and the ridge.
#[test]
fn s6_sheet_an_edge_turned_over_in_faces_that_stay_is_not_joined() {
    use solidcore::math::Point3;
    use solidcore::primitive::api_primitives::create_wedge;
    use solidcore::topology::brep::p5 as bp5;
    let mut k = Kernel::default();
    let mut roof = create_wedge(
        &mut k,
        Point3::new(0.0, 0.0, 0.0),
        [24.0, 20.0, 40.0],
        [10.0, 14.0],
        [20.0, 20.0],
    )
    .unwrap();
    roof.refresh_cached_topology();
    let base: Vec<FaceId> = roof
        .face_list()
        .iter()
        .copied()
        .filter(|&f| s6_face_middle(&k, &roof, f)[1].abs() < 1e-9)
        .collect();
    assert_eq!(base.len(), 1, "the roof's base");
    roof.set_editing_enabled(true);
    bp5::remove_faces(&mut k, &mut roof, true, &base).unwrap();
    roof.refresh_cached_topology();
    let trapezoids: Vec<FaceId> = roof
        .face_list()
        .iter()
        .copied()
        .filter(|&f| (s6_face_middle(&k, &roof, f)[2] - 20.0).abs() > 2.0)
        .collect();
    assert_eq!((roof.face_list().len(), trapezoids.len()), (4, 2));
    let e = s6_offset(&mut k, &mut roof, -6.0).unwrap_err();
    match e.offset_failure() {
        Some(OffsetFailure::SheetNotJoined {
            defect,
            stage,
            face: Some(face),
            edge: Some(edge),
            ..
        }) => {
            assert!(defect.contains("turns over"), "roof by -6: {e:?}");
            assert!(stage.contains("S2"), "roof by -6: {e:?}");
            assert!(trapezoids.contains(face), "roof by -6: {e:?}");
            let on = solidcore::topology::edge::faces(&roof, *edge, None).unwrap();
            assert!(
                trapezoids.iter().all(|t| on.contains(t)),
                "roof by -6, the ridge: {e:?}"
            );
        }
        _ => panic!("roof by -6: {e:?}"),
    }
}

/// Rows 4 to 4″: a block's top and one side as a sheet (the top z = 20 for x 0..100 and the
/// side x = 100 down to z = 0, 60 deep) meet at their mitre x = 105, z = 25 by +5:
/// (105 + 25) 60 = 7800; by -5 (95 + 15) 60 = 6600. Two faces of the cube 100: 21000 / 19000.
#[test]
fn s6_sheet_block_top_and_side_meet_at_their_mitre() {
    use solidcore::curve::curve::Curve;
    use solidcore::math::{Point3, Vec3};
    use solidcore::primitive::api_curves::create_line_segment;
    for (d, want) in [(5.0, 7800.0), (-5.0, 6600.0)] {
        let mut k = Kernel::default();
        let line = |p: Point3, q: Point3| Curve::from(create_line_segment(p, q).unwrap());
        let curves = [
            line(Point3::new(0.0, 0.0, 20.0), Point3::new(100.0, 0.0, 20.0)),
            line(Point3::new(100.0, 0.0, 20.0), Point3::new(100.0, 0.0, 0.0)),
        ];
        let mut sheet = s6_swept(&mut k, &curves, Vec3::new(0.0, 1.0, 0.0), 60.0);
        let mut made = s6_offset(&mut k, &mut sheet, d).unwrap();
        s6_check(
            &mut k,
            &sheet,
            &mut made,
            2,
            7,
            false,
            &format!("top and side by {d}"),
        );
        let got = s6_area(&k, &mut made);
        assert!(
            (got - want).abs() <= 1e-6,
            "top and side by {d}: {got} vs {want}"
        );
    }
    for (d, want) in [(5.0, 21000.0), (-5.0, 19000.0)] {
        let mut k = Kernel::default();
        let mut two = s6_block_faces(&mut k, [100.0; 3], |m| {
            (m[2] - 100.0).abs() < 1e-9 || (m[0] - 100.0).abs() < 1e-9
        });
        let mut made = s6_offset(&mut k, &mut two, d).unwrap();
        s6_check(
            &mut k,
            &two,
            &mut made,
            2,
            7,
            false,
            &format!("cube top and side by {d}"),
        );
        let got = s6_area(&k, &mut made);
        assert!(
            (got - want).abs() <= 1e-6,
            "cube top and side by {d}: {got} vs {want}"
        );
    }
}

/// Rows 5 to 5‴: all of a block's faces take the same route (the thicken of a closed set has
/// no walls; its d side is the offset shell, a solid): the cube 100 by +5 is [-5, 105]³
/// (72600, 1331000), by -5 [5, 95]³ (48600, 729000); the probe block 100 × 60 × 20 by +5
/// 26200 / 231000, by -5 11800 / 45000. By -10 and -30 a mitre line collapses in S2: not joined.
#[test]
fn s6_sheet_a_closed_set_offsets_to_its_offset_solid() {
    use solidcore::math::Point3;
    use solidcore::primitive::api_primitives::create_box;
    for (size, d, area, vol) in [
        ([100.0, 100.0, 100.0], 5.0, 72600.0, 1_331_000.0),
        ([100.0, 100.0, 100.0], -5.0, 48600.0, 729_000.0),
        ([100.0, 60.0, 20.0], 5.0, 26200.0, 231_000.0),
        ([100.0, 60.0, 20.0], -5.0, 11800.0, 45000.0),
    ] {
        let what = format!("block {size:?} by {d}");
        let mut k = Kernel::default();
        let mut b = create_box(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            size[0],
            size[1],
            size[2],
        )
        .unwrap();
        b.refresh_cached_topology();
        let mut made = s6_offset(&mut k, &mut b, d).unwrap_or_else(|e| panic!("{what}: {e:?}"));
        s6_check(&mut k, &b, &mut made, 6, 12, true, &what);
        assert!(brep_is_manifold_solid(&made).unwrap(), "{what}");
        let got = s6_area(&k, &mut made);
        assert!(
            (got - area).abs() <= 1e-6 * area,
            "{what}: area {got} vs {area}"
        );
        let got = volume(&k, &mut made).unwrap();
        assert!(
            (got - vol).abs() <= 1e-6 * vol,
            "{what}: volume {got} vs {vol}"
        );
    }
    // By -10 the block's 20 high sides close to nothing, and by -30 every face does: a mitre
    // line collapses in S2 either way, so the faces are not joined (`SheetNotJoined`, the
    // collapse named), which the kernel's caller moves apart, saying so. One rule for every
    // S2 defect: the caller gives 0.65.0's body, kept apart, with a note.
    for d in [-10.0, -30.0] {
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 100.0, 60.0, 20.0).unwrap();
        b.refresh_cached_topology();
        let e = s6_offset(&mut k, &mut b, d).unwrap_err();
        assert!(
            matches!(e.offset_failure(), Some(OffsetFailure::SheetNotJoined { defect, .. }) if defect.contains("collapsed")),
            "block by {d}: {e:?}"
        );
    }
}

/// Rows 6 to 6″ and 19: an open block (no top) offset out by 5 keeps one sheet of 5 faces and
/// 12 edges (8 mitres, 4 rim): bottom 110 × 70, walls 25 high, 16700; in by 5, 8700; the open
/// cube 100: 58300 / 42300. Three faces of the cube 10 at a corner: 3 · 12² = 432 / 3 · 8² = 192,
/// the three mitres meeting at one vertex ((8, 2, 8) by -2 at the corner (10, 0, 10)).
#[test]
fn s6_sheet_open_block_and_three_faces_at_a_corner() {
    for (size, d, want) in [
        ([100.0, 60.0, 20.0], 5.0, 16700.0),
        ([100.0, 60.0, 20.0], -5.0, 8700.0),
        ([100.0, 100.0, 100.0], 5.0, 58300.0),
        ([100.0, 100.0, 100.0], -5.0, 42300.0),
    ] {
        let what = format!("open block {size:?} by {d}");
        let mut k = Kernel::default();
        let top = size[2];
        let mut open = s6_block_faces(&mut k, size, |m| (m[2] - top).abs() > 1e-9);
        let mut made = s6_offset(&mut k, &mut open, d).unwrap_or_else(|e| panic!("{what}: {e:?}"));
        s6_check(&mut k, &open, &mut made, 5, 12, false, &what);
        let got = s6_area(&k, &mut made);
        assert!((got - want).abs() <= 1e-6 * want, "{what}: {got} vs {want}");
    }
    for (d, want) in [(2.0, 432.0), (-2.0, 192.0)] {
        let what = format!("cube corner by {d}");
        let mut k = Kernel::default();
        let mut three = s6_block_faces(&mut k, [10.0; 3], |m| {
            (m[2] - 10.0).abs() < 1e-9 || m[1].abs() < 1e-9 || (m[0] - 10.0).abs() < 1e-9
        });
        let mut made = s6_offset(&mut k, &mut three, d).unwrap_or_else(|e| panic!("{what}: {e:?}"));
        s6_check(&mut k, &three, &mut made, 3, 9, false, &what);
        let got = s6_area(&k, &mut made);
        assert!((got - want).abs() <= 1e-7 * want, "{what}: {got} vs {want}");
        if d < 0.0 {
            let corner = made.vertex_list().iter().any(|&v| {
                let p = made.vertex(v).unwrap().point;
                (p.x - 8.0).abs() < 1e-9 && (p.y - 2.0).abs() < 1e-9 && (p.z - 8.0).abs() < 1e-9
            });
            assert!(corner, "{what}: the three mitres meet at (8, 2, 8)");
        }
    }
}

/// Row 11: a cylinder r10 h20's side and top cap, its bottom edge free: by +2 the side
/// (r 12, 22 high) and the cap (r 12) meet on the circle r 12 at z = 22: 672π; by -2 352π.
#[test]
fn s6_sheet_cylinder_side_and_cap_meet_on_a_circle() {
    use solidcore::math::Point3;
    use solidcore::primitive::api_primitives::create_cylinder;
    use solidcore::topology::brep::p5 as bp5;
    use std::f64::consts::PI;
    for (d, want) in [(2.0, 672.0 * PI), (-2.0, 352.0 * PI)] {
        let what = format!("cylinder side and cap by {d}");
        let mut k = Kernel::default();
        let mut c = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 20.0).unwrap();
        c.refresh_cached_topology();
        let bottom = offset_fixture::planar_faces_at(&k, &c, 2, 0.0);
        c.set_editing_enabled(true);
        bp5::remove_faces(&mut k, &mut c, true, &bottom).unwrap();
        c.refresh_cached_topology();
        let mut made = s6_offset(&mut k, &mut c, d).unwrap_or_else(|e| panic!("{what}: {e:?}"));
        let edges = c.edge_list().len();
        s6_check(&mut k, &c, &mut made, 2, edges, false, &what);
        let got = s6_area(&k, &mut made);
        assert!((got - want).abs() <= 1e-6 * want, "{what}: {got} vs {want}");
    }
}

/// A face moved past its centre of curvature is turned inside out, never built: the cylinder
/// (r 10) and its cap moved in by 12 refuse naming the side (S1's fold, or the extraction's
/// check that no kept piece comes from a sheet S1 turned inside out), and the cap's offset is
/// not built without it. A distance the model cannot tell from zero is refused before S1.
#[test]
fn s6_sheet_a_face_moved_past_its_centre_is_refused_naming_it() {
    use solidcore::math::Point3;
    use solidcore::primitive::api_primitives::create_cylinder;
    use solidcore::topology::brep::p5 as bp5;
    let mut k = Kernel::default();
    let mut c = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 20.0).unwrap();
    c.refresh_cached_topology();
    let bottom = offset_fixture::planar_faces_at(&k, &c, 2, 0.0);
    c.set_editing_enabled(true);
    bp5::remove_faces(&mut k, &mut c, true, &bottom).unwrap();
    c.refresh_cached_topology();
    let top = offset_fixture::planar_faces_at(&k, &c, 2, 20.0);
    let side = c
        .face_list()
        .iter()
        .copied()
        .find(|f| !top.contains(f))
        .unwrap();
    let e = s6_offset(&mut k, &mut c, -12.0).unwrap_err();
    assert!(
        matches!(
            e.offset_failure(),
            Some(
                OffsetFailure::SheetFaceVanishes { face, .. }
                    | OffsetFailure::Folds { face, .. }
                    | OffsetFailure::Collapses { face, .. }
            ) if *face == side
        ),
        "{e:?}"
    );
    for d in [0.0, f64::NAN, 1e-12] {
        let e = s6_offset(&mut k, &mut c, d).unwrap_err();
        assert!(
            matches!(
                e.offset_failure(),
                Some(OffsetFailure::DistanceUnresolved { .. })
            ),
            "{d}: {e:?}"
        );
    }
}

/// A closed set with a seam (a cylinder r 10, 20 high, its wall and both caps): the seam has
/// the wall on both sides and is no free edge, so the set takes the closed route and its
/// offset is the offset solid, r 12 by 24 (3456π) moved out 2 and r 8 by 16 (1024π) moved in 2.
#[test]
fn s6_sheet_a_closed_cylinder_with_its_seam_offsets_to_its_offset_solid() {
    use solidcore::math::Point3;
    use solidcore::primitive::api_primitives::create_cylinder;
    use std::f64::consts::PI;
    for (d, want) in [(2.0, 3456.0 * PI), (-2.0, 1024.0 * PI)] {
        let mut k = Kernel::default();
        let mut c = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 20.0).unwrap();
        c.refresh_cached_topology();
        let mut made = s6_offset(&mut k, &mut c, d).unwrap_or_else(|e| panic!("by {d}: {e:?}"));
        assert!(brep_is_manifold_solid(&made).unwrap(), "by {d}: a solid");
        let got = volume(&k, &mut made).unwrap();
        assert!((got - want).abs() <= 1e-6 * want, "by {d}: {got} vs {want}");
    }
}

/// A closed block beside an open one (the second's top taken away) in one body: one
/// extraction cannot make the block's offset bound material and the open box's bound none, so
/// it is refused naming a face of the closed block.
#[test]
fn s6_sheet_a_closed_set_beside_an_open_sheet_is_refused_naming_it() {
    use solidcore::boolean::api_brep::boolean_union;
    use solidcore::math::Point3;
    use solidcore::primitive::api_primitives::create_box;
    use solidcore::topology::brep::p5 as bp5;
    let mut k = Kernel::default();
    let closed = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
    let open = create_box(&mut k, Point3::new(100.0, 0.0, 0.0), 10.0, 10.0, 20.0).unwrap();
    let mut b = boolean_union(&mut k, closed, open).unwrap();
    b.refresh_cached_topology();
    let top = offset_fixture::planar_faces_at(&k, &b, 2, 20.0);
    assert_eq!(top.len(), 1, "the open box's top");
    b.set_editing_enabled(true);
    bp5::remove_faces(&mut k, &mut b, true, &top).unwrap();
    b.refresh_cached_topology();
    let e = s6_offset(&mut k, &mut b, 1.0).unwrap_err();
    let Some(OffsetFailure::SheetClosedBesideOpen { face }) = e.offset_failure() else {
        panic!("{e:?}");
    };
    assert!(
        s6_face_middle(&k, &b, *face)[0] < 50.0,
        "a face of the closed block"
    );
}

/// Row 23: a Y of three walls meeting along one edge has no one way its offsets meet there:
/// refused naming that edge, the edge the three faces share.
#[test]
fn s6_sheet_three_faces_on_one_edge_are_refused_naming_it() {
    use solidcore::curve::curve::Curve;
    use solidcore::curve::line::Line;
    use solidcore::math::{Point3, Vec3};
    let mut k = Kernel::default();
    let arms: Vec<Curve> = [(10.0, 0.0), (-5.0, 8.0), (-5.0, -8.0)]
        .iter()
        .map(|&(x, y)| {
            Curve::from(
                Line::create_line_segment(
                    3,
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(x, y, 0.0),
                    None,
                )
                .unwrap(),
            )
        })
        .collect();
    // the sweep keeps each arm's strip apart: stitching (spine edges allowed) joins the three
    // along the edge at the origin
    let mut y = s6_swept(&mut k, &arms, Vec3::new(0.0, 0.0, 1.0), 10.0);
    y.set_editing_enabled(true);
    solidcore::topology::brep::p4::stitch_faces(&mut k, &mut y, 1e-6, None, true).unwrap();
    y.refresh_cached_topology();
    let spine = y
        .edge_list()
        .iter()
        .copied()
        .find(|&e| solidcore::topology::edge::faces(&y, e, None).unwrap().len() == 3)
        .expect("the Y's spine");
    let e = s6_offset(&mut k, &mut y, 1.0).unwrap_err();
    assert!(
        matches!(e.offset_failure(), Some(OffsetFailure::SheetNonManifold { edge }) if *edge == spine),
        "{e:?}"
    );
}

/// Row 9: a hole r10 through leg b of the L at 90°. Centred (12, 0, 20) by +5 it stays inside
/// (5600 - 100π); by -5 the mitre x = 5 cuts it, leaving a notch: 4800 - (100π - cap), cap
/// = 100 acos(0.7) - 7√51. Centred (40, 0, 20): 5600 - 100π / 4800 - 100π.
#[test]
fn s6_sheet_a_hole_beside_the_sharp_edge() {
    use solidcore::boolean::api_brep::boolean_difference;
    use solidcore::geom::axis2_placement::Axis2Placement;
    use solidcore::math::{Point3, Vec3};
    use solidcore::primitive::api_primitives::create_cylinder_on;
    use std::f64::consts::PI;
    let cap = 100.0 * det::acos(0.7) - 7.0 * 51f64.sqrt();
    let hole = 100.0 * PI;
    for (x, d, want) in [
        (12.0, 5.0, 5600.0 - hole),
        (12.0, -5.0, 4800.0 - (hole - cap)),
        (40.0, 5.0, 5600.0 - hole),
        (40.0, -5.0, 4800.0 - hole),
    ] {
        let what = format!("hole at x = {x} by {d}");
        let mut k = Kernel::default();
        let l = s6_l(&mut k, 90.0);
        let frame = Axis2Placement::new(
            Point3::new(x, -50.0, 20.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(1.0, 0.0, 0.0),
        );
        let cutter = create_cylinder_on(&mut k, &frame, 10.0, 100.0).unwrap();
        let mut holed = boolean_difference(&mut k, l, cutter).unwrap();
        holed.refresh_cached_topology();
        let mut made = s6_offset(&mut k, &mut holed, d).unwrap_or_else(|e| panic!("{what}: {e:?}"));
        let got = s6_area(&k, &mut made);
        assert!((got - want).abs() <= 1e-6 * want, "{what}: {got} vs {want}");
        assert_eq!(
            solidcore::topology::brep::p1::faces(&made, None)
                .unwrap()
                .len(),
            2,
            "{what}"
        );
    }
}

/// A sheet of the quadratic Bezier arches `arches` (each (-10, 0), (0, 10), (10, 0) shifted
/// along x by its value) followed by the line to `(line_to, 0)` where given, extruded 20.
fn s6_arches(k: &mut Kernel, arches: &[f64], line_to: Option<f64>) -> Brep {
    use solidcore::curve::curve::Curve;
    use solidcore::math::{Point3, Vec3};
    use solidcore::nurbs::b_spline_curve::p1::BSplineCurve;
    use solidcore::primitive::api_curves::create_line_segment;
    let mut curves: Vec<Curve> = arches
        .iter()
        .map(|&s| {
            let pw = [
                CPoint::new(s - 10.0, 0.0, 0.0, 1.0),
                CPoint::new(s, 10.0, 0.0, 1.0),
                CPoint::new(s + 10.0, 0.0, 0.0, 1.0),
            ];
            Curve::from(
                BSplineCurve::from_data(3, 2, 5, 2, &pw, &[0., 0., 0., 1., 1., 1.]).unwrap(),
            )
        })
        .collect();
    if let (Some(to), Some(&last)) = (line_to, arches.last()) {
        curves.push(Curve::from(
            create_line_segment(
                Point3::new(last + 10.0, 0.0, 0.0),
                Point3::new(to, 0.0, 0.0),
            )
            .unwrap(),
        ));
    }
    s6_swept(k, &curves, Vec3::new(0.0, 0.0, 1.0), 20.0)
}

/// Rows 12 and 13: B-spline faces across a sharp joint, certified. The arch and the line on
/// (turn 45°): by +2 (the arch's concave side; the joint separates) 20 (L - π + 20 + 4 tan
/// 22.5°) = 829.4227; by -2 (the joint crosses) 888.9091; by +11 the arch folds (its apex's
/// radius is 10). Two arches (turn 90°): by +2 872.5712, by -2 966.4677. Each within the
/// certified bound (boundary length times the face and edge tolerances, far under 1e-3 here).
#[test]
fn s6_sheet_bspline_joints_meet_on_their_certified_mitre() {
    for (arches, line_to, d, want) in [
        (vec![0.0], Some(30.0), 2.0, 829.4227),
        (vec![0.0], Some(30.0), -2.0, 888.9091),
        (vec![0.0, 20.0], None, 2.0, 872.5712),
        (vec![0.0, 20.0], None, -2.0, 966.4677),
    ] {
        let what = format!("arches {arches:?} by {d}");
        let mut k = Kernel::default();
        let mut sheet = s6_arches(&mut k, &arches, line_to);
        let mut made = s6_offset(&mut k, &mut sheet, d).unwrap_or_else(|e| panic!("{what}: {e:?}"));
        s6_check(&mut k, &sheet, &mut made, 2, 7, false, &what);
        let got = s6_area(&k, &mut made);
        assert!((got - want).abs() <= 1e-3, "{what}: {got} vs {want}");
    }
    let mut k = Kernel::default();
    let mut sheet = s6_arches(&mut k, &[0.0], Some(30.0));
    let e = s6_offset(&mut k, &mut sheet, 11.0).unwrap_err();
    assert!(
        matches!(
            e.failure().map(|f| &f.reason),
            Some(Reason::Offset(OffsetFailure::Folds { largest, .. })) if (*largest - 10.0).abs() <= 1e-2
        ),
        "arch by 11: {e:?}"
    );
}

/// Row 18's sheet (PR 1a's slanted L): the joined offset by ±2 is 2939 (leg b 2419, leg a 520)
/// / 2859 (2379 + 480), one sheet whose faces share the mitre where both reach it, the face
/// reaching further keeping its free segment (8 edges); the S4 thicken between 0 and d is
/// 5839.3333 / 5759.3333.
#[test]
fn s6_sheet_slanted_lamina_corner_keeps_the_free_segment() {
    use solidcore::offset::construction::extract::{construct_offset_solid, ConstructionOptions};
    use solidcore::offset::construction::mitres::OffsetSpec;
    for (d, area, vol) in [(2.0, 2939.0, 17518.0 / 3.0), (-2.0, 2859.0, 17278.0 / 3.0)] {
        let what = format!("slanted L by {d}");
        let mut k = Kernel::default();
        let mut l = slanted_l_sheet(&mut k, true);
        let mut made = s6_offset(&mut k, &mut l, d).unwrap_or_else(|e| panic!("{what}: {e:?}"));
        s6_check(&mut k, &l, &mut made, 2, 8, false, &what);
        let got = s6_area(&k, &mut made);
        assert!((got - area).abs() <= 1e-6 * area, "{what}: {got} vs {area}");

        let mut k = Kernel::default();
        let mut l = slanted_l_sheet(&mut k, true);
        let spec = OffsetSpec::Thicken { d1: 0.0, d2: d };
        let mut solid =
            construct_offset_solid(&mut k, &mut l, &spec, &ConstructionOptions::default())
                .unwrap_or_else(|e| panic!("{what} thicken: {e:?}"));
        let got = volume(&k, &mut solid).unwrap();
        assert!(
            (got - vol).abs() <= 1e-6 * vol,
            "{what} thicken: {got} vs {vol}"
        );
    }
}

/// The joined offset resolves a distance as long as the sheet's tolerance, as the offset
/// executive does and as ops' remedy (at least the tolerance) says: the L at 90° by its
/// tolerance and just past it is not refused (it builds, or where the construction cannot
/// part sheets that close it is not joined, which its caller moves apart); just short of it,
/// it is refused as unresolved.
#[test]
fn s6_sheet_a_distance_as_long_as_the_tolerance_is_resolved() {
    let unresolved = |r: &solidcore::Result<Brep>| {
        matches!(
            r.as_ref().err().and_then(|e| e.offset_failure()),
            Some(OffsetFailure::DistanceUnresolved { .. })
        )
    };
    let built_or_not_joined = |r: &solidcore::Result<Brep>| match r {
        Ok(_) => true,
        Err(e) => matches!(
            e.offset_failure(),
            Some(OffsetFailure::SheetNotJoined { .. })
        ),
    };
    let mut k = Kernel::default();
    let tol = s6_l(&mut k, 90.0).tolerance();
    assert!(tol > 0.0);
    let past = f64::from_bits(tol.to_bits() + 1);
    let short = f64::from_bits(tol.to_bits() - 1);
    for d in [tol, -tol, past, -past] {
        let mut k = Kernel::default();
        let mut l = s6_l(&mut k, 90.0);
        let r = s6_offset(&mut k, &mut l, d);
        assert!(built_or_not_joined(&r), "L by {d:e}: {r:?}");
    }
    for d in [short, -short, 0.0] {
        let mut k = Kernel::default();
        let mut l = s6_l(&mut k, 90.0);
        let r = s6_offset(&mut k, &mut l, d);
        assert!(unresolved(&r), "L by {d:e}: {r:?}");
    }
}

/// A step of the joined construction that fails as the kernel's fault is not joined with that
/// failure kept as its cause, whose class it takes: the block 100 × 60 × 20 moved in by 10,
/// where a mitre line collapses in S2 (a defect).
#[test]
fn s6_sheet_not_joined_keeps_the_failed_steps_error_as_its_cause() {
    use solidcore::math::Point3;
    use solidcore::primitive::api_primitives::create_box;
    let mut k = Kernel::default();
    let mut b = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 100.0, 60.0, 20.0).unwrap();
    b.refresh_cached_topology();
    let e = s6_offset(&mut k, &mut b, -10.0).unwrap_err();
    let Some(OffsetFailure::SheetNotJoined {
        cause: Some(kind), ..
    }) = e.offset_failure()
    else {
        panic!("block by -10: {e:?}");
    };
    let inner = e
        .cause()
        .unwrap_or_else(|| panic!("block by -10, a cause: {e:?}"));
    assert!(
        matches!(inner.offset_failure(), Some(OffsetFailure::Defect { .. })),
        "{e:?}"
    );
    assert_eq!(*kind, inner.kind(), "{e:?}");
    assert!(e.is_defect(), "{e:?}");
}

/// A face whose neighbours' mitres meet past every edge of it is trimmed away whole, though
/// its loop through its vertices' images, reflected through its middle, encloses its area the
/// same way round: the cube 10 moved in by 6 (each face's square, 10 wide, comes back 2 wide
/// and turned half a turn) is refused naming a face, not an edge turned over.
#[test]
fn s6_sheet_a_face_whose_loop_is_reflected_through_its_middle_vanishes() {
    use solidcore::math::Point3;
    use solidcore::primitive::api_primitives::create_box;
    let mut k = Kernel::default();
    let mut cube = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
    cube.refresh_cached_topology();
    let faces = cube.face_list().to_vec();
    let e = s6_offset(&mut k, &mut cube, -6.0).unwrap_err();
    assert!(
        matches!(
            e.offset_failure(),
            Some(OffsetFailure::SheetFaceVanishes { face, distance })
                if faces.contains(face) && *distance == -6.0
        ),
        "cube 10 by -6: {e:?}"
    );
}

/// The ruled B-spline sheet from the parabola y = 5 - x²/20 (x from -10 to 10) at z = 0 to
/// the same parabola scaled by 1/2 about the z axis at z = 10, offset by `d0` towards the
/// parabolas' centres of curvature (certified, keeping its offset definition), as a sheet of
/// one face, with the face's `d0` (on its surface's normal) and the side it faces (1 along
/// its surface's normal, else -1). Its apex radius is 10 at z = 0 and 5 at z = 10, and goes on
/// shrinking past z = 10, where a ruled extension continues the rulings.
fn s6_tapered_offset_sheet(k: &mut Kernel, d0: f64) -> (Brep, f64, f64) {
    use solidcore::nurbs::b_spline_surface_n_lib::p2::OrientType;
    use solidcore::nurbs::knots::Side;
    use solidcore::offset::offset_executive::p1::certified_offset_surface;
    use solidcore::surface::offset_surface::{OffsetSurface, SS_UNKNOWN};
    use solidcore::topology::face;
    let pw: Vec<Vec<CPoint>> = [(-10.0, 0.0), (0.0, 10.0), (10.0, 0.0)]
        .iter()
        .map(|&(x, y)| {
            vec![
                CPoint::new(x, y, 0.0, 1.0),
                CPoint::new(x / 2.0, y / 2.0, 10.0, 1.0),
            ]
        })
        .collect();
    let uk = [0., 0., 0., 1., 1., 1.];
    let base = Surface::from(
        BSplineSurface::from_data(2, 1, 2, 1, uk.len() - 1, 3, &pw, &uk, &[0., 0., 1., 1.])
            .unwrap(),
    );
    let dom = base.natural_uv_domain_with_nurb(k).unwrap();
    let n = base
        .evaluate_normal(k, dom.evaluate(0.5, 0.5), Side::Right, Side::Right)
        .unwrap();
    // the centres of curvature lie on the parabolas' -y side
    let d0 = if n.y < 0.0 { d0 } else { -d0 };
    let mut b = new_brep(k, USE_DEFAULT, USE_DEFAULT).unwrap();
    let off = OffsetSurface::new(k, d0, base, true, SS_UNKNOWN).unwrap();
    let (surface, _) = certified_offset_surface(k, &off, b.tolerance()).unwrap();
    assert!(surface.offset_definition().is_some());
    let dom = surface.natural_uv_domain_with_nurb(k).unwrap();
    {
        let this_face = |f: FaceId| -> ObjectRef { notify_ref(EntityRef::Face(f)) };
        let mut state = ArenaNotifyState::new(&b);
        let mut env = state.env(None);
        let mut marks = Marks::default();
        let mut fenv = FaceBuildEnv {
            env: &mut env,
            marks: &mut marks,
            this_face: &this_face,
        };
        create_face_from_surface(k, &mut b, Some(surface), &dom, &mut fenv).unwrap();
    }
    b.refresh_cached_topology();
    let f = b.face_list()[0];
    let fu = face::p2::outer_faceuse(&b, f)
        .unwrap()
        .or_else(|| b.face(f).unwrap().faceuse)
        .unwrap();
    let facing = if b.faceuse(fu).unwrap().orientation == OrientType::Opposite {
        -1.0
    } else {
        1.0
    };
    (b, d0, facing)
}

/// A thicken's unmoved copy of a face whose extension's offset cannot be certified keeps its
/// face's own domain, as one whose extension fails does, and the build goes on: the tapered
/// sheet ([`s6_tapered_offset_sheet`], offset 4 towards its centres, its least radius 5)
/// thickened by 3.5 back towards the parabolas. The unmoved copy is the sheet at 4, extended
/// by 3.5 past z = 10, where the apex radius falls below 4, so its extension folds; the moved
/// one at 0.5 certifies. The fold is kept for the closedness check to name.
#[test]
fn s6_sheet_an_unmoved_copy_whose_extension_is_not_certified_keeps_its_face() {
    use solidcore::offset::construction::mitres::sheets::build_offset_sheets;
    use solidcore::offset::construction::mitres::{MitreOptions, OffsetSpec, SheetSide};
    let mut k = Kernel::default();
    let (mut sheet, d0, facing) = s6_tapered_offset_sheet(&mut k, 4.0);
    let d = -d0.signum() * facing * 3.5;
    let plan = build_offset_sheets(
        &k,
        &mut sheet,
        &OffsetSpec::Thicken { d1: 0.0, d2: d },
        &MitreOptions::default(),
    )
    .unwrap_or_else(|e| panic!("tapered sheet by {d}: {e:?}"));
    let face = sheet.face_list()[0];
    let unmoved = if d > 0.0 {
        SheetSide::Reversed
    } else {
        SheetSide::Forward
    };
    let (kind, operation) = plan
        .unextended
        .get(&(face, unmoved))
        .copied()
        .unwrap_or_else(|| panic!("tapered sheet by {d}: unextended {:?}", plan.unextended));
    assert_eq!(kind, ErrorKind::OffsetFolds, "{operation}");
    assert_eq!(plan.sheets.len(), 2);
}

#[test]
fn s5_ring_torus_outward_offset_refuses_fold_past_major_radius() {
    use solidcore::curve::curve::Curve;
    use solidcore::curve::ellipse::{Ellipse, EllipseOptions};
    use solidcore::error::{ErrorKind, Reason};
    use solidcore::geom::extent1d::Extent1d;
    use solidcore::math::{Point3, Vec3};
    use solidcore::offset::construction::mitres::sheets::build_offset_sheets;
    use solidcore::offset::construction::mitres::{MitreOptions, OffsetSpec};
    use solidcore::offset::construction::sheets::SheetClass;
    use solidcore::primitive::api_primitives::create_torus;
    use solidcore::surface::surf_of_revolution::SurfOfRevolution;
    use solidcore::surface::surface::SurfaceKind;
    use solidcore::topology::brep::p1 as bp1;

    let check_body = |k: &mut Kernel, body: &mut Brep| {
        let faces = bp1::faces(body, None).unwrap();
        assert_eq!(faces.len(), 1);
        let torus_face = faces[0];

        // Outward offset within r_major - r_minor = 20 - 5 = 15 builds a Regular exact torus.
        let plan = build_offset_sheets(
            k,
            body,
            &OffsetSpec::SolidOffset { distance: 14.0 },
            &MitreOptions::default(),
        )
        .unwrap();
        assert_eq!(plan.sheets.len(), 1);
        assert_eq!(plan.sheets[0].class, SheetClass::Regular);
        assert_eq!(plan.sheets[0].tolerance, 0.0);
        match plan.sheets[0].base_surface.kind() {
            SurfaceKind::Torus(tor) => {
                assert!(
                    (tor.major_radius() - 20.0).abs() <= 1e-9
                        && (tor.minor_radius() - 19.0).abs() <= 1e-9,
                    "unexpected torus radii: R={}, r={}",
                    tor.major_radius(),
                    tor.minor_radius()
                );
            }
            other => panic!("expected exact Torus offset sheet, got {other:?}"),
        }

        // At and past d = r_major - r_minor = 15, outward offset is refused naming 15.
        for bad_d in [15.0_f64, 16.0_f64] {
            let err = build_offset_sheets(
                k,
                body,
                &OffsetSpec::SolidOffset { distance: bad_d },
                &MitreOptions::default(),
            )
            .unwrap_err();
            assert_eq!(err.kind(), ErrorKind::OffsetFolds, "d={bad_d}: {err:?}");
            assert!(
                matches!(
                    err.failure().map(|f| &f.reason),
                    Some(Reason::Offset(OffsetFailure::Folds {
                        face,
                        distance,
                        largest,
                        ..
                    })) if *face == torus_face
                        && (*distance - bad_d).abs() <= 1e-9
                        && (*largest - 15.0).abs() <= 1e-9
                ),
                "d={bad_d}: expected Folds naming face {torus_face:?} and largest 15, got {err:?}"
            );
        }
    };

    // 1. Canonical ring torus (R = 20, r = 5).
    {
        let mut k = Kernel::default();
        let mut tor = create_torus(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 5.0).unwrap();
        tor.refresh_cached_topology();
        check_body(&mut k, &mut tor);
    }

    // 2. SurfOfRevolution with a circular generator (R = 20, r = 5).
    {
        let mut k = Kernel::default();
        let gen = Ellipse::new_circle(
            &k,
            Point3::new(20.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Extent1d::from_min_max(0.0, 180.0),
            5.0,
            &EllipseOptions::default(),
        )
        .unwrap();
        let rev = SurfOfRevolution::create_canonical(
            &k,
            Curve::from(gen),
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            false,
        )
        .unwrap();
        let surf = Surface::from(rev);
        let dom = surf.natural_uv_domain_with_nurb(&k).unwrap();
        let mut rev_brep = new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).unwrap();
        {
            let this_face = |f: FaceId| -> ObjectRef { notify_ref(EntityRef::Face(f)) };
            let mut state = ArenaNotifyState::new(&rev_brep);
            let mut env = state.env(None);
            let mut marks = Marks::default();
            let mut fenv = FaceBuildEnv {
                env: &mut env,
                marks: &mut marks,
                this_face: &this_face,
            };
            create_face_from_surface(&mut k, &mut rev_brep, Some(surf), &dom, &mut fenv).unwrap();
        }
        rev_brep.refresh_cached_topology();
        check_body(&mut k, &mut rev_brep);
    }
}

/// What two arrangements must share to be the same complex, the second's pieces moved back by
/// `-t`: the cell count, each cell's winding pair, each piece's multiplicities and its face's
/// box, and the labelled components.
type ArrangementSummary = (
    usize,
    Vec<(i32, i32)>,
    Vec<(i32, i32, [f64; 6])>,
    (usize, usize, usize),
);

fn arrangement_summary(
    k: &Kernel,
    arr: &solidcore::offset::construction::arrangement::Arrangement,
    raw: &solidcore::offset::construction::mitres::RawOffsetSurface,
    spec: &solidcore::offset::construction::mitres::OffsetSpec,
    t: solidcore::math::Vec3,
) -> ArrangementSummary {
    use solidcore::offset::construction::labels::label_arrangement;
    use solidcore::query::api_queries::face_bounding_box;
    let mut winding = arr.verify_winding_consistency().unwrap();
    winding.sort_unstable();
    let mut pieces: Vec<(i32, i32, [f64; 6])> = arr
        .pieces
        .iter()
        .map(|p| {
            let b = face_bounding_box(k, &arr.complex, p.face, true).unwrap();
            let lo = |i: usize| b.min_at(i) - [t.x, t.y, t.z][i];
            let hi = |i: usize| b.max_at(i) - [t.x, t.y, t.z][i];
            (
                p.mult_b,
                p.mult_sigma,
                [lo(0), lo(1), lo(2), hi(0), hi(1), hi(2)],
            )
        })
        .collect();
    // (sorted on a 1e-4 grid, so that two pieces whose boxes differ only in the last bits
    // sort alike in both)
    let key = |p: &(i32, i32, [f64; 6])| {
        let mut g = [0i64; 6];
        for (gi, v) in g.iter_mut().zip(p.2) {
            *gi = (v * 1.0e4).round() as i64;
        }
        (p.0, p.1, g)
    };
    pieces.sort_by_key(key);
    let lbl = label_arrangement(k, arr, Some(raw), spec).unwrap();
    (
        arr.cells.len(),
        winding,
        pieces,
        (
            lbl.material_components.len(),
            lbl.cavity_components.len(),
            lbl.boundary_shells.len(),
        ),
    )
}

fn assert_same_arrangement(near: &ArrangementSummary, far: &ArrangementSummary, what: &str) {
    assert_eq!(near.0, far.0, "{what}: cells");
    assert_eq!(near.1, far.1, "{what}: winding pairs");
    assert_eq!(near.3, far.3, "{what}: labelled components");
    assert_eq!(near.2.len(), far.2.len(), "{what}: pieces");
    for (a, b) in near.2.iter().zip(&far.2) {
        assert_eq!((a.0, a.1), (b.0, b.1), "{what}: piece multiplicities");
        for (x, y) in a.2.iter().zip(&b.2) {
            // (the far complex's coordinates are near 6000, where a double's step is
            // 9.1e-13; the tight boxes are computed to far below 1e-6)
            assert!(
                (x - y).abs() <= 1e-6,
                "{what}: piece box {:?} vs {:?}",
                a.2,
                b.2
            );
        }
    }
}

/// #33598: S3 merges a far complex in one frame, moved once there and once back, instead of
/// moving the whole accumulated complex to the origin and back in every merge. The frame is the
/// boolean's own rule: a box whose center is more than 1000 from the origin moves its center
/// there. A 40 x 30 x 20 box shelled -2 (closed) at the origin and the same box moved by
/// t = (5000, -3000, 2000) give the same arrangement (cells, winding pairs, piece
/// multiplicities and boxes moved by t, labelled components) and the same solid:
/// V = 24000 - 36*26*16 = 9024, as at the origin
/// (`s5_shell_box_closed_open_top_outward_and_solid_offset`), with 12 faces. A parabolic sheet
/// thickened (-1, 1) at the origin and moved by t gives the same arrangement too (no source
/// body: the frame is Σ's box alone).
#[test]
fn s3_arrangement_far_from_the_origin_is_the_one_at_the_origin_moved() {
    use solidcore::math::{Point3, Vec3};
    use solidcore::offset::construction::arrangement::{
        arrangement_frame, build_arrangement, raw_offset_surface_to_brep, ArrangementOptions,
    };
    use solidcore::offset::construction::extract::{construct_offset_solid, ConstructionOptions};
    use solidcore::offset::construction::mitres::{
        build_raw_offset_surface, MitreOptions, OffsetSpec,
    };
    use solidcore::primitive::api_primitives::create_box;
    use solidcore::topology::brep::p1 as bp1;
    use std::collections::BTreeSet;

    let mut k = Kernel::default();
    let t = Vec3::new(5000.0, -3000.0, 2000.0);
    let spec = OffsetSpec::Shell {
        thickness: -2.0,
        open_faces: BTreeSet::new(),
    };

    let mut summaries = Vec::new();
    for at in [Vec3::ZERO, t] {
        let mut b = create_box(&mut k, Point3::new(at.x, at.y, at.z), 40.0, 30.0, 20.0).unwrap();
        b.refresh_cached_topology();
        let raw = build_raw_offset_surface(&k, &mut b, &spec, &MitreOptions::default()).unwrap();
        // the frame: none at the origin; at t the box's center (t + (20, 15, 10)) moves to
        // the origin (Σ lies inside the box, so the union box is the box's)
        let (sigma, _) = raw_offset_surface_to_brep(&mut k, &raw).unwrap();
        let frame = arrangement_frame(&k, Some(&b), [&sigma]).unwrap();
        if at == Vec3::ZERO {
            assert_eq!(frame, None);
        } else {
            let want = -(t + Vec3::new(20.0, 15.0, 10.0));
            let got = frame.expect("a frame far from the origin");
            assert!(got.distance(want) <= 1e-6, "{got:?} vs {want:?}");
        }
        let arr =
            build_arrangement(&mut k, Some(&b), &raw, &ArrangementOptions::default()).unwrap();
        summaries.push(arrangement_summary(&k, &arr, &raw, &spec, at));

        let mut out =
            construct_offset_solid(&mut k, &mut b, &spec, &ConstructionOptions::default()).unwrap();
        assert!(brep_is_manifold_solid(&out).unwrap());
        assert_eq!(bp1::faces(&out, None).unwrap().len(), 12, "at {at:?}");
        let v = volume(&k, &mut out).unwrap();
        // (1e-6 at the origin, as in the s5 test. At t the divergence sums carry terms up to
        // |x| * area = 6177 * 5200 = 3.2e7 for the outer faces, each rounded at 2.2e-16
        // relative over a few hundred operations: 1e-5 bounds that with room)
        let bound = if at == Vec3::ZERO { 1e-6 } else { 1e-5 };
        assert!((v - 9024.0).abs() <= bound, "at {at:?}: volume {v} vs 9024");
    }
    assert_same_arrangement(&summaries[0], &summaries[1], "shell box");

    let spec = OffsetSpec::Thicken { d1: -1.0, d2: 1.0 };
    let mut summaries = Vec::new();
    for at in [Vec3::ZERO, t] {
        let mut sheet = parabola_sheet(&mut k, false);
        if at != Vec3::ZERO {
            let mut xfm = solidcore::geom::axis2_placement::Axis2Placement::IDENTITY;
            xfm.translate(at);
            solidcore::topology::brep::p5::transform(&mut k, &mut sheet, &xfm, None, false)
                .unwrap();
        }
        let raw =
            build_raw_offset_surface(&k, &mut sheet, &spec, &MitreOptions::default()).unwrap();
        let (sigma, _) = raw_offset_surface_to_brep(&mut k, &raw).unwrap();
        let frame = arrangement_frame(&k, None, [&sigma]).unwrap();
        assert_eq!(frame.is_some(), at != Vec3::ZERO, "thicken frame at {at:?}");
        let arr = build_arrangement(&mut k, None, &raw, &ArrangementOptions::default()).unwrap();
        summaries.push(arrangement_summary(&k, &arr, &raw, &spec, at));
    }
    assert_eq!(
        summaries[0].1,
        vec![(0, 0), (0, 1)],
        "thicken winding pairs"
    );
    assert_same_arrangement(&summaries[0], &summaries[1], "thickened parabola");
}

/// A regular prism of `n` sides 10 long, 20 high, its base polygon centred at `at` with a vertex
/// on the +x axis: a closed solid of `n + 2` planar faces.
fn regular_prism(k: &mut Kernel, n: usize, at: solidcore::math::Vec3) -> Brep {
    use solidcore::curve::curve::Curve;
    use solidcore::math::Vec3;
    use solidcore::primitive::api_curves::create_line_segment;
    use solidcore::sweep::api_brep::create_linear_sweep;
    let step = 2.0 * std::f64::consts::PI / n as f64;
    // (circumradius of a regular n-gon of side 10)
    let r = 5.0 / det::sin(step / 2.0);
    let pts: Vec<_> = (0..=n)
        .map(|i| {
            let a = step * (i % n) as f64;
            at + Vec3::new(r * det::cos(a), r * det::sin(a), 0.0)
        })
        .collect();
    let curves: Vec<Curve> = pts
        .windows(2)
        .map(|w| Curve::from(create_line_segment(w[0], w[1]).unwrap()))
        .collect();
    let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
    let mut prism = create_linear_sweep(k, &refs, Vec3::new(0.0, 0.0, 1.0), 20.0, true).unwrap();
    prism.refresh_cached_topology();
    prism
}

/// #33598, many merges in the frame: a regular 24-sided prism (sides 10, apothem
/// 5 / tan(7.5°) = 37.98, 20 high) shelled -2 closed, at the origin and moved by
/// t = (5000, 0, 0). Its 26 faces and their 26 inward offsets are two nested closed surfaces that
/// do not meet (the wall 2 is under the apothem and half the height), so the arrangement has
/// 3 cells (outside, the wall, the cavity) and 2 · 26 = 52 pieces, each face whole. On main each
/// of the far body's 26 group merges shifted the whole accumulated complex to the origin and
/// back; here they run in one frame, -(5000, 0, 10) (the box's center: the polygon has vertices
/// at 0°, 90°, 180° and 270°, so its box is centred on its center), and must give the same
/// arrangement as at the origin, piece boxes moved back by t.
///
/// This checks the result, not the work. The work is not counted here: cancellation polls do
/// not separate the shifting merges (on main, n = 48 polls 88 276 far and 87 317 at the
/// origin, 1% apart, though the far arrangement takes twice as long), since the boolean polls
/// in its own set-up and the temporary shift polls once per merge. The timings are in the PR.
#[test]
fn s3_arrangement_of_many_merges_far_from_the_origin_is_the_one_at_the_origin_moved() {
    use solidcore::math::Vec3;
    use solidcore::offset::construction::arrangement::{
        arrangement_frame, build_arrangement, raw_offset_surface_to_brep, ArrangementOptions,
    };
    use solidcore::offset::construction::mitres::{
        build_raw_offset_surface, MitreOptions, OffsetSpec,
    };
    use std::collections::BTreeSet;

    let spec = OffsetSpec::Shell {
        thickness: -2.0,
        open_faces: BTreeSet::new(),
    };
    let t = Vec3::new(5000.0, 0.0, 0.0);
    let mut summaries = Vec::new();
    for at in [Vec3::ZERO, t] {
        let mut k = Kernel::default();
        let mut prism = regular_prism(&mut k, 24, at);
        let raw =
            build_raw_offset_surface(&k, &mut prism, &spec, &MitreOptions::default()).unwrap();
        let (sigma, _) = raw_offset_surface_to_brep(&mut k, &raw).unwrap();
        let frame = arrangement_frame(&k, Some(&prism), [&sigma]).unwrap();
        if at == Vec3::ZERO {
            assert_eq!(frame, None);
        } else {
            let want = -(t + Vec3::new(0.0, 0.0, 10.0));
            let got = frame.expect("a frame far from the origin");
            assert!(got.distance(want) <= 1e-6, "{got:?} vs {want:?}");
        }
        let arr =
            build_arrangement(&mut k, Some(&prism), &raw, &ArrangementOptions::default()).unwrap();
        assert_eq!((arr.cells.len(), arr.pieces.len()), (3, 52), "at {at:?}");
        summaries.push(arrangement_summary(&k, &arr, &raw, &spec, at));
    }
    assert_same_arrangement(&summaries[0], &summaries[1], "24-sided prism shell");
}

/// #33598 through the joined sheet offset (#32027: `offset_sheet_joined` is
/// `construct_offset_sheet`, whose S3 is `build_arrangement` with no source body, so the frame
/// is Σ's box alone). The L at 90° and at 45° (a sharp edge between its legs) offset by ±5 at
/// the origin and moved by t = (5000, -3000, 2000), past the boolean's 1000 from the origin, join
/// alike: the same two faces and 7 edges, each face from the same source leg with its box moved
/// by t, the whole sheet's box moved by t, and the same area, h (a + b + 2 d cot(θ/2)) =
/// 40 (130 ± 10 cot(θ/2)): 5600 / 4800 at 90°, 40 (130 ± 24.1421) = 6165.6854 / 4234.3146 at 45°
/// (as `s6_sheet_l_sheets_extend_or_trim_to_their_mitre`). The coordinates at t are near 6000,
/// where a double's step is 9.1e-13, so the moved boxes agree to far below 1e-6; the area is a
/// sum of plane-face integrals that a translation leaves alike up to rounding (1e-7 relative,
/// the s6 test's bound, for both, and 1e-9 relative between them).
#[test]
fn s6_sheet_l_far_from_the_origin_joins_as_at_the_origin() {
    use solidcore::math::Vec3;
    use solidcore::query::api_queries::{brep_bounding_box, face_bounding_box};
    use std::collections::BTreeMap;

    let t = Vec3::new(5000.0, -3000.0, 2000.0);
    let cot = |deg: f64| 1.0 / det::tan(deg.to_radians() / 2.0);
    let corners = |b: &solidcore::geom::extent3d::Extent3d, at: Vec3| -> [f64; 6] {
        let s = [at.x, at.y, at.z];
        [
            b.min_at(0) - s[0],
            b.min_at(1) - s[1],
            b.min_at(2) - s[2],
            b.max_at(0) - s[0],
            b.max_at(1) - s[1],
            b.max_at(2) - s[2],
        ]
    };
    for theta in [90.0, 45.0] {
        for d in [5.0, -5.0] {
            let want = 40.0 * (130.0 + 2.0 * d * cot(theta));
            let mut seen = Vec::new();
            for at in [Vec3::ZERO, t] {
                let what = format!("L {theta}° by {d} at {at:?}");
                let mut k = Kernel::default();
                let mut l = s6_l(&mut k, theta);
                if at != Vec3::ZERO {
                    let mut xfm = solidcore::geom::axis2_placement::Axis2Placement::IDENTITY;
                    xfm.translate(at);
                    solidcore::topology::brep::p5::transform(&mut k, &mut l, &xfm, None, false)
                        .unwrap();
                    // (the frame's condition: the sheet's box, inside Σ's, is centred past
                    // 1000 from the origin, so S3 merges in one frame there)
                    let c = brep_bounding_box(&k, &l, true)
                        .unwrap()
                        .evaluate(0.5, 0.5, 0.5);
                    assert!(c.length_squared() > 1.0e6, "{what}: centre {c:?}");
                }
                let mut made =
                    s6_offset(&mut k, &mut l, d).unwrap_or_else(|e| panic!("{what}: {e:?}"));
                s6_check(&mut k, &l, &mut made, 2, 7, false, &what);
                let area = s6_area(&k, &mut made);
                assert!(
                    (area - want).abs() <= 1e-7 * want,
                    "{what}: {area} vs {want}"
                );
                let faces: BTreeMap<i64, [f64; 6]> = made
                    .face_list()
                    .to_vec()
                    .into_iter()
                    .map(|f| {
                        let b = face_bounding_box(&k, &made, f, true).unwrap();
                        (s6_tags(&made, f)[0], corners(&b, at))
                    })
                    .collect();
                let whole = corners(&brep_bounding_box(&k, &made, true).unwrap(), at);
                seen.push((area, faces, whole));
            }
            let what = format!("L {theta}° by {d}");
            let (near, far) = (&seen[0], &seen[1]);
            assert!(
                (near.0 - far.0).abs() <= 1e-9 * want,
                "{what}: area {} at the origin vs {} moved",
                near.0,
                far.0
            );
            let close =
                |a: &[f64; 6], b: &[f64; 6]| a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-6);
            assert!(
                close(&near.2, &far.2),
                "{what}: box {:?} vs {:?}",
                near.2,
                far.2
            );
            assert_eq!(
                near.1.keys().collect::<Vec<_>>(),
                far.1.keys().collect::<Vec<_>>(),
                "{what}: source legs"
            );
            for (leg, b) in &near.1 {
                assert!(
                    close(b, &far.1[leg]),
                    "{what}: leg {leg} box {b:?} vs {:?}",
                    far.1[leg]
                );
            }
        }
    }
}
