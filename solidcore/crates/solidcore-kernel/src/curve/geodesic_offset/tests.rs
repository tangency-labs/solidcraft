//! Geodesic offsets against closed forms: a line on a plane (a parallel line), a circle round a
//! cylinder (the circles above and below it), the equator of a sphere (the latitudes `d / R`
//! from it); the parameter box left; the inputs refused. One geodesic from a point (a helix, a ruling
//! stopped at the box, one along its side) and one station's end with its carried tangent; an
//! offset whose ends lie on the box's sides.

use super::*;
use crate::math::det;
use crate::math::Vec3;
use crate::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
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

/// A line running on into an arc in one spline, on a plane: the line's offset is as long as the
/// line and the arc's shorter than the arc, so the offset's own speed jumps where they meet. It
/// is fitted apart either side of there, to one direction (#41333).
#[test]
fn a_line_running_on_into_an_arc_offsets_to_the_parallel_line_and_arc() {
    let mut k = Kernel::default();
    let b = create_plane(&mut k, Point3::ZERO, 40.0, 40.0).unwrap();
    let (s, dom) = face_of(&b, |_, _| true);
    // along y = 10 to (15, 10), then the quarter about (15, 20) to (25, 20)
    let source = Curve::from(
        BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 2,
            control_points: &[
                Vec3::new(5.0, 10.0, 0.0),
                Vec3::new(10.0, 10.0, 0.0),
                Vec3::new(15.0, 10.0, 0.0),
                Vec3::new(25.0, 10.0, 0.0),
                Vec3::new(25.0, 20.0, 0.0),
            ],
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &[3, 2, 3],
            knots: &[0.0, 0.7, 2.0],
            knot_type: KnotType::Unspecified,
            weights: Some(&[1.0, 1.0, 1.0, std::f64::consts::FRAC_1_SQRT_2, 1.0]),
            trim: None,
        })
        .unwrap(),
    );
    let ivl = source.natural_interval();
    let tol = 1e-6;
    for (side, radius) in [(Side::Left, 7.0), (Side::Right, 13.0)] {
        let o = geodesic_offset(&k, &s, &dom, &source, &ivl, 3.0, side, tol).unwrap();
        assert!(o.worst <= tol, "{side:?}: {}", o.worst);
        assert!(geodesic_offset_between(&k, &s, &dom, &source, &o, 3.0, side, tol).unwrap() <= tol);
        for p in along(&k, &o.curve) {
            let off = if p.x < 15.0 {
                p.y - (20.0 - radius)
            } else {
                det::hypot(p.x - 15.0, p.y - 20.0) - radius
            };
            assert!(off.abs() <= tol, "{side:?}: {off} at {p:?}");
        }
        // one direction where they meet
        let at = |from_left| {
            let d = o.curve.evaluate(&k, 0.7, 1, from_left, false).unwrap();
            d[1].unitize().unwrap()
        };
        assert!(at(true).distance(at(false)) <= 1e-9);
    }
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
            geodesic_offset(&k, &s, &dom, &circle, &ivl, 3.0, *side, 1e-5).is_ok_and(|o| {
                along(&k, &o.curve)
                    .iter()
                    .all(|p| (det::hypot(p.x - 10.0, p.y - 5.0) - 1.0).abs() < 1e-4)
            })
        })
        .expect("one side runs inward");
    let e = geodesic_offset(&k, &s, &dom, &circle, &ivl, 6.0, inward, 1e-5).unwrap_err();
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
        .map(|side| geodesic_offset(&k, &s, &dom, &helix, &ivl, d, side, 1e-5))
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
        .map(|side| geodesic_offset(&k, &s, &dom, &helix, &ivl, 0.2 * 5f64.sqrt(), side, 1e-5))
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
    let o = geodesic_offset(&k, &s, &dom, &up, &ivl, 2.0, Side::Left, 1e-5).unwrap();
    for p in along(&k, &o.curve) {
        let turn = (det::atan2(p.y, p.x) - std::f64::consts::FRAC_PI_2).abs();
        assert!(
            (det::hypot(p.x, p.y) - 5.0).abs() <= 1e-5 && (turn - 0.4).abs() <= 1e-5,
            "{p:?}"
        );
    }
    let e = geodesic_offset(&k, &s, &dom, &up, &ivl, 1e20, Side::Left, 1e-5).unwrap_err();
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
                tol
            ),
            Err(GeodesicError::Kernel(SolidError::InvalidInput { .. }))
        ));
    }
    let point = Extent1d::from_value(0.5);
    assert!(matches!(
        geodesic_offset(&k, &s, &dom, &line, &point, 1.0, Side::Left, 1e-6),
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
    )
    .unwrap();
    let ivl = up.curve.natural_interval();
    assert!((ivl.max() - 9.0).abs() <= 1e-6, "{ivl:?}");
    let end = up.curve.evaluate_point(&k, ivl.max()).unwrap();
    assert!(end.distance(Vec3::new(5.0, 0.0, 10.0)) <= 1e-6, "{end:?}");
}

/// Round the cylinder of radius 5 from ten degrees before its seam, ten past it, and on it: the
/// geodesic along its circle, 20 long (4 radians), meets the seam and, a period on, the lines
/// between its quarters. A step that starts on one of them reads the quarter it runs into, so the
/// steps' doubling settles; reading the one behind, it is first order there and does not.
#[test]
fn a_geodesic_along_a_circle_settles_past_the_seam_and_the_quarters_beyond_it() {
    let mut k = Kernel::default();
    let (s, dom) = wall(&mut k);
    for (from, way) in [(350.0, 1.0), (10.0, -1.0), (0.0, 1.0), (0.0, -1.0)] {
        let from = f64::to_radians(from);
        let at = |th: f64| Vec3::new(5.0 * det::cos(th), 5.0 * det::sin(th), 5.0);
        let along = Vec3::new(-det::sin(from), det::cos(from), 0.0) * way;
        let g = geodesic_from(&k, &s, &dom, at(from), along, 20.0, 1e-6)
            .unwrap_or_else(|e| panic!("{from} {way}: {e:?}"));
        assert!(g.worst <= 1e-6, "{from} {way}: {}", g.worst);
        for i in 0..=32 {
            let long = 20.0 * f64::from(i) / 32.0;
            let p = g.curve.evaluate_point(&k, long).unwrap();
            let want = at(from + way * long / 5.0);
            assert!(p.distance(want) <= 2e-6, "{from} {way} {long}: {p:?}");
        }
    }
}

/// Along the circles of a cylinder, `past` over its seam or short of it, either way, at 1/100, 1 and
/// 100 times its size: the ends lie on the circle where the length says. 2.6e-5
/// past the seam is nearer than the box's tolerance (1e-4), where the end was read on the seam: that
/// far off, at every step count.
#[test]
fn a_geodesic_ends_past_the_seam_however_little() {
    use crate::geom::axis2_placement::Axis2Placement;
    let k = Kernel::default();
    for r in [0.1, 10.0, 1000.0] {
        // (a start is dropped on the surface to a billionth of its size)
        let near = 2e-7_f64.max(1e-9 * r);
        let frame = Axis2Placement::new(Vec3::ZERO, Vec3::X, Vec3::Y);
        let cone = crate::surface::cone::Cone::create_canonical(&k, &frame, r, r, r, false, false)
            .unwrap();
        let s = Surface::from(cone);
        let dom = s.natural_uv_domain_with_nurb(&k).unwrap();
        let at = |x: f64| Vec3::new(r * det::cos(x / r), r * det::sin(x / r), 0.5 * r);
        let long = 0.7 * r;
        for past in [2.6e-5, 1e-6, 9e-5, 1.1e-4, -2.6e-5] {
            for way in [1.0, -1.0] {
                // from `long - past` before the seam, square to the ruling there
                let x = way * (past - long);
                let ruling = through(5, |t| {
                    let p = at(x);
                    Vec3::new(p.x, p.y, r * (0.25 + 0.5 * t))
                });
                let side = if way > 0.0 { Side::Right } else { Side::Left };
                let ivl = ruling.natural_interval();
                let mid = ivl.evaluate(0.5);
                let (p, _) = geodesic_end(&k, &s, &dom, &ruling, mid, long, side, 1e-7).unwrap();
                let want = at(way * past);
                assert!(
                    p.distance(want) <= near,
                    "{r} {past} {way}: {p:?} not {want:?}"
                );
                let from = at(x);
                let along = Vec3::new(-from.y, from.x, 0.0) * way;
                let g = geodesic_from(&k, &s, &dom, from, along, long, 1e-7).unwrap();
                let end = g.curve.evaluate_point(&k, long).unwrap();
                assert!(
                    end.distance(want) <= near,
                    "{r} {past} {way}: {end:?} not {want:?}"
                );
            }
        }
    }
}

/// The tube `h` high from z = 0 over the ellipse of half axes `a` (x, the seam's) and `b`, a
/// rational B-spline: the unit circle's points and knots stretched along x and y.
fn elliptical_tube(a: f64, b: f64, h: f64) -> Surface {
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::math::CPoint;
    let circle = crate::primitive::api_curves::create_arc(Vec3::ZERO, 1.0, 0.0, 360.0).unwrap();
    let (knots, counts) = circle.knots(None).unwrap();
    let knots: Vec<f64> = knots
        .iter()
        .zip(&counts)
        .flat_map(|(x, m)| (0..*m).map(|_| *x))
        .collect();
    let points = circle.control_points().unwrap();
    let net: Vec<Vec<CPoint>> = points
        .iter()
        .map(|p| {
            [0.0, h]
                .map(|z| CPoint::new(p.x * a, p.y * b, z * p.w, p.w))
                .to_vec()
        })
        .collect();
    let (n, m) = (net.len() - 1, knots.len() - 1);
    let up = [0.0, 0.0, 1.0, 1.0];
    Surface::from(BSplineSurface::from_data(n, 1, 2, 1, m, 3, &net, &knots, &up).unwrap())
}

/// The same on tubes over an ellipse, where the box's tolerance (1e-4 of the parameter) is a length
/// that grows with the tube: half axes 12 (the seam's) and 8, the end 0.001 past the seam, and 1200
/// and 800, 0.1 past. The end lies on the ellipse as far past the seam as the length says (the arc
/// there is its own height to a hundred-millionth of it).
#[test]
fn a_geodesic_on_an_elliptical_tube_ends_past_the_seam_however_little() {
    let k = Kernel::default();
    for (a, b, past) in [(12.0, 8.0, 1e-3), (12.0, 8.0, 5e-5), (1200.0, 800.0, 0.1)] {
        let s = elliptical_tube(a, b, b);
        let dom = s.natural_uv_domain_with_nurb(&k).unwrap();
        // from 20 degrees before the seam: the length to it by Simpson's rule on 2000 parts
        let h = f64::to_radians(20.0) / 2000.0;
        let speed = |i: u32| {
            let th = h * f64::from(i);
            det::hypot(a * det::sin(th), b * det::cos(th))
        };
        let to_seam: f64 = (0..1000)
            .map(|i| speed(2 * i) + 4.0 * speed(2 * i + 1) + speed(2 * i + 2))
            .sum::<f64>()
            * h
            / 3.0;
        for way in [1.0, -1.0] {
            let th = f64::to_radians(20.0);
            let from = Vec3::new(a * det::cos(th), -way * b * det::sin(th), 0.5 * b);
            let along = Vec3::new(a * det::sin(th), way * b * det::cos(th), 0.0);
            let long = to_seam + past;
            let g = geodesic_from(&k, &s, &dom, from, along, long, 1e-6)
                .unwrap_or_else(|e| panic!("{a} {past} {way}: {e:?}"));
            let end = g.curve.evaluate_point(&k, long).unwrap();
            let y = past / b;
            let want = Vec3::new(a * (1.0 - y * y).sqrt(), way * past, 0.5 * b);
            assert!(
                end.distance(want) <= 5e-6,
                "{a} {past} {way}: {end:?} not {want:?}"
            );
        }
    }
}

/// A geodesic that meets a side a fifth of its radius on, asked 80 radii long: on the wall of
/// radius `r` and height `r`, a fifth below the top, up at 45 degrees, it is `0.2 sqrt 2 r` long.
/// Straight along the circle it meets no side and runs all it is asked, 3 radii. The same wall as a
/// rational B-spline, whose parameter does not run evenly round it, 1000 in radius. (Asked 80 radii
/// the first steps are longer than the part it runs, which every count then runs in one: two agree
/// at once. For one they settle on too slowly see
/// [`a_geodesic_too_short_for_its_steps_is_run_again_over_its_own_length`].)
#[test]
fn a_geodesic_that_soon_meets_a_side_settles_whatever_it_is_asked() {
    use crate::geom::axis2_placement::Axis2Placement;
    let k = Kernel::default();
    let cone = |r: f64| {
        let frame = Axis2Placement::new(Vec3::ZERO, Vec3::X, Vec3::Y);
        let cone = crate::surface::cone::Cone::create_canonical(&k, &frame, r, r, r, false, false);
        Surface::from(cone.unwrap())
    };
    let up = (0.8, 1.0, 80.0, 0.2 * 2f64.sqrt());
    let down = (0.2, -1.0, 80.0, 0.2 * 2f64.sqrt());
    let round = (0.5, 0.0, 3.0, 3.0);
    let spline = elliptical_tube(1000.0, 1000.0, 1000.0);
    for (r, s, ways) in [
        (0.1, cone(0.1), &[up, round][..]),
        (10.0, cone(10.0), &[up, down, round][..]),
        (1000.0, cone(1000.0), &[up, round][..]),
        (1000.0, spline, &[up][..]),
    ] {
        // (a start is dropped on the surface to a billionth of its size)
        let near = 2e-7_f64.max(1e-9 * r);
        let dom = s.natural_uv_domain_with_nurb(&k).unwrap();
        let at = |th: f64, z: f64| Vec3::new(r * det::cos(th), r * det::sin(th), z * r);
        for &(z, up, asked, runs) in ways {
            let from = 0.3;
            let along = Vec3::new(-det::sin(from), det::cos(from), up);
            let g = geodesic_from(&k, &s, &dom, at(from, z), along, asked * r, 1e-7)
                .unwrap_or_else(|e| panic!("{r} {z}: {e:?}"));
            let ran = g.curve.natural_interval().max();
            assert!((ran - runs * r).abs() <= near, "{r} {z}: {ran}");
            // (at 45 degrees as far round as up)
            let round = if up == 0.0 { runs } else { runs / 2f64.sqrt() };
            let want = at(from + round, z + round * up);
            let end = g.curve.evaluate_point(&k, ran).unwrap();
            assert!(end.distance(want) <= near, "{r} {z}: {end:?} not {want:?}");
        }
    }
}

/// On the wall of radius and height 10000 as a rational B-spline, from a fifth up it at 45 degrees,
/// asked 24 radii: it meets the top after `0.8 sqrt 2` of them. The most steps over all it is asked,
/// 4096, leave 193 to that part. The rule's error falls 16 times with each doubling, and by a model
/// of it the last two counts still end 1.4e-7 apart where 1e-8 is wanted: settled over the length
/// asked it is refused as not converged. Run again over twice the part, it settles.
#[test]
fn a_geodesic_too_short_for_its_steps_is_run_again_over_its_own_length() {
    let k = Kernel::default();
    let r = 1e4;
    let s = elliptical_tube(r, r, r);
    let dom = s.natural_uv_domain_with_nurb(&k).unwrap();
    let at = |th: f64, z: f64| Vec3::new(r * det::cos(th), r * det::sin(th), z * r);
    let along = Vec3::new(-det::sin(0.3), det::cos(0.3), 1.0);
    let g = geodesic_run(&k, &s, &dom, at(0.3, 0.2), along, 24.0 * r, 1e-7).unwrap();
    // (the start is dropped on the surface to a billionth of its size)
    let ran = g.curve.natural_interval().max();
    assert!((ran - 0.8 * 2f64.sqrt() * r).abs() <= 1e-9 * r, "{ran}");
    let end = g.curve.evaluate_point(&k, ran).unwrap();
    assert!(end.distance(at(1.1, 1.0)) <= 1e-9 * r, "{end:?}");
}

/// A copy of a knot is read at the knot itself, though taking the period off again gives another
/// number; a state a rounding short of a knot or of its copy starts on it, one farther off than
/// the margin of its step does not, nor one that does not move.
#[test]
fn a_knots_copy_is_read_at_the_knot() {
    let period = 20.0 * std::f64::consts::PI;
    let knots: Vec<f64> = (0..=4).map(|i| 0.25 * f64::from(i) * period).collect();
    let mut rounded = 0;
    for &kn in &knots {
        for turns in [-3.0, -2.0, -1.0, 1.0, 2.0, 3.0] {
            let copy = kn + turns * period;
            rounded += usize::from(copy - turns * period != kn);
            // a period's own start and end are one line
            let read = base_knot(copy, &knots, period);
            let off = (read - kn).abs();
            assert!(off == 0.0 || off == period, "{kn} {turns}: {read}");
            assert!(knot_at(copy * (1.0 - 1e-15), 0.1, &knots, period).is_some());
        }
    }
    assert!(rounded > 0);
    let kn = knots[1];
    assert_eq!(knot_at(kn, 0.0, &knots, period), Some(kn));
    assert_eq!(knot_at(kn - 1e-12, 0.1, &knots, 0.0), Some(kn));
    assert_eq!(knot_at(kn - 1e-9, 0.1, &knots, 0.0), None);
    assert_eq!(knot_at(kn - 1e-12, 0.0, &knots, 0.0), None);
    assert_eq!(knot_at(kn + period, 0.1, &knots, 0.0), None);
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
            let (p, carried) = geodesic_end(&k, &s, &dom, &round, t, 2.0, side, 1e-7).unwrap();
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
    let g = geodesic_from(&k, &s, &dom, from, Vec3::new(1.0, -0.01, 0.0), 1.0, 0.2)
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
    let out = geodesic_from(&k, &s, &dom, from, Vec3::new(1.0, -1.0, 0.0), 1.0, 0.2);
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

/// On a gently curved loft whose `u` and `v` tangents are not square at the corners (the sheet
/// of #36460: 40 mm square, `y = 0, 40` rising `(0,0)-(20,4)-(40,0)`, `y = 20` rising
/// `(0,1)-(20,5)-(40,1)`), the geodesics from the edge `y = 0` lean in `-x` into the `v < 0`
/// box-tolerance rim (`(-EFF_ZERO_DEG, 0)`). Probing single geodesic ends (`geodesic_end`) inside
/// that rim stays on the surface without reporting `Overrun::Folds`, while past the rim (`t = 0`)
/// it returns `Overrun::Leaves`, and `geodesic_offset` over the staying runs at 0.4 mm and 2.0 mm
/// stays within tolerance.
#[test]
fn a_gently_curved_loft_edge_offsets_across_its_staying_run() {
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::math::CPoint;
    let k = Kernel::default();
    let rows = [
        [
            (0.0, 0.0, 0.0),
            (20.0 / 3.0, 0.0, 2.0),
            (20.0, 0.0, 6.0),
            (100.0 / 3.0, 0.0, 2.0),
            (40.0, 0.0, 0.0),
        ],
        [
            (0.0, 20.0, 2.0),
            (20.0 / 3.0, 20.0, 4.0),
            (20.0, 20.0, 8.0),
            (100.0 / 3.0, 20.0, 4.0),
            (40.0, 20.0, 2.0),
        ],
        [
            (0.0, 40.0, 0.0),
            (20.0 / 3.0, 40.0, 2.0),
            (20.0, 40.0, 6.0),
            (100.0 / 3.0, 40.0, 2.0),
            (40.0, 40.0, 0.0),
        ],
    ];
    let pw: Vec<Vec<CPoint>> = rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|&(x, y, z)| CPoint::new(x, y, z, 1.0))
                .collect()
        })
        .collect();
    let u_knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let v_knots = [0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0];
    let s = Surface::from(
        BSplineSurface::from_data(2, 4, 2, 3, 5, 8, &pw, &u_knots, &v_knots).unwrap(),
    );
    let dom = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
    let edge = Curve::from(BSplineCurve::from_data(3, 4, 8, 3, &pw[0], &v_knots).unwrap());
    let ivl = edge.natural_interval();

    // At t = 0 the geodesic leaves the box past EFF_ZERO_DEG (`v_end ≈ -2.7e-4`).
    assert!(matches!(
        geodesic_offset(&k, &s, &dom, &edge, &ivl, 0.4, Side::Right, 1e-4),
        Err(GeodesicError::Overrun(Overrun::Leaves))
    ));
    assert!(matches!(
        geodesic_end(&k, &s, &dom, &edge, 0.0, 0.4, Side::Right, 0.4),
        Err(GeodesicError::Overrun(Overrun::Leaves))
    ));

    // Inside the `-EFF_ZERO_DEG < v_end < 0` rim (`t ≈ 0.000244`, `v_end ≈ -2.7e-5`), single
    // geodesic probes used to bisect the staying boundary stay on the surface cleanly.
    for t in [0.000_244_140_625, 0.000_245_140_625] {
        let (p, _) = geodesic_end(&k, &s, &dom, &edge, t, 0.4, Side::Right, 0.4)
            .unwrap_or_else(|e| panic!("rim end t={t} failed: {e:?}"));
        assert!(
            p.x.abs() <= 1e-2 && (p.y - 0.4).abs() <= 0.05,
            "t={t} p={p:?}"
        );
    }

    // At both 0.4 mm and 2.0 mm, the staying run offsets cleanly within tolerance.
    for (d, lo) in [(0.4, 0.0003), (2.0, 0.0015)] {
        let run = Extent1d::from_min_max(lo, 1.0 - lo);
        let off = geodesic_offset(&k, &s, &dom, &edge, &run, d, Side::Right, 1e-4)
            .unwrap_or_else(|e| panic!("d={d} failed: {e:?}"));
        assert!(off.worst <= 1e-4, "d={d} worst={}", off.worst);
        let mid = off.curve.evaluate_point(&k, 0.5).unwrap();
        assert!((mid.x - 20.0).abs() <= 1e-6, "d={d} mid={mid:?}");
        // At x = 20, the sheet slopes dz/dy = 0.1 at y = 0, so a geodesic of length `d` along
        // x = 20 reaches y ≈ d / sqrt(1.01) (slightly curved along the quadratic y-profile).
        assert!((mid.y - d).abs() <= 0.05 * d, "d={d} mid={mid:?}");
    }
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

/// The wall is radius 50, 90 degrees round and 38 high. Its notch's front coordinates are
/// (-30, 0), (-26, 2), (-27, 0). At the apex, dx travels dx/cos(a) round the cylinder,
/// a = asin(26/50). The radius-13 corner arc's last end is below z = 0, although much of the
/// arc is on the face. In developed coordinates every point is exactly 13 from the apex.
/// The mirrored notch and a radius-4 arc halfway up the wall exercise both directions and
/// a neighbouring arc whose entire support already fitted on the original wall.
#[test]
fn a_cylinders_corner_arc_is_fitted_on_its_support_before_the_face_cuts_it() {
    use crate::surface::cone::Cone;

    let k = Kernel::default();
    let mut cylinder = Cone::new_cylinder_bounded(
        Point3::ZERO,
        Vec3::X,
        Vec3::Y,
        50.0,
        45.0,
        135.0,
        38.0,
        false,
        false,
        false,
    );
    cylinder.make_nurb(&k).unwrap();
    let surface = Surface::from(cylinder);
    let domain = surface.natural_uv_domain_with_nurb(&k).unwrap();
    let a = det::asin(26.0 / 50.0);
    let (ca, sa) = (det::cos(a), det::sin(a));
    for mirror in [-1.0, 1.0] {
        let around = Vec3::new(mirror * ca, sa, 0.0);
        let radial = Vec3::new(-mirror * sa, ca, 0.0);
        let from = (-around * 2.0 + Vec3::Z * (4.0 / ca))
            .unitize()
            .unwrap_or_else(|e| panic!("mirror {mirror}, incoming normal: {e}"));
        let to = (around * 2.0 - Vec3::Z * (1.0 / ca))
            .unitize()
            .unwrap_or_else(|e| panic!("mirror {mirror}, outgoing normal: {e}"));
        let turn = det::acos(from.dot(to));
        let toward = (to - from * from.dot(to))
            .unitize()
            .unwrap_or_else(|e| panic!("mirror {mirror}, turn direction: {e}"));
        for (height, radius, leaves) in [(2.0, 13.0, true), (19.0, 4.0, false)] {
            let case = format!("mirror {mirror}, height {height}, radius {radius}");
            let center = radial * 50.0 + Vec3::Z * height;
            let arc = geodesic_arc(&k, &surface, &domain, center, from, to, radius, 1e-7)
                .unwrap_or_else(|e| panic!("{case}: {e}"));
            assert!(arc.worst <= 1e-7, "{case}: {}", arc.worst);
            for station in 0..=64 {
                let t = turn * f64::from(station) / 64.0;
                let direction = from * det::cos(t) + toward * det::sin(t);
                let angle = radius * direction.dot(around) / 50.0;
                let want = radial * (50.0 * det::cos(angle))
                    + around * (50.0 * det::sin(angle))
                    + Vec3::Z * (height + radius * direction.z);
                let got = arc
                    .curve
                    .evaluate_point(&k, t)
                    .unwrap_or_else(|e| panic!("{case}, station {station}: {e}"));
                assert!(
                    got.distance(want) <= 1e-6,
                    "{case}, station {station}: {got:?} vs {want:?}"
                );
            }
            if leaves {
                let end = arc
                    .curve
                    .evaluate_point(&k, turn)
                    .unwrap_or_else(|e| panic!("{case}, last station: {e}"));
                assert!(end.z < 0.0, "mirror {mirror}: {end:?}");
            }
        }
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

/// Directions the same or opposite have no short way round; a radius or tolerance that is not
/// positive is refused.
#[test]
fn an_arc_with_no_short_way_round_or_bad_inputs_is_refused() {
    let mut k = Kernel::default();
    let (s, dom) = wall(&mut k);
    let c = Vec3::new(5.0, 0.0, 5.0);
    let (down, up) = (Vec3::new(0.0, 0.0, -1.0), Vec3::new(0.0, 0.0, 1.0));
    let round = Vec3::new(0.0, 1.0, 0.0);
    assert!(geodesic_arc(&k, &s, &dom, c, down, down, 2.0, 1e-7).is_err());
    assert!(geodesic_arc(&k, &s, &dom, c, down, up, 2.0, 1e-7).is_err());
    assert!(geodesic_arc(&k, &s, &dom, c, down, round, 0.0, 1e-7).is_err());
    assert!(geodesic_arc(&k, &s, &dom, c, down, round, 2.0, f64::NAN).is_err());
    // the normal: no part along the surface
    assert!(geodesic_arc(&k, &s, &dom, c, Vec3::new(1.0, 0.0, 0.0), round, 2.0, 1e-7).is_err());
}

/// The helix of [`a_geodesic_from_a_point_is_the_helix_and_stops_at_the_box`] and the ruling that
/// stops at the wall's top, read off one integration at each count of stations: the same curves,
/// within the settling, and at most a quarter of the steps. (Each integration of 16 steps or more
/// polls once a step; the first 17 stations and the 16 middles between them are 32 of them that
/// each start again.)
#[test]
fn a_geodesic_read_off_one_integration_is_the_same_in_far_fewer_steps() {
    use crate::kernel::CancelToken;
    let mut k = Kernel::default();
    let (s, dom) = wall(&mut k);
    let a = std::f64::consts::FRAC_PI_6;
    let up = Vec3::new(0.0, 0.0, 1.0);
    let slant = Vec3::new(0.0, det::cos(a), det::sin(a));
    let from = Vec3::new(5.0, 0.0, 1.0);
    for (way, length, ran) in [(slant, 8.0, 8.0), (up, 20.0, 9.0)] {
        let polls = CancelToken::after_polls(u64::MAX);
        k.set_cancel_token(polls.clone());
        geodesic_from(&k, &s, &dom, from, way, length, 1e-7).unwrap();
        let apart = polls.polls().unwrap();
        let one = geodesic_run(&k, &s, &dom, from, way, length, 1e-7).unwrap();
        let together = polls.polls().unwrap() - apart;
        assert!(4 * together <= apart, "{together} steps, not {apart}");
        assert!(one.worst <= 1e-7, "{}", one.worst);
        let end = one.curve.natural_interval().max();
        assert!((end - ran).abs() <= 1e-6, "{end}");
        for i in 0..=64 {
            let at = end * f64::from(i) / 64.0;
            let th = at * way.y / 5.0;
            let want = Vec3::new(5.0 * det::cos(th), 5.0 * det::sin(th), 1.0 + at * way.z);
            let p = one.curve.evaluate_point(&k, at).unwrap();
            assert!(p.distance(want) <= 1e-6, "{at}: {p:?} vs {want:?}");
        }
    }
}
