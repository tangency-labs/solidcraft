//! Geodesic offsets against closed forms: a line on a plane (a parallel line), a circle round a
//! cylinder (the circles above and below it), the equator of a sphere (the latitudes `d / R`
//! from it); the parameter box left; the inputs refused. One geodesic from a point (a helix, a ruling
//! stopped at the box, one along its side) and one station's end with its carried tangent; an
//! offset whose ends lie on the box's sides. Geodesics from a knot line and from a rounding
//! either side of one, on a flat sheet with an uneven parametrisation (a straight line) and round
//! a cylinder's joints (a helix).

use super::*;
use crate::math::det;
use crate::math::Vec3;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::primitive::api_primitives::{create_cylinder, create_plane, create_sphere};
use crate::topology::Brep;

/// The surface and parameter box of `b`'s face whose surface `on` accepts a point of.
fn face_of(b: &Brep, pick: impl Fn(&Surface, &Extent2d) -> bool) -> (Surface, Extent2d) {
    for &f in b.face_list() {
        let face = b.face(f).unwrap();
        if let Some(s) = face.surface.as_ref() {
            if pick(s, &face.uv_domain) {
                return (s.clone(), face.uv_domain);
            }
        }
    }
    panic!("no such face");
}

/// The cubic interpolating `n` points `p(i / (n - 1))`, uniform parameters on [0, 1].
fn through(n: usize, p: impl Fn(f64) -> Vec3) -> Curve {
    let params: Vec<f64> = (0..n).map(|i| i as f64 / (n - 1) as f64).collect();
    let points: Vec<Vec3> = params.iter().map(|&t| p(t)).collect();
    Curve::from(
        BSplineCurve::create_interpolating_curve_with_params(
            ParamMethod::ChordLength,
            3,
            3,
            &points,
            &[],
            None,
            false,
            Some(&params),
        )
        .unwrap(),
    )
}

/// Points along `c` at 201 even parameter steps.
fn along(k: &Kernel, c: &Curve) -> Vec<Vec3> {
    let ivl = c.natural_interval();
    (0..=200)
        .map(|i| {
            c.evaluate_point(k, ivl.evaluate(f64::from(i) / 200.0))
                .unwrap()
        })
        .collect()
}

#[test]
fn a_line_on_a_plane_offsets_to_the_parallel_line() {
    let mut k = Kernel::default();
    let b = create_plane(&mut k, Point3::ZERO, 20.0, 10.0).unwrap();
    let (s, dom) = face_of(&b, |_, _| true);
    let line = through(5, |t| Vec3::new(2.0 + 16.0 * t, 5.0, 0.0));
    let mut ys = Vec::new();
    for side in [Side::Left, Side::Right] {
        let o = geodesic_offset(
            &k,
            &s,
            &dom,
            &line,
            &line.natural_interval(),
            3.0,
            side,
            1e-6,
            KnotLines::Met,
        )
        .unwrap();
        assert!(o.worst <= 1e-6, "{o:?}");
        let pts = along(&k, &o.curve);
        for p in &pts {
            assert!(
                ((p.y - 5.0).abs() - 3.0).abs() <= 1e-6 && p.z.abs() <= 1e-9,
                "{p:?}"
            );
        }
        assert!((pts[0].x - 2.0).abs() <= 1e-6 && (pts[200].x - 18.0).abs() <= 1e-6);
        ys.push(pts[100].y);
    }
    // the two sides lie either side of the line
    assert!((ys[0] - 5.0) * (ys[1] - 5.0) < 0.0, "{ys:?}");
}

#[test]
fn a_circle_round_a_cylinder_offsets_to_the_circles_above_and_below() {
    let mut k = Kernel::default();
    let b = create_cylinder(&mut k, Point3::ZERO, 5.0, 10.0).unwrap();
    // the wall: the face whose surface holds a point 5 out at mid height
    let (s, dom) = face_of(&b, |s, d| {
        s.drop_point::<NoObject>(
            &k,
            Vec3::new(5.0, 0.0, 5.0),
            d,
            &DropPointOptions::default(),
        )
        .is_ok_and(|f| f.success && f.gap <= 1e-9)
    });
    let tau = std::f64::consts::TAU;
    let round = through(65, |t| {
        Vec3::new(5.0 * det::cos(tau * t), 5.0 * det::sin(tau * t), 5.0)
    });
    let mut zs = Vec::new();
    for side in [Side::Left, Side::Right] {
        let o = geodesic_offset(
            &k,
            &s,
            &dom,
            &round,
            &round.natural_interval(),
            2.0,
            side,
            1e-5,
            KnotLines::Met,
        )
        .unwrap();
        for p in along(&k, &o.curve) {
            assert!((det::hypot(p.x, p.y) - 5.0).abs() <= 1e-5, "{p:?}");
            assert!(((p.z - 5.0).abs() - 2.0).abs() <= 1e-5, "{p:?}");
        }
        zs.push(o.curve.evaluate_point(&k, 0.5).unwrap().z);
    }
    zs.sort_by(f64::total_cmp);
    assert!(
        (zs[0] - 3.0).abs() <= 1e-5 && (zs[1] - 7.0).abs() <= 1e-5,
        "{zs:?}"
    );
}

/// On a sphere of radius 10 the equator offset 3 along the surface is the latitude 0.3 rad
/// north or south: the geodesics are meridians, so the offset bends with the sphere.
#[test]
fn the_equator_of_a_sphere_offsets_to_the_latitudes_d_over_r_from_it() {
    let mut k = Kernel::default();
    let b = create_sphere(&mut k, Point3::ZERO, 10.0).unwrap();
    let (s, dom) = face_of(&b, |_, _| true);
    let tau = std::f64::consts::TAU;
    let equator = through(65, |t| {
        Vec3::new(10.0 * det::cos(tau * t), 10.0 * det::sin(tau * t), 0.0)
    });
    let (z, r) = (10.0 * det::sin(0.3_f64), 10.0 * det::cos(0.3_f64));
    for side in [Side::Left, Side::Right] {
        let o = geodesic_offset(
            &k,
            &s,
            &dom,
            &equator,
            &equator.natural_interval(),
            3.0,
            side,
            1e-5,
            KnotLines::Met,
        )
        .unwrap();
        for p in along(&k, &o.curve) {
            assert!((p.z.abs() - z).abs() <= 1e-5, "{p:?}: z {z}");
            assert!((det::hypot(p.x, p.y) - r).abs() <= 1e-5, "{p:?}: r {r}");
        }
    }
}

#[test]
fn an_offset_past_the_curves_radius_folds_and_is_refused() {
    let mut k = Kernel::default();
    let b = create_plane(&mut k, Point3::ZERO, 20.0, 10.0).unwrap();
    let (s, dom) = face_of(&b, |_, _| true);
    // A circle of radius 4 about (10, 5): inward by 3 it is the circle of radius 1; by 6 the
    // geodesics cross the centre and the ends run back (the circle of radius 2, the other way).
    let tau = std::f64::consts::TAU;
    let circle = through(65, |t| {
        Vec3::new(
            10.0 + 4.0 * det::cos(tau * t),
            5.0 + 4.0 * det::sin(tau * t),
            0.0,
        )
    });
    let ivl = circle.natural_interval();
    let inward = [Side::Left, Side::Right]
        .into_iter()
        .find(|side| {
            geodesic_offset(
                &k,
                &s,
                &dom,
                &circle,
                &ivl,
                3.0,
                *side,
                1e-5,
                KnotLines::Met,
            )
            .is_ok_and(|o| {
                along(&k, &o.curve)
                    .iter()
                    .all(|p| (det::hypot(p.x - 10.0, p.y - 5.0) - 1.0).abs() < 1e-4)
            })
        })
        .expect("one side runs inward");
    let e = geodesic_offset(
        &k,
        &s,
        &dom,
        &circle,
        &ivl,
        6.0,
        inward,
        1e-5,
        KnotLines::Met,
    )
    .unwrap_err();
    assert!(e.to_string().contains("folds over itself"), "{e}");
    // told by its kind, for an extension that names it too long
    assert!(matches!(e, GeodesicError::Overrun(Overrun::Folds)), "{e:?}");
}

/// On a cylinder of radius 1 the helix `(cos θ, sin θ, θ/2 − 1)`, θ in [π + 0.2, 3π/2 + 0.2],
/// offset `π√5` along the wall: unrolled, the helix runs along (1, 1/2) in (θ, z) and the offset
/// moves it by (−π, 2π) square to that, so the offset is the helix
/// `(−cos θ, −sin θ, θ/2 − 1 + 2π)` on the far side of the cylinder. It does not fold, though its direction in space there runs
/// against the source's (dot product −3/4 of their unscaled tangents).
#[test]
fn a_helix_round_a_cylinder_offsets_to_the_far_side_without_folding() {
    let mut k = Kernel::default();
    let b = create_cylinder(&mut k, Point3::ZERO, 1.0, 10.0).unwrap();
    let (s, dom) = face_of(&b, |s, d| {
        s.drop_point::<NoObject>(
            &k,
            Vec3::new(1.0, 0.0, 5.0),
            d,
            &DropPointOptions::default(),
        )
        .is_ok_and(|f| f.success && f.gap <= 1e-9)
    });
    let (pi, quarter) = (std::f64::consts::PI, std::f64::consts::FRAC_PI_2);
    let lo = pi + 0.2;
    let helix = through(65, |t| {
        let th = lo + quarter * t;
        Vec3::new(det::cos(th), det::sin(th), th / 2.0 - 1.0)
    });
    let ivl = helix.natural_interval();
    let d = pi * 5f64.sqrt();
    // The side going down leaves the wall below z = 0; the side going up is the closed form.
    let both: Vec<_> = [Side::Left, Side::Right]
        .into_iter()
        .map(|side| geodesic_offset(&k, &s, &dom, &helix, &ivl, d, side, 1e-5, KnotLines::Met))
        .collect();
    let up: Vec<&GeodesicOffset> = both.iter().filter_map(|r| r.as_ref().ok()).collect();
    assert_eq!(up.len(), 1, "{both:?}");
    let tau = std::f64::consts::TAU;
    for p in along(&k, &up[0].curve) {
        assert!((det::hypot(p.x, p.y) - 1.0).abs() <= 1e-5, "{p:?}");
        // the offset point's own angle θ' = θ − π, so z = (θ' + π)/2 − 1 + 2π
        let th = det::atan2(p.y, p.x);
        assert!((0.2 - 1e-5..=quarter + 0.2 + 1e-5).contains(&th), "{p:?}");
        assert!((p.z - ((th + pi) / 2.0 - 1.0 + tau)).abs() <= 1e-5, "{p:?}");
    }
}

/// A geodesic that starts on a periodic surface's seam and runs out of the parameter box there
/// reads the spans across the seam: the helix `(cos θ, sin θ, θ/2 − 2)`, θ in [2π − 0.5, 2π],
/// offset `0.2√5` toward smaller θ is the same helix moved by (−0.2, 0.4) in (θ, z), so
/// `z = θ'/2 − 1.5` at its own angle θ' in [2π − 0.7, 2π − 0.2]. Its last station lies on the
/// seam (parameter 0) and its geodesic runs back across it. The other side's geodesics cross
/// the seam on their way.
#[test]
fn a_geodesic_from_the_seam_reads_the_spans_across_it() {
    let mut k = Kernel::default();
    let b = create_cylinder(&mut k, Point3::ZERO, 1.0, 10.0).unwrap();
    let (s, dom) = face_of(&b, |s, d| {
        s.drop_point::<NoObject>(
            &k,
            Vec3::new(1.0, 0.0, 5.0),
            d,
            &DropPointOptions::default(),
        )
        .is_ok_and(|f| f.success && f.gap <= 1e-9)
    });
    let tau = std::f64::consts::TAU;
    let helix = through(65, |t| {
        let th = tau - 0.5 + 0.5 * t;
        Vec3::new(det::cos(th), det::sin(th), th / 2.0 - 2.0)
    });
    let ivl = helix.natural_interval();
    // back: θ' = θ − 0.2 in [2π − 0.7, 2π − 0.2], z = θ'/2 − 1.5; on: θ' = θ + 0.2 in
    // [2π − 0.3, 2π + 0.2] (across the seam), z = θ'/2 − 2.5
    let fits = |o: &GeodesicOffset, lo: f64, rise: f64| {
        along(&k, &o.curve).iter().all(|p| {
            // the angle taken within half a turn of the range's middle
            let mid = lo + 0.25;
            let th = mid + (det::atan2(p.y, p.x) - mid + 0.5 * tau).rem_euclid(tau) - 0.5 * tau;
            (det::hypot(p.x, p.y) - 1.0).abs() <= 1e-5
                && (lo - 1e-5..=lo + 0.5 + 1e-5).contains(&th)
                && (p.z - (th / 2.0 + rise)).abs() <= 1e-5
        })
    };
    let offsets: Vec<GeodesicOffset> = [Side::Left, Side::Right]
        .into_iter()
        .map(|side| {
            geodesic_offset(
                &k,
                &s,
                &dom,
                &helix,
                &ivl,
                0.2 * 5f64.sqrt(),
                side,
                1e-5,
                KnotLines::Met,
            )
        })
        .collect::<Result<_>>()
        .unwrap();
    let back = offsets.iter().filter(|o| fits(o, tau - 0.7, -1.5)).count();
    let on = offsets.iter().filter(|o| fits(o, tau - 0.3, -2.5)).count();
    assert_eq!((back, on), (1, 1));
    // a helix on a cylinder is smooth on both sides of the seam: the first stations do, as on
    // a span (no step reads across the seam)
    for o in &offsets {
        assert!(o.stations == 17 && o.worst <= 1e-5, "{o:?}");
    }
}

/// Where a step's way first meets a knot line ([`knot_ahead`]) that is not the one it starts on:
/// every line but those within [`rounding`] of `x0`, however small a part of the way off.
fn knot_on_way(
    x0: f64,
    x1: f64,
    reach: f64,
    knots: &[f64],
    period: f64,
) -> Result<Option<(f64, f64)>> {
    let apart = (0.0, rounding(x0, knots, period));
    knot_ahead(x0, x1, reach, apart, knots, period)
}

/// A knot's periodic copies are taken from `x0` on in the direction of travel: from 0 toward
/// −16 with a knot at 0 every 1, the first crossing is −1, a sixteenth of the way (the copy at 0
/// lies in the sliver at `x0`), not a copy eight seams on.
#[test]
fn a_periodic_knot_is_met_first_in_the_direction_of_travel() {
    assert_eq!(
        knot_on_way(0.0, -16.0, 1.0, &[0.0], 1.0).unwrap(),
        Some((0.0625, -1.0))
    );
    assert_eq!(
        knot_on_way(0.0, 16.0, 1.0, &[0.0], 1.0).unwrap(),
        Some((0.0625, 1.0))
    );
    // the next copy, at 1, lies past the way's end at 0.5
    assert_eq!(knot_on_way(0.25, 0.5, 1.0, &[0.0], 1.0).unwrap(), None);
    // not periodic: the knot itself, a quarter of the way
    assert_eq!(
        knot_on_way(0.0, -16.0, 1.0, &[-4.0], 0.0).unwrap(),
        Some((0.25, -4.0))
    );
}

/// A way more than 2^20 periods from a knot is refused, not looped over: at 2^53 periods and
/// past them `m + 1.0` is `m`, so the old lookup never ended.
#[test]
fn a_knot_lookup_past_2_to_the_20_turns_is_refused_and_ends() {
    for x1 in [-1e17, 1e17, -9_007_199_254_740_992.0, f64::MAX] {
        let r = knot_on_way(0.0, x1, 1.0, &[0.0], 1.0);
        assert!(
            matches!(
                r,
                Err(GeodesicError::Kernel(SolidError::InvalidInput { .. }))
            ),
            "{x1}: {r:?}"
        );
    }
    // 2^20 periods on: still found, the first copy at −1 (2^−20 of the way)
    assert_eq!(
        knot_on_way(0.0, -1_048_576.0, 1.0, &[0.0], 1.0).unwrap(),
        Some((1.0 / 1_048_576.0, -1.0))
    );
}

/// A line up a cylinder of radius 5 offsets round it (by 2: the line 0.4 rad round); offset by
/// 1e20 its Runge-Kutta stages run some 1e17 turns round, and the offset is refused rather than
/// never returning.
#[test]
fn an_offset_winding_too_often_round_a_cylinder_is_refused() {
    let mut k = Kernel::default();
    let b = create_cylinder(&mut k, Point3::ZERO, 5.0, 10.0).unwrap();
    let (s, dom) = face_of(&b, |s, d| {
        s.drop_point::<NoObject>(
            &k,
            Vec3::new(5.0, 0.0, 5.0),
            d,
            &DropPointOptions::default(),
        )
        .is_ok_and(|f| f.success && f.gap <= 1e-9)
    });
    let up = through(5, |t| Vec3::new(0.0, 5.0, 2.0 + 6.0 * t));
    let ivl = up.natural_interval();
    let o = geodesic_offset(
        &k,
        &s,
        &dom,
        &up,
        &ivl,
        2.0,
        Side::Left,
        1e-5,
        KnotLines::Met,
    )
    .unwrap();
    for p in along(&k, &o.curve) {
        let turn = (det::atan2(p.y, p.x) - std::f64::consts::FRAC_PI_2).abs();
        assert!(
            (det::hypot(p.x, p.y) - 5.0).abs() <= 1e-5 && (turn - 0.4).abs() <= 1e-5,
            "{p:?}"
        );
    }
    let e = geodesic_offset(
        &k,
        &s,
        &dom,
        &up,
        &ivl,
        1e20,
        Side::Left,
        1e-5,
        KnotLines::Met,
    )
    .unwrap_err();
    assert!(
        e.to_string().contains("winding more than 2^20 times"),
        "{e}"
    );
}

#[test]
fn an_offset_off_the_surface_and_bad_inputs_are_refused() {
    let mut k = Kernel::default();
    let b = create_plane(&mut k, Point3::ZERO, 20.0, 10.0).unwrap();
    let (s, dom) = face_of(&b, |_, _| true);
    // 1 from the sheet's edge at y = 10: one side leaves it at 3
    let near_edge = through(5, |t| Vec3::new(2.0 + 16.0 * t, 9.0, 0.0));
    let left = geodesic_offset(
        &k,
        &s,
        &dom,
        &near_edge,
        &near_edge.natural_interval(),
        3.0,
        Side::Left,
        1e-6,
        KnotLines::Met,
    );
    let right = geodesic_offset(
        &k,
        &s,
        &dom,
        &near_edge,
        &near_edge.natural_interval(),
        3.0,
        Side::Right,
        1e-6,
        KnotLines::Met,
    );
    assert!(
        matches!(
            (&left, &right),
            (Err(GeodesicError::Overrun(Overrun::Leaves)), Ok(_))
                | (Ok(_), Err(GeodesicError::Overrun(Overrun::Leaves)))
        ),
        "{left:?} {right:?}"
    );
    // the side that leaves is told by its kind (above); a refused input is no overrun (below)
    let line = through(5, |t| Vec3::new(2.0 + 16.0 * t, 5.0, 0.0));
    for (d, tol) in [
        (0.0, 1e-6),
        (-1.0, 1e-6),
        (f64::NAN, 1e-6),
        (1.0, 0.0),
        (1.0, f64::INFINITY),
    ] {
        assert!(matches!(
            geodesic_offset(
                &k,
                &s,
                &dom,
                &line,
                &line.natural_interval(),
                d,
                Side::Left,
                tol,
                KnotLines::Met
            ),
            Err(GeodesicError::Kernel(SolidError::InvalidInput { .. }))
        ));
    }
    let point = Extent1d::from_value(0.5);
    assert!(matches!(
        geodesic_offset(
            &k,
            &s,
            &dom,
            &line,
            &point,
            1.0,
            Side::Left,
            1e-6,
            KnotLines::Met
        ),
        Err(GeodesicError::Kernel(SolidError::InvalidInput { .. }))
    ));
    let refused = geodesic_offset(
        &k,
        &s,
        &dom,
        &line,
        &line.natural_interval(),
        -1.0,
        Side::Left,
        1e-6,
        KnotLines::Met,
    )
    .unwrap_err();
    assert!(
        matches!(
            refused,
            GeodesicError::Kernel(SolidError::InvalidInput { .. })
        ),
        "{refused:?}"
    );
}

/// Each overrun is its own variant, and as a kernel error reads as it always did: the
/// `InvalidInput` of this module's operation with its reason, word for word; any other refusal
/// passes through unchanged.
#[test]
fn each_overrun_maps_to_its_variant_and_keeps_its_words() {
    let words = [
        (
            Overrun::Folds,
            "curve::geodesic_offset: invalid input: the offset folds over itself: the distance is past the curve's radius of curvature on the surface",
        ),
        (
            Overrun::Leaves,
            "curve::geodesic_offset: invalid input: the offset leaves the surface: a geodesic runs out of its parameter box",
        ),
    ];
    for (o, said) in words {
        assert_eq!(GeodesicError::Overrun(o).to_string(), said);
        match GeodesicError::Overrun(o).into_solid_error() {
            SolidError::InvalidInput { operation, reason } => {
                assert_eq!((operation, reason), (OP, o.reason()));
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(leaves().to_string(), words[1].1);
    // another refusal is no overrun, whatever its words
    let other = GeodesicError::Kernel(SolidError::invalid_input("another", LEAVES));
    assert!(matches!(
        &other,
        GeodesicError::Kernel(SolidError::InvalidInput {
            operation: "another",
            ..
        })
    ));
    assert_eq!(
        other.into_solid_error().to_string(),
        format!("another: invalid input: {LEAVES}")
    );
}

/// The wall of the cylinder of radius 5 about z (10 high) and its parameter box.
fn wall(k: &mut Kernel) -> (Surface, Extent2d) {
    let b = create_cylinder(k, Point3::ZERO, 5.0, 10.0).unwrap();
    face_of(&b, |s, d| {
        s.drop_point::<NoObject>(k, Vec3::new(5.0, 0.0, 5.0), d, &DropPointOptions::default())
            .is_ok_and(|f| f.success && f.gap <= 1e-9)
    })
}

/// On the cylinder of radius 5 the geodesic from (5, 0, 1) leaving at 30 degrees to the circle
/// round it is the helix `(5 cos(s cos a / 5), 5 sin(s cos a / 5), 1 + s sin a)` on its arc
/// length `s` (unrolled, a straight line), across the seam. Straight up it is the ruling, and it
/// stops where it meets the wall's top (z = 10): 9 long, not the 20 asked.
#[test]
fn a_geodesic_from_a_point_is_the_helix_and_stops_at_the_box() {
    let mut k = Kernel::default();
    let (s, dom) = wall(&mut k);
    let a = std::f64::consts::FRAC_PI_6;
    let (ca, sa) = (det::cos(a), det::sin(a));
    let g = geodesic_from(
        &k,
        &s,
        &dom,
        Vec3::new(5.0, 0.0, 1.0),
        Vec3::new(0.0, ca, sa),
        8.0,
        1e-7,
        KnotLines::Met,
    )
    .unwrap();
    assert!(g.worst <= 1e-7, "{}", g.worst);
    let ivl = g.curve.natural_interval();
    assert!(
        (ivl.min()).abs() <= 1e-12 && (ivl.max() - 8.0).abs() <= 1e-12,
        "{ivl:?}"
    );
    for i in 0..=64 {
        let at = 8.0 * f64::from(i) / 64.0;
        let p = g.curve.evaluate_point(&k, at).unwrap();
        let th = at * ca / 5.0;
        let want = Vec3::new(5.0 * det::cos(th), 5.0 * det::sin(th), 1.0 + at * sa);
        assert!(p.distance(want) <= 1e-6, "{at}: {p:?} vs {want:?}");
    }
    let up = geodesic_from(
        &k,
        &s,
        &dom,
        Vec3::new(5.0, 0.0, 1.0),
        Vec3::new(0.0, 0.0, 1.0),
        20.0,
        1e-7,
        KnotLines::Met,
    )
    .unwrap();
    let ivl = up.curve.natural_interval();
    assert!((ivl.max() - 9.0).abs() <= 1e-6, "{ivl:?}");
    let end = up.curve.evaluate_point(&k, ivl.max()).unwrap();
    assert!(end.distance(Vec3::new(5.0, 0.0, 10.0)) <= 1e-6, "{end:?}");
}

/// The circle at z = 5 round the cylinder of radius 5: the geodesic 2 across it at its point
/// at angle `th` ends at `(5 cos th, 5 sin th, 5 +- 2)` (a ruling), and the circle's tangent
/// carried there is still `(-sin th, cos th, 0)`, the offset circle's own direction.
#[test]
fn a_geodesic_end_is_the_ruling_end_and_carries_the_tangent() {
    let mut k = Kernel::default();
    let (s, dom) = wall(&mut k);
    let round = Curve::from(
        crate::primitive::api_curves::create_arc(Point3::new(0.0, 0.0, 5.0), 5.0, 0.0, 360.0)
            .unwrap(),
    );
    let ivl = round.natural_interval();
    let mut zs = Vec::new();
    for side in [Side::Left, Side::Right] {
        for f in [0.1, 0.25, 0.7] {
            let t = ivl.evaluate(f);
            let on = round.evaluate_point(&k, t).unwrap();
            let th = det::atan2(on.y, on.x);
            let (p, carried) =
                geodesic_end(&k, &s, &dom, &round, t, 2.0, side, 1e-7, KnotLines::Met).unwrap();
            assert!((det::hypot(p.x - on.x, p.y - on.y)) <= 1e-7, "{p:?}");
            assert!(((p.z - 5.0).abs() - 2.0).abs() <= 1e-7, "{p:?}");
            let want = Vec3::new(-det::sin(th), det::cos(th), 0.0);
            assert!(carried.distance(want) <= 1e-7, "{carried:?} vs {want:?}");
            zs.push(p.z);
        }
    }
    assert!(zs.iter().any(|z| *z > 6.0) && zs.iter().any(|z| *z < 4.0));
}

/// A geodesic shorter than the settling of its ends (a thousandth up the cylinder's ruling from
/// its middle, at a tolerance of 0.02) runs all its length inside the box: it is that piece of
/// the ruling, not refused as leaving the box at its start.
#[test]
fn a_geodesic_shorter_than_its_settling_runs_its_length() {
    let mut k = Kernel::default();
    let (s, dom) = wall(&mut k);
    let g = geodesic_from(
        &k,
        &s,
        &dom,
        Vec3::new(5.0, 0.0, 5.0),
        Vec3::new(0.0, 0.0, 1.0),
        0.001,
        0.02,
        KnotLines::Met,
    )
    .unwrap();
    let ivl = g.curve.natural_interval();
    assert!((ivl.max() - 0.001).abs() <= 1e-12, "{ivl:?}");
    let end = g.curve.evaluate_point(&k, ivl.max()).unwrap();
    assert!(end.distance(Vec3::new(5.0, 0.0, 5.001)) <= 1e-9, "{end:?}");
}

/// A geodesic from a millionth below the wall's top, straight up, asked 100 000 long at a
/// tolerance of 1e-7: its first steps (6250 long) cross the top a sixth of a billionth of the
/// way along, nearer than the knots' margin; it still stops there, a millionth long.
#[test]
fn a_geodesic_a_sliver_from_the_box_stops_at_its_side() {
    let mut k = Kernel::default();
    let (s, dom) = wall(&mut k);
    let g = geodesic_from(
        &k,
        &s,
        &dom,
        Vec3::new(5.0, 0.0, 10.0 - 1e-6),
        Vec3::new(0.0, 0.0, 1.0),
        100_000.0,
        1e-7,
        KnotLines::Met,
    )
    .unwrap();
    let ivl = g.curve.natural_interval();
    assert!((ivl.max() - 1e-6).abs() <= 1e-8, "{ivl:?}");
    let end = g.curve.evaluate_point(&k, ivl.max()).unwrap();
    assert!(end.distance(Vec3::new(5.0, 0.0, 10.0)) <= 1e-8, "{end:?}");
}

/// The same sliver below the top, a thousandth of a radian short of the wall's quarter knot
/// (its rational circle's, at 90 degrees) and leaving at 45 degrees round and up: the first step
/// (6250 long) meets the knot a millionth of the way along, past the knots' margin, and the top
/// before it, a quarter of a billionth of the way, inside the margin. The step is cut at the
/// top, the nearer, and the geodesic stops there, sqrt 2 millionths long (unrolled, a straight
/// line at 45 degrees); not cut at the knot, past the top, as leaving the surface.
#[test]
fn a_side_within_the_margin_comes_before_a_knot_beyond_it() {
    let mut k = Kernel::default();
    let (s, dom) = wall(&mut k);
    let phi = std::f64::consts::FRAC_PI_2 - 1e-3;
    let (c, sn) = (det::cos(phi), det::sin(phi));
    let g = geodesic_from(
        &k,
        &s,
        &dom,
        Vec3::new(5.0 * c, 5.0 * sn, 10.0 - 1e-6),
        Vec3::new(-sn, c, 1.0),
        100_000.0,
        1e-7,
        KnotLines::Met,
    )
    .unwrap();
    let ivl = g.curve.natural_interval();
    let run = 2f64.sqrt() * 1e-6;
    assert!((ivl.max() - run).abs() <= 1e-8, "{ivl:?}");
    let end = g.curve.evaluate_point(&k, ivl.max()).unwrap();
    let th = phi + 1e-6 / 5.0;
    let want = Vec3::new(5.0 * det::cos(th), 5.0 * det::sin(th), 10.0);
    assert!(end.distance(want) <= 1e-8, "{end:?} vs {want:?}");
}

/// The Runge-Kutta march polls the kernel at every step (its analytic evaluations take none):
/// the helix 8 long polls at least once per step of its first settled shot (16 steps, doubled
/// at least once), and a tank of fuel that runs out within the march stops the geodesic as out
/// of fuel, a cancelled kernel as cancelled.
#[test]
fn the_march_polls_cancellation_and_fuel() {
    use crate::kernel::CancelToken;
    let mut k = Kernel::default();
    let (s, dom) = wall(&mut k);
    let a = std::f64::consts::FRAC_PI_6;
    let shoot = |k: &Kernel| {
        geodesic_from(
            k,
            &s,
            &dom,
            Vec3::new(5.0, 0.0, 1.0),
            Vec3::new(0.0, det::cos(a), det::sin(a)),
            8.0,
            1e-7,
            KnotLines::Met,
        )
    };
    let count = CancelToken::after_polls(u64::MAX);
    k.set_cancel_token(count.clone());
    shoot(&k).unwrap();
    let polls = count.polls().unwrap();
    assert!(polls >= 48, "{polls}");
    k.set_cancel_token(CancelToken::with_fuel(polls / 2));
    assert!(matches!(
        shoot(&k),
        Err(GeodesicError::Kernel(SolidError::OutOfFuel { .. }))
    ));
    let stop = CancelToken::new();
    stop.cancel();
    k.set_cancel_token(stop);
    assert!(matches!(
        shoot(&k),
        Err(GeodesicError::Kernel(SolidError::Cancelled { .. }))
    ));
}

/// The same sliver asked 10^12 long: its first steps are 6.25e10 long, so the length left after
/// the millionth it runs to the top rounds back to 10^12. The length run is added up, not read
/// as the length asked less what is left: it still stops at the top, a millionth long.
#[test]
fn a_sliver_of_a_huge_length_still_stops_at_the_side() {
    let mut k = Kernel::default();
    let (s, dom) = wall(&mut k);
    let g = geodesic_from(
        &k,
        &s,
        &dom,
        Vec3::new(5.0, 0.0, 10.0 - 1e-6),
        Vec3::new(0.0, 0.0, 1.0),
        1e12,
        1e-7,
        KnotLines::Met,
    )
    .unwrap();
    let ivl = g.curve.natural_interval();
    assert!((ivl.max() - 1e-6).abs() <= 1e-8, "{ivl:?}");
    let end = g.curve.evaluate_point(&k, ivl.max()).unwrap();
    assert!(end.distance(Vec3::new(5.0, 0.0, 10.0)) <= 1e-8, "{end:?}");
}

/// A line across the plate's whole height (y 0 to 10), tilted a millionth of its height off
/// square: offset 3 to either side it is the parallel line, its ends on the plate's sides. At
/// one end the geodesic square to the line runs out across the side at a slope of 1e-7, 3e-7 out
/// by its end: within the box's tolerance, so the offset's geodesic is not stopped there (only a
/// geodesic from a point stops at the box, [`geodesic_from`]).
#[test]
fn an_offset_whose_ends_lie_on_the_box_sides_is_not_stopped_there() {
    let mut k = Kernel::default();
    let b = create_plane(&mut k, Point3::ZERO, 20.0, 10.0).unwrap();
    let (s, dom) = face_of(&b, |_, _| true);
    let tilt = 1e-6;
    let line = through(5, |t| Vec3::new(8.0 + tilt * t, 10.0 * t, 0.0));
    for side in [Side::Left, Side::Right] {
        let o = geodesic_offset(
            &k,
            &s,
            &dom,
            &line,
            &line.natural_interval(),
            3.0,
            side,
            1e-6,
            KnotLines::Met,
        )
        .unwrap_or_else(|e| panic!("{side:?}: {e:?}"));
        let pts = along(&k, &o.curve);
        for p in &pts {
            assert!(((p.x - 8.0).abs() - 3.0).abs() <= 1e-5, "{side:?}: {p:?}");
        }
        assert!(
            pts[0].y.abs() <= 1e-6 && (pts[200].y - 10.0).abs() <= 1e-6,
            "{side:?}: {pts:?}"
        );
    }
}

/// From the wall's bottom edge (z = 0, a side of its box) along the circle there, tilted down
/// 1e-10: 8e-10 out by its end, within the settling (1e-8), so it runs along the side, all its 8
/// along the bottom circle; it is not refused as leaving the box at its start.
#[test]
fn a_geodesic_along_a_side_of_the_box_runs_its_length() {
    let mut k = Kernel::default();
    let (s, dom) = wall(&mut k);
    let g = geodesic_from(
        &k,
        &s,
        &dom,
        Vec3::new(5.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, -1e-10),
        8.0,
        1e-7,
        KnotLines::Met,
    )
    .unwrap();
    let ivl = g.curve.natural_interval();
    assert!((ivl.max() - 8.0).abs() <= 1e-12, "{ivl:?}");
    for i in 0..=64 {
        let at = 8.0 * f64::from(i) / 64.0;
        let p = g.curve.evaluate_point(&k, at).unwrap();
        let want = Vec3::new(5.0 * det::cos(at / 5.0), 5.0 * det::sin(at / 5.0), 0.0);
        assert!(p.distance(want) <= 1e-6, "{at}: {p:?} vs {want:?}");
    }
}

/// The plate 10 square, from (5, 0, 0) on its side y = 0 along (1, -0.01, 0), 1 long at a
/// tolerance of 0.2 (settling 0.02): it moves out across the side at a hundredth of its speed,
/// 0.01 out by its end, within the settling, so the start's check lets it run along the side. Its
/// steps hold it there: not refused as leaving the surface where its first step's half-stage
/// (1/32 on) lies 3.1e-4 out, past the box's tolerance (1e-4). It runs all its length on the side,
/// 1 / sqrt(1.0001) along it. Pointing out of the box as much as along it, (1, -1, 0), it leaves
/// at its start and is refused.
#[test]
fn a_geodesic_drifting_off_a_side_within_the_settling_is_held_on_it() {
    let mut k = Kernel::default();
    let b = create_plane(&mut k, Point3::ZERO, 10.0, 10.0).unwrap();
    let (s, dom) = face_of(&b, |_, _| true);
    let from = Vec3::new(5.0, 0.0, 0.0);
    let g = geodesic_from(
        &k,
        &s,
        &dom,
        from,
        Vec3::new(1.0, -0.01, 0.0),
        1.0,
        0.2,
        KnotLines::Met,
    )
    .unwrap_or_else(|e| panic!("{e:?}"));
    let ivl = g.curve.natural_interval();
    assert!((ivl.max() - 1.0).abs() <= 1e-12, "{ivl:?}");
    let speed = 1.0 / 1.0001f64.sqrt();
    for i in 0..=64 {
        let at = f64::from(i) / 64.0;
        let p = g.curve.evaluate_point(&k, at).unwrap();
        let want = Vec3::new(5.0 + speed * at, 0.0, 0.0);
        assert!(p.distance(want) <= 1e-9, "{at}: {p:?} vs {want:?}");
    }
    let out = geodesic_from(
        &k,
        &s,
        &dom,
        from,
        Vec3::new(1.0, -1.0, 0.0),
        1.0,
        0.2,
        KnotLines::Met,
    );
    assert!(
        matches!(&out, Err(GeodesicError::Kernel(e @ SolidError::InvalidInput { .. })) if format!("{e:?}").contains("at its start")),
        "{out:?}"
    );
}

/// A fit that agrees with the truth at its stations and its spans' middles and bulges between:
/// the line from (0, 0, 0) to (1, 0, 0) against the truth `(t, 0.01 sin 4 pi t, 0)` (zero at
/// every quarter of [0, 1]), stations at 0, 1/2 and 1. The middles (1/4, 3/4) read no gap; the
/// spans' quarter points (1/8, 3/8, 5/8, 7/8) read the bulge, 0.01.
#[test]
fn the_quarter_points_read_a_bulge_the_middles_miss() {
    let k = Kernel::default();
    let line = Curve::from(
        crate::primitive::api_curves::create_line_segment(Point3::ZERO, Point3::new(1.0, 0.0, 0.0))
            .unwrap(),
    );
    let ivl = line.natural_interval();
    let at = |t: f64| (t - ivl.min()) / (ivl.max() - ivl.min());
    let truth = |t: f64| -> Result<Point3> {
        let p = line.evaluate_point(&k, t).map_err(GeodesicError::Kernel)?;
        Ok(p + Vec3::new(
            0.0,
            0.01 * det::sin(4.0 * std::f64::consts::PI * at(t)),
            0.0,
        ))
    };
    let params = station_params(&ivl, 3);
    for (a, b) in params.iter().zip(params.iter().skip(1)) {
        let mid = 0.5 * (a + b);
        let gap = line
            .evaluate_point(&k, mid)
            .unwrap()
            .distance(truth(mid).unwrap());
        assert!(gap <= 1e-12, "{gap}");
    }
    let gap = gap_at_quarters(&k, &line, &params, truth).unwrap();
    assert!((gap - 0.01).abs() <= 1e-12, "{gap}");
}

/// A bicubic sheet lying in the plane z = 0, about 40 by 20, whose parametrisation is not flat:
/// one parameter over [0, 1] along it, the other over [0, 2] across it with a knot line at 1,
/// `times` over (1 to 3: at 2 the second derivatives jump there, at 1 the third; at 3 the net
/// is even beside the line, so the first derivatives still agree and the second jump). The
/// point at `(i, j)` along and across is `(x_i + s_j, y_j)`: `x` uneven, and `s` skews the lines
/// across, so the geodesic equation's two rows mix. With `weighted`, weights apart along and
/// across. `turned` swaps u and v. Every geodesic of a flat sheet is a straight line, whatever
/// its parametrisation.
fn flat_sheet(times: usize, weighted: bool, turned: bool) -> Surface {
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::math::CPoint;
    let mut across = vec![0.0; 4];
    across.extend(vec![1.0; times]);
    across.extend([2.0; 4]);
    let along = [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let last = across.len() - 5;
    // the points across, off their even places next to either end only
    let off = |j: usize, second: f64, next_to_last: f64| {
        if j == 1 {
            second
        } else if j == last - 1 {
            next_to_last
        } else {
            0.0
        }
    };
    let xs = [(0.0, 1.0), (8.0, 1.3), (30.0, 0.8), (40.0, 1.0)];
    let point = |i: usize, j: usize| {
        let g = (across[j + 1] + across[j + 2] + across[j + 3]) / 3.0;
        let (x, wx) = xs[i];
        let w = if weighted {
            wx * (1.0 + off(j, 0.4, 0.4))
        } else {
            1.0
        };
        let (x, y) = (x + 3.0 * g + off(j, 1.0, 2.0), 10.0 * g + off(j, 1.5, -1.0));
        CPoint::new(w * x, w * y, 0.0, w)
    };
    let (n, m) = (xs.len() - 1, last);
    let s = if turned {
        let pw: Vec<Vec<CPoint>> = (0..=m)
            .map(|j| (0..=n).map(|i| point(i, j)).collect())
            .collect();
        BSplineSurface::from_data(m, n, 3, 3, across.len() - 1, 7, &pw, &across, &along)
    } else {
        let pw: Vec<Vec<CPoint>> = (0..=n)
            .map(|i| (0..=m).map(|j| point(i, j)).collect())
            .collect();
        BSplineSurface::from_data(n, m, 3, 3, 7, across.len() - 1, &pw, &along, &across)
    };
    Surface::from(s.unwrap())
}

/// #37096: a geodesic that starts on a knot line, or a few roundings either side of it, and runs
/// along it, or leaves it or crosses it at a shallow angle. On a flat sheet it is the straight
/// line from its start along its direction ([`flat_sheet`]), 12 long, for a knot of each
/// multiplicity, plain and weighted, the line across u and across v, both ways along it. The
/// rule at 64 steps lies within 1e-8 of it (its fourth-order error there is 5e-9). Before, a
/// start the wrong side of the line by a rounding crossed it at a rate of a rounding too, and
/// Newton's correction (gap over rate) took all that was left of the 12 in one step.
#[test]
fn a_geodesic_along_a_knot_line_from_a_rounding_off_it_is_straight() {
    let k = Kernel::default();
    let e = f64::EPSILON;
    let offs = [
        0.0,
        e,
        2.0 * e,
        -0.5 * e,
        -3.0 * e,
        20.0 * e,
        1e-12,
        -1e-12,
        1e-10,
    ];
    let tilts = [0.0, 1e-15, 1e-9, 1e-6, 0.1, -1e-15, -1e-9, -1e-6, -0.1];
    for times in 1..=3 {
        for (weighted, turned) in [(false, false), (false, true), (true, false), (true, true)] {
            let s = flat_sheet(times, weighted, turned);
            let dom = s.natural_uv_domain_with_nurb(&k).unwrap();
            let shoot = Shoot::new(&k, &s, &dom, None, 12.0, Side::Left, 1e-7).unwrap();
            for off in offs {
                for tilt in tilts {
                    for way in [1.0, -1.0] {
                        let (along, across) = (0.5 - 0.25 * way, 1.0 + off);
                        let uv = if turned {
                            Point2::new(across, along)
                        } else {
                            Point2::new(along, across)
                        };
                        let d = shoot.derivs(uv, (0.0, 0.0)).unwrap();
                        let w = Vec3::new(way * det::cos(tilt), det::sin(tilt), 0.0);
                        let (a, b) = Shoot::parameter_direction(&d, w).unwrap();
                        let (end, _, stopped) =
                            shoot.integrate_over([uv.x, uv.y, a, b], 64, 12.0).unwrap();
                        let p = shoot.derivs(end, (0.0, 0.0)).unwrap().p;
                        let gap = p.distance(d.p + w * 12.0);
                        assert!(
                            gap <= 1e-8 && stopped.is_none(),
                            "{times} times, weighted {weighted}, turned {turned}, {off:e} off, tilt {tilt:e}, way {way}: {gap:e}"
                        );
                    }
                }
            }
        }
    }
}

/// #37079: a geodesic that starts a rounding before a joint of a rational circle and crosses it.
/// Round the cylinder of radius 5, from every joint of its circle, the seam's two ends included,
/// and up to 1e-12 either side, at 30 degrees up and both ways round: 4 long it is the helix
/// turning `4 cos 30 / 5` and rising `4 sin 30`. The rule at 64 steps lies within 1e-8 of it, as
/// from the joint itself. Before, the first step read the arc behind the joint, whose second
/// derivatives differ, and the end moved in proportion to that step only.
#[test]
fn a_geodesic_from_a_rounding_before_a_joint_reads_the_arc_it_runs_into() {
    let mut k = Kernel::default();
    let (s, dom) = wall(&mut k);
    let shoot = Shoot::new(&k, &s, &dom, None, 4.0, Side::Left, 1e-7).unwrap();
    let round = dom.u_interval();
    let middle = dom.v_interval().evaluate(0.5);
    let rounds = f64::EPSILON * round.max().abs().max(round.min().abs());
    let slope = std::f64::consts::FRAC_PI_6;
    let (turn, rise) = (4.0 * det::cos(slope) / 5.0, 4.0 * det::sin(slope));
    let mut from = 0;
    for &joint in &shoot.knots.0 {
        for off in [
            0.0,
            0.5 * rounds,
            rounds,
            3.0 * rounds,
            1e-12 * round.length(),
        ] {
            for u in [joint - off, joint + off] {
                if u < round.min() || u > round.max() {
                    continue;
                }
                let uv = Point2::new(u, middle);
                let d = shoot.derivs(uv, (0.0, 0.0)).unwrap();
                let (c, sn) = (d.p.x / 5.0, d.p.y / 5.0);
                for way in [1.0, -1.0] {
                    let w = Vec3::new(
                        -way * det::cos(slope) * sn,
                        way * det::cos(slope) * c,
                        det::sin(slope),
                    );
                    let (a, b) = Shoot::parameter_direction(&d, w).unwrap();
                    let (end, _, stopped) =
                        shoot.integrate_over([u, middle, a, b], 64, 4.0).unwrap();
                    let p = shoot.derivs(end, (0.0, 0.0)).unwrap().p;
                    let (tc, ts) = (det::cos(turn), way * det::sin(turn));
                    let want = Vec3::new(
                        5.0 * (c * tc - sn * ts),
                        5.0 * (sn * tc + c * ts),
                        d.p.z + rise,
                    );
                    let gap = p.distance(want);
                    assert!(
                        gap <= 1e-8 && stopped.is_none(),
                        "joint {joint}, u {u:e}, way {way}: {gap:e}"
                    );
                    from += 1;
                }
            }
        }
    }
    // a full circle has at least two arcs: the seam's two ends (6 starts each, both ways), and a
    // joint inside (10)
    assert!(from >= 44, "{from}");
}

/// A parameter within its own rounding of a knot line it moves towards is put on the line, and
/// only then: not one moving away, nor one resting, nor one 16 roundings off. Beside the knot at
/// 0, where numbers lie closer, the rounding is still that of the largest knot, 2. On a periodic
/// parameter the line is the knot's nearest copy, and where the seam's two ends name one line a
/// rounding apart, the farther on of the two.
#[test]
fn a_parameter_a_rounding_before_a_knot_is_on_it() {
    let e = f64::EPSILON;
    let knots = [0.0, 1.0, 2.0];
    for (x, rate, want) in [
        (1.0 + e, -1.0, 1.0),
        (1.0 + 8.0 * e, -1e-18, 1.0),
        (1.0 - 0.5 * e, 1e-18, 1.0),
        (1.0 + e, 1.0, 1.0 + e),
        (1.0 + e, 0.0, 1.0 + e),
        (1.0 + 16.0 * e, -1.0, 1.0 + 16.0 * e),
        (1e-17, -1.0, 0.0),
        (1.0, 1.0, 1.0),
        (0.5, 1.0, 0.5),
    ] {
        assert_eq!(onto_line(x, rate, &knots, 0.0), want, "{x:e} at {rate:e}");
    }
    assert!(onto_line(f64::NEG_INFINITY, 1.0, &knots, 0.0).is_infinite());
    let ring = [0.0, 0.25, 1.0];
    assert_eq!(onto_line(1.0 - 0.5 * e, 1.0, &ring, 1.0), 1.0);
    assert_eq!(onto_line(3.25 + 2.0 * e, -1.0, &ring, 1.0), 3.25);
    assert_eq!(onto_line(-e, 1.0, &ring, 1.0), 0.0);
}

/// A knot far off does not make the spans near a parameter a rounding wide. Four roundings of
/// 1e16 are 8.9: by them 0.5 would be on the line at 2, and no line between would be met. It is on
/// neither line beside it and meets the one at 1, half its way on; a rounding before that line it is
/// on it as ever.
#[test]
fn a_distant_knot_does_not_put_a_parameter_on_a_line_a_span_away() {
    let e = f64::EPSILON;
    let knots = [0.0, 1.0, 2.0, 1e16];
    for (x, rate, want) in [
        (0.5, 1.0, 0.5),
        (0.5, -1.0, 0.5),
        (1.0 - 0.5 * e, 1.0, 1.0),
        (1.0 + 2.0 * e, -1.0, 1.0),
    ] {
        assert_eq!(onto_line(x, rate, &knots, 0.0), want, "{x:e} at {rate:e}");
    }
    let (f, at) = knot_on_way(0.5, 1.5, 1.0, &knots, 0.0).unwrap().unwrap();
    assert!(at == 1.0 && (f - 0.5).abs() <= 1e-9, "{f} {at}");
}

/// Nor where the parameter is on a line itself, beside the long span: at 2, or a hair past it, it
/// stays there moving back, and meets the line at 1 half its way back to 0. So at an end of the
/// knots, 0 or 1e16 the other way round, moving in.
#[test]
fn a_distant_knot_does_not_move_a_parameter_off_the_line_it_is_on() {
    let e = f64::EPSILON;
    let up = [0.0, 1.0, 2.0, 1e16];
    let down = [-1e16, -2.0, -1.0, 0.0];
    for (knots, sign) in [(&up, 1.0), (&down, -1.0)] {
        for (x, rate, want) in [
            (2.0, -1.0, 2.0),
            (2.0, 1.0, 2.0),
            (2.0 + 2.0 * e, -1.0, 2.0),
            (2.5, -1.0, 2.5),
            (1.0, -1.0, 1.0),
            (1.0, 1.0, 1.0),
            (0.0, 1.0, 0.0),
        ] {
            let got = onto_line(sign * x, sign * rate, knots, 0.0);
            assert_eq!(got, sign * want, "{x:e} at {rate:e}, {sign}");
        }
        for (from, to, line) in [(2.0, 0.0, 1.0), (0.0, 2.0, 1.0)] {
            let (f, at) = knot_on_way(sign * from, sign * to, 1.0, knots, 0.0)
                .unwrap()
                .unwrap();
            assert!(at == sign * line && f == 0.5, "{from} to {to}: {f} {at}");
        }
    }
}

/// The line a step starts on, or a rounding off, is not on its way, so a step along it is not
/// cut there: from 2 roundings past 1 to 2 before it, the way's middle was a crossing. A line
/// more than a rounding off is met however small a part of the way off it lies: 1e-12 of a step.
#[test]
fn a_line_a_step_starts_on_is_not_on_its_way() {
    let e = f64::EPSILON;
    let knots = [0.0, 1.0, 2.0];
    let way = |x0: f64, x1: f64| knot_on_way(x0, x1, 1.0, &knots, 0.0).unwrap();
    assert_eq!(way(1.0 + 2.0 * e, 1.0 - 2.0 * e), None);
    assert_eq!(way(1.0, 1.5), None);
    assert_eq!(way(1.0 + 2.0 * e, -1.0).map(|(_, at)| at), Some(0.0));
    let (f, at) = way(0.5 - 1e-12, 1.5).unwrap();
    assert!(at == 1.0 && (f - 0.5).abs() <= 1e-9, "{f}");
    let (f, at) = way(1.0 - 1e-12, 2.0).unwrap();
    assert!(at == 1.0 && f > 0.0 && f <= 2e-12, "{f:e}");
}

/// Where a step meets a line is looked for within the length given, whatever the state says of
/// its rate. A state 1 short of the line at 0 closing on it evenly, there at 0.3, that reports a
/// rate of 1e-18 (or none, or away) is found there, no length past the step's 0.5 tried; one that
/// reports its true rate in one correction. One that comes within 0.1 of a line past the step's
/// end and turns back does not meet it.
#[test]
fn a_step_meets_a_line_within_its_own_length() {
    let line = Line {
        axis: 1,
        from: -1.0,
        at: 0.0,
        same: 1e-15,
    };
    for rate in [1.0 / 0.3, 1e-18, 0.0, -1.0, f64::NAN] {
        let tried = std::cell::RefCell::new(Vec::new());
        let step = |cut: f64| -> Result<Option<[f64; 4]>> {
            tried.borrow_mut().push(cut);
            Ok(Some([7.0, cut / 0.3 - 1.0, 0.0, rate]))
        };
        let (cut, end) = meets(step, line, 0.1, 0.5, false).unwrap().unwrap();
        assert!((cut - 0.3).abs() <= 1e-15, "{rate}: {cut}");
        assert!(end[1].abs() <= 1e-15, "{rate}: {end:?}");
        let tried = tried.into_inner();
        assert!(tried.iter().all(|c| (0.0..=0.5).contains(c)), "{tried:?}");
        if rate > 1.0 {
            assert!(tried.len() <= 3, "{tried:?}");
        }
    }
    // -0.1 - (cut - 1.2)^2: nearest at 1.2, still 0.1 short
    let turns = |cut: f64| -> Result<Option<[f64; 4]>> {
        let to = cut - 1.2;
        Ok(Some([7.0, -0.1 - to * to, 0.0, -2.0 * to]))
    };
    assert!(meets(turns, line, 1.1, 1.5, true).unwrap().is_none());
    // a stage out of the box on the way: not met either
    assert!(meets(|_| Ok(None), line, 1.1, 1.5, true).unwrap().is_none());
}

/// A fit whose middles agree with the truth is not done while its quarter points do not: the truth
/// `(t, 0.001 sin 32 pi t, 0)` on [0, 1]. Through 17 stations (every 1/16) the fit is the straight
/// line, and the middles (odd 32nds) lie on it too, as the sine is zero at every 32nd; the quarter
/// points (odd 64ths) are 0.001 off it, 100 tolerances. Read at the middles it is done; read at the
/// quarter points too it gets stations until both are within the tolerance, and so is every point
/// between.
#[test]
fn a_fit_right_only_at_its_middles_gets_more_stations() {
    let k = Kernel::default();
    let unit = Extent1d::from_raw(0.0, 1.0);
    let at = |t: f64| Point3::new(t, 0.001 * det::sin(32.0 * std::f64::consts::PI * t), 0.0);
    let stations = |count: usize| -> Result<(Vec<f64>, Vec<Point3>)> {
        let params = station_params(&unit, count);
        let points = params.iter().map(|&t| at(t)).collect();
        Ok((params, points))
    };
    let first = station_params(&unit, FIRST_STATIONS);
    let quarter = first[0] + 0.25 * (first[1] - first[0]);
    assert!((at(quarter).y - 0.001).abs() <= 1e-12);
    assert!(at(0.5 * (first[0] + first[1])).y.abs() <= 1e-12);
    let out = fitted(&k, stations, |t| Ok(at(t)), Read::Middles, 1e-5).unwrap();
    assert!(
        out.stations == FIRST_STATIONS && out.worst <= 1e-12,
        "{out:?}"
    );
    let out = fitted(&k, stations, |t| Ok(at(t)), Read::Quarters, 1e-5).unwrap();
    assert!(out.stations > FIRST_STATIONS && out.stations < MAX_STATIONS);
    assert!(out.worst <= 1e-5, "{out:?}");
    for i in 0..=1000 {
        let t = f64::from(i) / 1000.0;
        let off = out.curve.evaluate_point(&k, t).unwrap().distance(at(t));
        assert!(off <= 2e-5, "{t}: {off}");
    }
}

/// Stations put only where a fit is off hold an offset that is smooth but at one point, where 129
/// even stations do not: `y = 10 (t - 1/3)²` past t = 1/3 and 0 before it (its second derivative
/// jumps), and `y = 0.01 (t - 1/3)` past it (it turns by a hundredth), x = t. No even station falls
/// on 1/3. The spline is off there by a part of the jump times the spacing squared, or of the turn
/// times the spacing: 2.6e-5 and 7.9e-6 against 1e-6. Each halving of the span or two still off quarters the
/// one and halves the other, so ten more stations or so do for both; even ones would take 1025.
#[test]
fn stations_where_a_fit_is_off_hold_a_bend_that_even_ones_miss() {
    let k = Kernel::default();
    let even = station_params(&Extent1d::from_raw(0.0, 1.0), 129);
    let past = |t: f64| (t - 1.0 / 3.0).max(0.0);
    let bends = |t: f64| (10.0 * past(t) * past(t), 20.0 * past(t));
    let turns = |t: f64| (0.01 * past(t), if past(t) > 0.0 { 0.01 } else { 0.0 });
    let shapes: [&dyn Fn(f64) -> (f64, f64); 2] = [&bends, &turns];
    for (i, y) in shapes.into_iter().enumerate() {
        let at = |t: f64| -> Result<Station> {
            let (end, along) = (Point3::new(t, y(t).0, 0.0), Vec3::new(1.0, y(t).1, 0.0));
            Ok(Station { t, end, along })
        };
        let out = closer_where_off(&k, &even, at, 1e-6).unwrap();
        assert!(out.worst <= 1e-6, "{i}: {out:?}");
        assert!((130..=150).contains(&out.stations), "{i}: {}", out.stations);
        for j in 0..=10_000 {
            let t = f64::from(j) / 10_000.0;
            let p = out.curve.evaluate_point(&k, t).unwrap();
            let off = p.distance(at(t).unwrap().end);
            assert!(off <= 2e-6, "{i} at {t}: {off}");
        }
    }
}

/// They do not get an offset through that jumps, by 0.001 at t = 1/3: the halving ends, the worst
/// is still far past the tolerance and says so, for the caller to refuse. Nor one that folds
/// between two even stations: `x = t - 0.006 s / (1 + s²)`, `s = (t - 1/3) / 0.002`, runs back
/// within 0.0013 of 1/3 (`dx/dt = -2` there), a sixth of the spacing, 1/128. The even stations
/// go forward all the way (each step at least 0.0029); those put between them show the fold.
#[test]
fn stations_where_a_fit_is_off_do_not_hide_a_jump_or_a_fold() {
    let k = Kernel::default();
    let even = station_params(&Extent1d::from_raw(0.0, 1.0), 129);
    let along = Vec3::new(1.0, 0.0, 0.0);
    let jumps = |t: f64| -> Result<Station> {
        let y = if t > 1.0 / 3.0 { 0.001 } else { 0.0 };
        let end = Point3::new(t, y, 0.0);
        Ok(Station { t, end, along })
    };
    let out = closer_where_off(&k, &even, jumps, 1e-6).unwrap();
    assert!(out.worst > 1e-4, "{}", out.worst);
    assert!(out.stations < MOST_STATIONS, "{}", out.stations);
    let folds = |t: f64| -> Result<Station> {
        let s = (t - 1.0 / 3.0) / 0.002;
        let end = Point3::new(t - 0.006 * s / (1.0 + s * s), 0.0, 0.0);
        Ok(Station { t, end, along })
    };
    let ends: Vec<f64> = even.iter().map(|&t| folds(t).unwrap().end.x).collect();
    assert!(ends.windows(2).all(|w| w[1] - w[0] > 0.0029), "{ends:?}");
    let out = closer_where_off(&k, &even, folds, 1e-6);
    assert!(
        matches!(out, Err(GeodesicError::Overrun(Overrun::Folds))),
        "{out:?}"
    );
}

/// On the cylinder of radius 5 the arc of radius 2 about (5, 0, 5) from straight down to round
/// the cylinder (+y) is the quarter of the unrolled circle: at the angle `t` turned, 2 sin t
/// round the wall and 2 cos t down, so `(5 cos(2 sin t / 5), 5 sin(2 sin t / 5), 5 - 2 cos t)`.
#[test]
fn an_arc_about_a_point_on_a_cylinder_is_the_unrolled_circle() {
    let mut k = Kernel::default();
    let (s, dom) = wall(&mut k);
    let g = geodesic_arc(
        &k,
        &s,
        &dom,
        Vec3::new(5.0, 0.0, 5.0),
        Vec3::new(0.0, 0.0, -1.0),
        Vec3::new(0.0, 1.0, 0.0),
        2.0,
        1e-7,
        KnotLines::Met,
    )
    .unwrap();
    assert!(g.worst <= 1e-7, "{}", g.worst);
    let half_pi = std::f64::consts::FRAC_PI_2;
    let ivl = g.curve.natural_interval();
    assert!(
        ivl.min().abs() <= 1e-12 && (ivl.max() - half_pi).abs() <= 1e-12,
        "{ivl:?}"
    );
    for i in 0..=64 {
        let t = half_pi * f64::from(i) / 64.0;
        let p = g.curve.evaluate_point(&k, t).unwrap();
        let round = 2.0 * det::sin(t) / 5.0;
        let want = Vec3::new(
            5.0 * det::cos(round),
            5.0 * det::sin(round),
            5.0 - 2.0 * det::cos(t),
        );
        assert!(p.distance(want) <= 1e-6, "{t}: {p:?} vs {want:?}");
    }
}

/// On the sphere of radius 10 the arc of radius 3 about (10, 0, 0) lies on the small circle 0.3
/// rad round that point (geodesics are great circles): every point 10 from the centre and
/// `10 cos 0.3` along the x axis. From north (+z) to +y the short way is the quarter.
#[test]
fn an_arc_about_a_point_on_a_sphere_is_the_small_circle() {
    let mut k = Kernel::default();
    let b = create_sphere(&mut k, Point3::ZERO, 10.0).unwrap();
    let (s, dom) = face_of(&b, |_, _| true);
    let g = geodesic_arc(
        &k,
        &s,
        &dom,
        Vec3::new(10.0, 0.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
        Vec3::new(0.0, 1.0, 0.0),
        3.0,
        1e-7,
        KnotLines::Met,
    )
    .unwrap();
    let x = 10.0 * det::cos(0.3_f64);
    for p in along(&k, &g.curve) {
        assert!((p.x - x).abs() <= 1e-6, "{p:?}: x {x}");
        assert!((p.length() - 10.0).abs() <= 1e-6, "{p:?}");
        assert!(
            p.y >= -1e-9 && p.z >= -1e-9,
            "the quarter between +z and +y: {p:?}"
        );
    }
    let ends = [
        g.curve.natural_interval().min(),
        g.curve.natural_interval().max(),
    ]
    .map(|t| g.curve.evaluate_point(&k, t).unwrap());
    let (r, h) = (10.0 * det::sin(0.3_f64), x);
    assert!(
        ends[0].distance(Vec3::new(h, 0.0, r)) <= 1e-6,
        "{:?}",
        ends[0]
    );
    assert!(
        ends[1].distance(Vec3::new(h, r, 0.0)) <= 1e-6,
        "{:?}",
        ends[1]
    );
}

/// Round the cylinder of radius 5 the curve that keeps 30 degrees to the circles round it from
/// (5, 0, 1) up to z = 9 is the helix its geodesic is, on the length run, 8 / sin 30 = 16, across the seam: 8 / tan
/// 30 round, 2.771 rad. One that runs down, or along the circle, does not come to z = 9, and one up past
/// the wall's top (z = 10) leaves it.
#[test]
fn a_curve_at_a_constant_angle_round_a_cylinder_is_the_helix() {
    use crate::kernel::CancelToken;
    let mut k = Kernel::default();
    let (s, dom) = wall(&mut k);
    let at = |z: f64| {
        let foot = s
            .drop_point::<NoObject>(
                &k,
                Vec3::new(0.0, 5.0, z),
                &dom,
                &DropPointOptions::default(),
            )
            .unwrap();
        assert!(foot.success);
        foot.result_uv
    };
    let (low, high) = (at(1.0), at(9.0));
    let on_u = (high.x - low.x).abs() > (high.y - low.y).abs();
    let (across, low, high) = if on_u {
        (SurfParamType::U, low.x, high.x)
    } else {
        (SurfParamType::V, low.y, high.y)
    };
    let shoot = Shoot::new(&k, &s, &dom, None, 1.0, Side::Left, 1e-7).unwrap();
    let from = Vec3::new(5.0, 0.0, 1.0);
    let run =
        |direction: Vec3, to: f64| at_constant_angle(&shoot, from, direction, across, to, 1e-7);
    let a = std::f64::consts::FRAC_PI_6;
    let (ca, sa) = (det::cos(a), det::sin(a));
    let g = run(Vec3::new(0.0, ca, sa), high).unwrap();
    assert!(g.worst <= 1e-7, "{}", g.worst);
    let long = g.curve.natural_interval().length();
    assert!((long - 16.0).abs() <= 1e-7, "{long}");
    for (i, p) in along(&k, &g.curve).into_iter().enumerate() {
        let up = 8.0 * i as f64 / 200.0;
        let th = up * ca / sa / 5.0;
        let want = Vec3::new(5.0 * det::cos(th), 5.0 * det::sin(th), 1.0 + up);
        assert!(p.distance(want) <= 1e-6, "{up}: {p:?} vs {want:?}");
    }
    assert!(run(Vec3::new(0.0, ca, -sa), high).is_err());
    assert!(run(Vec3::new(0.0, 1.0, 0.0), high).is_err());
    // it is asked at every step whether to stop: the first two marches alone take one step and two to
    // each station
    let mut asked = Kernel::default();
    let count = CancelToken::after_polls(u64::MAX);
    asked.set_cancel_token(count.clone());
    let up = Vec3::new(0.0, ca, sa);
    let on = |k: &Kernel| {
        let shoot = Shoot::new(k, &s, &dom, None, 1.0, Side::Left, 1e-7).unwrap();
        at_constant_angle(&shoot, from, up, across, high, 1e-7)
    };
    on(&asked).unwrap();
    let polls = count.polls().unwrap();
    assert!(polls >= 3 * FIRST_STATIONS as u64, "{polls}");
    asked.set_cancel_token(CancelToken::with_fuel(polls - 1));
    assert!(matches!(
        on(&asked),
        Err(GeodesicError::Kernel(SolidError::OutOfFuel { .. }))
    ));
    // one cancelled half way through says so
    asked.set_cancel_token(CancelToken::after_polls(polls / 2));
    assert!(matches!(
        on(&asked),
        Err(GeodesicError::Kernel(SolidError::Cancelled { .. }))
    ));
    let past = high + 0.5 * (high - low);
    assert!(matches!(
        run(Vec3::new(0.0, ca, sa), past),
        Err(GeodesicError::Overrun(Overrun::Leaves))
    ));
}

/// On a flat sheet whose lines along one parameter are parallel and straight ([`flat_sheet`]) the
/// curve that keeps its angle to them is the straight line, across a knot line of the other parameter
/// of each multiplicity, plain and weighted, that parameter across u and across v, up and down. It
/// runs at an even speed however uneven the parameters are, so the first stations are enough.
#[test]
fn a_curve_at_a_constant_angle_crosses_a_knot_line_straight() {
    let k = Kernel::default();
    for times in 1..=3 {
        for (weighted, turned) in [(false, false), (false, true), (true, false), (true, true)] {
            let s = flat_sheet(times, weighted, turned);
            let dom = s.natural_uv_domain_with_nurb(&k).unwrap();
            let shoot = Shoot::new(&k, &s, &dom, None, 1.0, Side::Left, 1e-7).unwrap();
            for up in [1.0, -1.0] {
                let on = |along: f64, other: f64| {
                    if turned {
                        Point2::new(other, along)
                    } else {
                        Point2::new(along, other)
                    }
                };
                let from = shoot.derivs(on(0.1, 1.0 - 0.2 * up), (0.0, 0.0)).unwrap().p;
                let w = Vec3::new(det::cos(0.3_f64), up * det::sin(0.3_f64), 0.0);
                let across = if turned {
                    SurfParamType::V
                } else {
                    SurfParamType::U
                };
                let g = at_constant_angle(&shoot, from, w, across, 0.6, 1e-7).unwrap();
                let what = format!("{times} times, weighted {weighted}, turned {turned}, up {up}");
                assert!(g.worst <= 1e-7, "{what}: {}", g.worst);
                assert_eq!(g.stations, FIRST_STATIONS, "{what}");
                let long = g.curve.natural_interval().length();
                let points = along(&k, &g.curve);
                for (i, p) in points.iter().enumerate() {
                    let off = p.distance(from + w * (long * i as f64 / 200.0));
                    assert!(off <= 1e-6, "{what}: {off:e} off at {p:?}");
                }
                let knot = shoot.derivs(on(0.6, 1.0), (0.0, 0.0)).unwrap().p;
                let end = points[points.len() - 1];
                assert!(
                    (end.y - knot.y) * up > 1.0,
                    "{what}: ends at {end:?}, short of {knot:?}"
                );
            }
        }
    }
}

/// Directions the same or opposite have no short way round; a radius or tolerance that is not
/// positive is refused.
#[test]
fn an_arc_with_no_short_way_round_or_bad_inputs_is_refused() {
    let mut k = Kernel::default();
    let (s, dom) = wall(&mut k);
    let c = Vec3::new(5.0, 0.0, 5.0);
    let (down, up) = (Vec3::new(0.0, 0.0, -1.0), Vec3::new(0.0, 0.0, 1.0));
    let round = Vec3::new(0.0, 1.0, 0.0);
    assert!(geodesic_arc(&k, &s, &dom, c, down, down, 2.0, 1e-7, KnotLines::Met).is_err());
    assert!(geodesic_arc(&k, &s, &dom, c, down, up, 2.0, 1e-7, KnotLines::Met).is_err());
    assert!(geodesic_arc(&k, &s, &dom, c, down, round, 0.0, 1e-7, KnotLines::Met).is_err());
    assert!(geodesic_arc(&k, &s, &dom, c, down, round, 2.0, f64::NAN, KnotLines::Met).is_err());
    // the normal: no part along the surface
    assert!(geodesic_arc(
        &k,
        &s,
        &dom,
        c,
        Vec3::new(1.0, 0.0, 0.0),
        round,
        2.0,
        1e-7,
        KnotLines::Met
    )
    .is_err());
}
