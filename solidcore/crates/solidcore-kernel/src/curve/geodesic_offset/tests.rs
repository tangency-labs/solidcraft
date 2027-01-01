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
use crate::surface::extend::Continuity;
use crate::surface::side::BoxSide;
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

/// The surface of the cone of radius `15 - z / 2` about z, z from 0 to `h` (its apex at z = 30),
/// over `turn` degrees; as its B-spline form with `spline`.
fn cone(k: &Kernel, turn: f64, h: f64, spline: bool) -> (Surface, Extent2d) {
    cone_to(k, turn, (h, 15.0 - 0.5 * h), spline)
}

/// The cone of radius 15 at z = 0 and `top` at z = `h`, over `turn` degrees (its B-spline form with
/// `spline`), and its box.
fn cone_to(k: &Kernel, turn: f64, (h, top): (f64, f64), spline: bool) -> (Surface, Extent2d) {
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::surface::cone::Cone;
    let pl = Axis2Placement::new(Vec3::ZERO, Vec3::X, Vec3::Y);
    let mut c = Cone::create_canonical(k, &pl, 15.0, top, h, false, false).unwrap();
    c.adjust_step_uv_domain(k, &Extent2d::from_bounds(0.0, 0.0, turn, h))
        .unwrap();
    let mut s = Surface::from(c);
    if spline {
        s = Surface::from(
            crate::blend::fillet_section::station::as_b_spline(k, &s)
                .unwrap()
                .unwrap()
                .into_owned(),
        );
    }
    let dom = s.natural_uv_domain_with_nurb(k).unwrap();
    (s, dom)
}

/// On the cone of radius `15 - z / 2` (half angle a, sin a = 1 / sqrt 5, a ruling sqrt(5) / 2 long
/// per unit of height) the geodesic from (15, 0, 0) leaving square to the ruling there is, unrolled
/// about the apex, the tangent of the circle of radius `L = 15 sqrt 5`: `s` along, it is
/// `L' = sqrt(L^2 + s^2)` from the apex, at radius `L' / sqrt 5` and the angle
/// `atan(s / L) sqrt 5`. It runs down the cone, out of a surface that starts at z = 0, so it is
/// taken from (10, 0, 10) (`L = 10 sqrt 5`) here, 12 long: 2.7 down. None is marched for it,
/// also on the B-spline form.
#[test]
fn a_geodesic_of_a_cone_is_the_unrolled_line() {
    let root5 = 5.0_f64.sqrt();
    for spline in [false, true] {
        let k = Kernel::default();
        let (s, dom) = cone(&k, 180.0, 20.0, spline);
        let from = Vec3::new(10.0, 0.0, 10.0);
        let g = geodesic_from(&k, &s, &dom, from, Vec3::Y, 12.0, 1e-7).unwrap();
        assert_eq!(k.work_counters.geodesics_integrated(), 0, "{spline}");
        assert!(k.work_counters.geodesics_unrolled() > 0, "{spline}");
        let slant = 10.0 * root5;
        for i in 0..=48 {
            let run = 12.0 * f64::from(i) / 48.0;
            let r = det::hypot(slant, run) / root5;
            let th = det::atan(run / slant) * root5;
            let want = Vec3::new(r * det::cos(th), r * det::sin(th), 30.0 - 2.0 * r);
            let p = g.curve.evaluate_point(&k, run).unwrap();
            assert!(
                p.distance(want) <= 1e-6,
                "{spline} {run}: {p:?} vs {want:?}"
            );
        }
    }
}

/// The half cylinder of radius 10 about z, z from 0 to 20, on the side y > 0, as its B-spline
/// form.
fn half_cylinder(k: &Kernel) -> Surface {
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::surface::cone::Cone;
    let pl = Axis2Placement::new(Vec3::ZERO, Vec3::X, Vec3::Y);
    let mut c = Cone::create_canonical(k, &pl, 10.0, 10.0, 20.0, false, false).unwrap();
    c.adjust_step_uv_domain(k, &Extent2d::from_bounds(0.0, 0.0, 180.0, 20.0))
        .unwrap();
    let form = crate::blend::fillet_section::station::as_b_spline(k, &Surface::from(c))
        .unwrap()
        .unwrap()
        .into_owned();
    Surface::from(form)
}

/// A cylinder kept as a B-spline and carried on 4 past its sides along its rulings, round its axis,
/// and both, as the sheet a trim is grown on is: it has a joint where each side was, and is still
/// unrolled (#43241). From (0, 10, 10), on a knot of the circle, the geodesic leaving at
/// 30 degrees to it is the helix `(-10 sin(s c / 10), 10 cos(s c / 10), 10 + s / 2)`,
/// `c = cos 30`: 10 long it turns by 0.87, of the 1.57 the half circle has left there, and climbs 5
/// of the 10 left. No geodesic is marched for it.
#[test]
fn a_cylinder_carried_on_as_a_spline_is_still_unrolled() {
    let c = det::cos(std::f64::consts::FRAC_PI_6);
    let (along, round) = (
        [BoxSide::VMin, BoxSide::VMax],
        [BoxSide::UMin, BoxSide::UMax],
    );
    for sides in [&along[..], &round[..], &BoxSide::ALL[..]] {
        let k = Kernel::default();
        let grown = half_cylinder(&k)
            .extended_sides(&k, sides, Continuity::Natural, 4.0)
            .unwrap()
            .surface;
        let dom = grown.natural_uv_domain_with_nurb(&k).unwrap();
        k.work_counters.reset();
        let from = Vec3::new(0.0, 10.0, 10.0);
        let way = Vec3::new(-c, 0.0, 0.5);
        let g = geodesic_from(&k, &grown, &dom, from, way, 10.0, 1e-7).unwrap();
        assert_eq!(k.work_counters.geodesics_integrated(), 0, "{sides:?}");
        assert!(k.work_counters.geodesics_unrolled() > 0, "{sides:?}");
        for i in 0..=40 {
            let run = f64::from(i) / 4.0;
            let (sin, cos) = det::sin_cos(run * c / 10.0);
            let want = Vec3::new(-10.0 * sin, 10.0 * cos, 10.0 + 0.5 * run);
            let p = g.curve.evaluate_point(&k, run).unwrap();
            assert!(
                p.distance(want) <= 1e-6,
                "{sides:?} {run}: {p:?} vs {want:?}"
            );
        }
    }
}

/// The same for a cone kept as a B-spline, its radius `15 - z / 2`: from (0, 10, 10), `10 sqrt 5`
/// from the apex, the geodesic leaving square to the ruling is `s` along at
/// `L' = sqrt(500 + s^2)` from it, so at radius `r = L' / sqrt 5`, height `30 - 2 r` and turned
/// `atan(s / (10 sqrt 5)) sqrt 5`: after 12 at radius 11.35 and height 7.3, turned 1.10 of the 1.57
/// left.
#[test]
fn a_cone_carried_on_as_a_spline_is_still_unrolled() {
    let root5 = 5.0_f64.sqrt();
    let slant = 10.0 * root5;
    let (along, round) = (
        [BoxSide::VMin, BoxSide::VMax],
        [BoxSide::UMin, BoxSide::UMax],
    );
    for sides in [&along[..], &round[..], &BoxSide::ALL[..]] {
        let k = Kernel::default();
        let (s, _) = cone(&k, 180.0, 20.0, true);
        let grown = s
            .extended_sides(&k, sides, Continuity::Natural, 4.0)
            .unwrap()
            .surface;
        let dom = grown.natural_uv_domain_with_nurb(&k).unwrap();
        k.work_counters.reset();
        let from = Vec3::new(0.0, 10.0, 10.0);
        let g = geodesic_from(&k, &grown, &dom, from, -Vec3::X, 12.0, 1e-7).unwrap();
        assert_eq!(k.work_counters.geodesics_integrated(), 0, "{sides:?}");
        assert!(k.work_counters.geodesics_unrolled() > 0, "{sides:?}");
        for i in 0..=48 {
            let run = f64::from(i) / 4.0;
            let r = det::hypot(slant, run) / root5;
            let (sin, cos) = det::sin_cos(det::atan(run / slant) * root5);
            let want = Vec3::new(-r * sin, r * cos, 30.0 - 2.0 * r);
            let p = g.curve.evaluate_point(&k, run).unwrap();
            assert!(
                p.distance(want) <= 1e-6,
                "{sides:?} {run}: {p:?} vs {want:?}"
            );
        }
    }
}

/// A cone kept as a B-spline and carried on 14 along its rulings runs through its apex, as the sheet
/// a trim near the top is grown on does: the part on this side of the apex is still unrolled. The
/// cones are 15 wide at the bottom and 5 at the top, 20 and 5 high, so the radius falls by
/// `t` = 1/2 and 2 a unit of height; the apex is `5 / sin a` past the top along a ruling,
/// `tan a = t`: 11.2 and 5.6. From the radius 10, `L = 10 / sin a` from the apex, the geodesic
/// leaving square to the ruling is `s` along at `L' = sqrt(L^2 + s^2)`, at radius `L' sin a` and
/// turned `atan(s / L) / sin a`: after 12 by 1.10 and 0.92, of the 1.57 left. A point past the apex
/// is not on that part, though the one of this side's ruling nearest it can be: on the wide cone
/// 6.6 up, for a point 9 up and 3 from the axis (taken in the half turn the sheet has here, where
/// only its height tells; past the apex the sheet runs on in the opposite one).
#[test]
fn a_cone_carried_on_through_its_apex_is_unrolled_on_its_own_side() {
    for (h, past) in [(20.0, 31.0), (5.0, 9.0)] {
        let t = 10.0 / h;
        let sin_a = t / det::hypot(1.0, t);
        let slant = 10.0 / sin_a;
        let along = [BoxSide::VMin, BoxSide::VMax];
        let k = Kernel::default();
        let (s, _) = cone_to(&k, 180.0, (h, 5.0), true);
        let grown = s
            .extended_sides(&k, &along, Continuity::Natural, 14.0)
            .unwrap()
            .surface;
        let dom = grown.natural_uv_domain_with_nurb(&k).unwrap();
        k.work_counters.reset();
        let from = Vec3::new(0.0, 10.0, 0.5 * h);
        let g = geodesic_from(&k, &grown, &dom, from, -Vec3::X, 12.0, 1e-7).unwrap();
        assert_eq!(k.work_counters.geodesics_integrated(), 0, "{h}");
        assert!(k.work_counters.geodesics_unrolled() > 0, "{h}");
        for i in 0..=48 {
            let run = f64::from(i) / 4.0;
            let r = det::hypot(slant, run) * sin_a;
            let (sin, cos) = det::sin_cos(det::atan(run / slant) / sin_a);
            let want = Vec3::new(-r * sin, r * cos, (15.0 - r) / t);
            let p = g.curve.evaluate_point(&k, run).unwrap();
            assert!(p.distance(want) <= 1e-6, "{h} {run}: {p:?} vs {want:?}");
        }
        let shoot = Shoot::new(&k, &grown, &dom, None, 1.0, Side::Left, 1e-7).unwrap();
        let chart = shoot.unrolled.as_ref().unwrap();
        assert!(chart.start(from).is_some(), "{h}");
        let beyond = Vec3::new(0.0, t * past - 15.0, past);
        assert!(chart.start(beyond).is_none(), "{h}");
    }
}

/// The other side of the apex of those two cones is unrolled too. A height `z` past it the radius is
/// `t z - 15`: 1/2 and 3 at 31 and 9 up, where the ruling in the sheet's middle runs on at -y. A
/// geodesic leaving square to it is, `s` along, at the radius `r = sqrt(L^2 + s^2) sin a`,
/// `L` the start's radius over `sin a`, the height `(15 + r) / t`, and turned `atan(s / L) / sin a`:
/// after 0.8 by 1.39 and 0.26 of the 1.57 left. The normal is the surface's own on both sides (the
/// apex is 0.94 and 0.79 of the way up the sheet). A box that has its middle past the apex, and only
/// its low end on the near side, answers there as well.
#[test]
fn a_cone_is_unrolled_on_the_far_side_of_its_apex_too() {
    for (h, past, low, near) in [(20.0, 31.0, 0.92, 0.93), (5.0, 9.0, 0.6, 0.65)] {
        let t = 10.0 / h;
        let sin_a = t / det::hypot(1.0, t);
        let along = [BoxSide::VMin, BoxSide::VMax];
        let k = Kernel::default();
        let (s, _) = cone_to(&k, 180.0, (h, 5.0), true);
        let grown = s
            .extended_sides(&k, &along, Continuity::Natural, 14.0)
            .unwrap()
            .surface;
        let dom = grown.natural_uv_domain_with_nurb(&k).unwrap();
        let start = t * past - 15.0;
        let slant = start / sin_a;
        k.work_counters.reset();
        let from = Vec3::new(0.0, -start, past);
        let g = geodesic_from(&k, &grown, &dom, from, -Vec3::X, 0.8, 1e-7).unwrap();
        assert_eq!(k.work_counters.geodesics_integrated(), 0, "{h}");
        assert!(k.work_counters.geodesics_unrolled() > 0, "{h}");
        for i in 0..=16 {
            let run = 0.8 * f64::from(i) / 16.0;
            let r = det::hypot(slant, run) * sin_a;
            let (sin, cos) = det::sin_cos(det::atan(run / slant) / sin_a);
            let want = Vec3::new(-r * sin, -r * cos, (15.0 + r) / t);
            let p = g.curve.evaluate_point(&k, run).unwrap();
            assert!(p.distance(want) <= 1e-6, "{h} {run}: {p:?} vs {want:?}");
        }
        let (ui, vi) = (dom.u_interval(), dom.v_interval());
        let high_box = Extent2d::from_bounds(ui.min(), vi.evaluate(low), ui.max(), vi.max());
        for (dom, up) in [
            (&dom, 0.1),
            (&dom, 0.98),
            (&high_box, near),
            (&high_box, 0.98),
        ] {
            let shoot = Shoot::new(&k, &grown, dom, None, 1.0, Side::Left, 1e-7).unwrap();
            let chart = shoot.unrolled.as_ref().unwrap();
            let at = Point2::new(ui.evaluate(0.3), vi.evaluate(up));
            let d = shoot.derivs(at, (0.0, 0.0)).unwrap();
            let normal = d.su.cross(d.sv).unitize().unwrap();
            let on = chart.start(d.p).unwrap();
            assert!(on.p.distance(d.p) <= 1e-9, "{h} {up}: {:?}", on.p);
            assert!(on.normal.distance(normal) <= 1e-9, "{h} {up}: {on:?}");
        }
    }
}

/// The half cylinder of radius 10 as a B-spline whose rows round the axis are moved up by
/// `a x + b y` lies on the cylinder still (the move is linear, so it takes the control points with
/// it), but its ends are slanted ellipses: its box is no range of heights, and it is not unrolled. Moved by
/// `0.3 y` the circle's middle is level, so the directions there alone would not tell.
#[test]
fn a_cylinder_between_slanted_ends_is_not_unrolled() {
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::math::CPoint;
    use crate::nurbs::srf_basic::Surface as Net;
    let half = std::f64::consts::FRAC_1_SQRT_2;
    for (a, b, unrolled) in [(0.0, 0.0, true), (0.3, 0.0, false), (0.0, 0.3, false)] {
        let rows = [
            (10.0, 0.0, 1.0),
            (10.0, 10.0, half),
            (0.0, 10.0, 1.0),
            (-10.0, 10.0, half),
            (-10.0, 0.0, 1.0),
        ]
        .iter()
        .map(|&(x, y, w)| {
            let up = a * x + b * y;
            let at = |z: f64| CPoint::new(x * w, y * w, (z + up) * w, w);
            vec![at(0.0), at(20.0)]
        })
        .collect();
        let round = vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0];
        let net = Net::new(rows, 2, 1, round, vec![0.0, 0.0, 1.0, 1.0]).unwrap();
        let k = Kernel::default();
        let s = Surface::from(BSplineSurface::from_gw_nurb(&net));
        let dom = s.natural_uv_domain_with_nurb(&k).unwrap();
        let shoot = Shoot::new(&k, &s, &dom, None, 1.0, Side::Left, 1e-7).unwrap();
        assert_eq!(shoot.unrolled.is_some(), unrolled, "{a} {b}");
    }
}

/// A box whose middle is a rounding off a knot of the circle: the first angle read from it is a
/// rounding too, of either sign, and says nothing of the way round. The half cylinder's box, its
/// high end round the axis taken in by some units in the last place, is still unrolled.
#[test]
fn a_box_whose_middle_is_a_rounding_off_a_knot_is_unrolled() {
    let k = Kernel::default();
    let s = half_cylinder(&k);
    let whole = s.natural_uv_domain_with_nurb(&k).unwrap();
    let round_u = {
        let (_, su, _) = s
            .evaluate_1st_derivatives(&k, whole.mid(), false, false)
            .unwrap();
        su.z.abs() < 1e-9 * su.length()
    };
    for ulps in 0..8 {
        let less = 1.0 - f64::from(ulps) * f64::EPSILON;
        let (lo, mut hi) = (whole.min(), whole.max());
        if round_u {
            hi.x *= less;
        } else {
            hi.y *= less;
        }
        let dom = Extent2d::from_bounds(lo.x, lo.y, hi.x, hi.y);
        let shoot = Shoot::new(&k, &s, &dom, None, 1.0, Side::Left, 1e-7).unwrap();
        assert!(shoot.unrolled.is_some(), "{ulps}");
    }
}

/// A march that starts a rounding short of a knot line, or comes to one after whole turns, reads
/// the span it runs into from its first stage on; reading the span behind there, it ended 2e-4 off.
/// And the last stage of the step that ends on the line reads the span it comes from, also past the
/// seam, where the line's copy taken back a period can lie a rounding past the line: reading the
/// span ahead there, the long one below ended 0.0134 short. By hand its end is good to 2e-10: a
/// circle's quarter takes 538 of the 4096 steps, of a rule of the fourth order.
/// Against the helix, which with `R` the radius turns by `s cos a / R` and climbs `s sin a` over a
/// run `s` at the angle `a` to the circle, `a` = 5 degrees either way up and both ways round: on the
/// half cylinder (`R` = 10) from its middle knot and some units in the last place to either side,
/// 12 long (1.2 of the 1.57 left, 1 up); and on the whole one (`R` = 5, 10 high) 60 long from off a
/// knot (11.95, nearly two turns, over its seam; 5.2 up, so from 2 above its foot).
#[test]
fn a_march_from_a_knot_reads_the_span_it_runs_into() {
    let k = Kernel::default();
    let (whole, whole_dom) = {
        let mut k = Kernel::default();
        wall(&mut k)
    };
    let half = half_cylinder(&k);
    let half_dom = half.natural_uv_domain_with_nurb(&k).unwrap();
    let check = |s: &Surface, dom: &Extent2d, at: Point2, up: &[f64], length: f64| {
        let shoot = Shoot::new(&k, s, dom, None, length, Side::Left, 1e-7).unwrap();
        let d = shoot.derivs(at, (0.0, 0.0)).unwrap();
        let out = Vec3::new(d.p.x, d.p.y, 0.0);
        let radius = out.length();
        for &climb in up {
            for way in [1.0, -1.0] {
                let round = Vec3::Z.cross(out) * (way / radius);
                let (sin, cos) = det::sin_cos(climb.to_radians());
                let w = round * cos + Vec3::Z * sin;
                let (a, b) = Shoot::parameter_direction(&d, w).unwrap();
                let (end, _, stopped) = shoot
                    .integrate_over([at.x, at.y, a, b], 4096, length)
                    .unwrap();
                assert!(stopped.is_none(), "{at:?} {climb} {way}");
                let p = shoot.derivs(end, (0.0, 0.0)).unwrap().p;
                let (turn_sin, turn_cos) = det::sin_cos(length * cos / radius);
                let want =
                    out * turn_cos + round * (radius * turn_sin) + Vec3::Z * (d.p.z + length * sin);
                assert!(
                    p.distance(want) <= 1e-7,
                    "{at:?} {climb} {way}: {p:?} vs {want:?}"
                );
            }
        }
    };
    let mid = half_dom.mid();
    let round_u = {
        let (_, su, _) = half
            .evaluate_1st_derivatives(&k, mid, false, false)
            .unwrap();
        su.z.abs() < 1e-9 * su.length()
    };
    for ulps in -3..=3 {
        let by = 1.0 + f64::from(ulps) * f64::EPSILON;
        let at = if round_u {
            Point2::new(mid.x * by, mid.y)
        } else {
            Point2::new(mid.x, mid.y * by)
        };
        check(&half, &half_dom, at, &[5.0, -5.0], 12.0);
    }
    let low = |t: f64| {
        let at = |u: f64, v: f64| {
            Point2::new(
                whole_dom.u_interval().evaluate(u),
                whole_dom.v_interval().evaluate(v),
            )
        };
        let (_, su, _) = whole
            .evaluate_1st_derivatives(&k, at(t, 0.5), false, false)
            .unwrap();
        if su.z.abs() < 1e-9 * su.length() {
            at(t, 0.2)
        } else {
            at(0.2, t)
        }
    };
    check(&whole, &whole_dom, low(0.47), &[5.0], 60.0);
}

/// A step's later stage at a knot of the whole cylinder's circle, turns past the seam, reads the span
/// the step comes from: on the knot's copy and some units in the last place to either side, both ways
/// round. There the rate of the round parameter's speed is what it is just short of the knot inside
/// that span, and not what it is just past it: a circle's rational quarters speed up and slow down
/// about their middles, so at a knot the two are of opposite signs.
#[test]
fn a_stage_at_a_knot_turns_past_the_seam_reads_the_span_it_comes_from() {
    let mut k = Kernel::default();
    let (s, dom) = wall(&mut k);
    let shoot = Shoot::new(&k, &s, &dom, None, 1.0, Side::Left, 1e-7).unwrap();
    let round_u = {
        let (_, su, _) = s
            .evaluate_1st_derivatives(&k, dom.mid(), false, false)
            .unwrap();
        su.z.abs() < 1e-9 * su.length()
    };
    let (knots, period) = if round_u {
        (&shoot.knots.0, shoot.periods.0)
    } else {
        (&shoot.knots.1, shoot.periods.1)
    };
    assert!(period > 0.0 && !knots.is_empty());
    let round = if round_u {
        dom.u_interval()
    } else {
        dom.v_interval()
    };
    // the state at `x` round, going round at `speed`, and the rate of that speed there
    let state = |x: f64, speed: f64| {
        if round_u {
            [x, dom.v_interval().evaluate(0.3), speed, 0.0]
        } else {
            [dom.u_interval().evaluate(0.3), x, 0.0, speed]
        }
    };
    let rate = |x: f64, from: f64, speed: f64| {
        let [_, _, a, b] = shoot
            .rate(state(x, speed), state(from, speed), None)
            .unwrap()
            .unwrap();
        if round_u {
            a
        } else {
            b
        }
    };
    for &knot in knots {
        for way in [1.0, -1.0] {
            let speed = 0.1 * way * period;
            let beside = |by: f64| {
                // (a whole turn on where it lies beside the box: a hair outside reads as inside)
                let x = knot + by * way * period;
                let x = if x < round.min() {
                    x + period
                } else if x > round.max() {
                    x - period
                } else {
                    x
                };
                rate(x, x, speed)
            };
            let (want, wrong) = (beside(-1e-7), beside(1e-7));
            assert!((want - wrong).abs() > 1e-2 * period, "{knot} {way}");
            for turns in [-3.0, -2.0, -1.0, 1.0, 2.0, 3.0] {
                let copy = knot + turns * period;
                for ulps in -2..=2 {
                    let x = copy * (1.0 + f64::from(ulps) * f64::EPSILON);
                    let got = rate(x, copy - 0.01 * way * period, speed);
                    assert!(
                        (got - want).abs() <= 1e-5 * period,
                        "{knot} {way} {turns} {ulps}: {got} vs {want}, {wrong} past it"
                    );
                }
            }
        }
    }
}

/// The unrolled ends against the marched ones, on the same cone and cylinder: one shot each way
/// round from the same point, the chart taken away for the second. They agree to the settling, the
/// carried tangent too; also a length that stops at the box, across its top and at its side.
///
/// On the cylinder a long one goes round over many knots of the circle, with too few steps here to
/// settle. Its end is held against the helix instead: with `R` the radius, a run `s` at the
/// angle `a` to the circle turns by `s cos a / R` and climbs `s sin a`.
#[test]
fn an_unrolled_geodesic_is_the_marched_one() {
    let k = Kernel::default();
    let cylinder = {
        let mut k = Kernel::default();
        wall(&mut k)
    };
    for (round, (s, dom)) in [
        (false, cone(&k, 150.0, 20.0, false)),
        (false, cone(&k, 150.0, 20.0, true)),
        (true, cylinder),
    ] {
        // (off the middle, a knot of the circle:
        // [`a_march_from_a_knot_reads_the_span_it_runs_into`])
        let mid = Point2::new(dom.u_interval().evaluate(0.47), dom.mid().y);
        let start = s.evaluate_point(&k, mid).unwrap();
        let mut shoot = Shoot::new(&k, &s, &dom, None, 1.0, Side::Left, 1e-7).unwrap();
        let d = shoot.derivs(mid, (0.0, 0.0)).unwrap();
        let (eu, ev) = (d.su.unitize().unwrap(), d.sv.unitize().unwrap());
        let chart = shoot.unrolled.take().unwrap();
        let from = chart.start(start).unwrap();
        for i in 0..12 {
            // (kept off the circle by 5 degrees: round the whole cylinder it never leaves)
            let turn = (5.0 + 30.0 * f64::from(i)).to_radians();
            let w = eu * det::cos(turn) + ev * det::sin(turn);
            let (a, b) = Shoot::parameter_direction(&d, w).unwrap();
            for length in [2.0, 100.0] {
                let marched = shoot
                    .integrate_over([mid.x, mid.y, a, b], 512, length)
                    .unwrap();
                let there = shoot
                    .derivs(marched.0, (-(marched.1).0, -(marched.1).1))
                    .unwrap();
                let along = there.su * (marched.1).0 + there.sv * (marched.1).1;
                let (end, ran) = shoot
                    .unrolled_to_side(&chart, &from, w, length)
                    .unwrap()
                    .unwrap();
                if round {
                    let run = ran.unwrap_or(length);
                    let (sin, cos) = det::sin_cos(run * w.dot(eu) / 5.0);
                    let out = Vec3::new(start.x, start.y, 0.0);
                    let want = out * cos + eu * (5.0 * sin) + Vec3::Z * (start.z + run * w.z);
                    assert!(
                        end.p.distance(want) <= 1e-9,
                        "{i} {length}: {end:?} vs {want:?}"
                    );
                    assert!(ran.is_none() || ((want.z - 5.0).abs() - 5.0).abs() <= 1e-9);
                    continue;
                }
                assert_eq!(ran.is_some(), marched.2.is_some(), "{i} {length}");
                if let (Some(x), Some(y)) = (ran, marched.2) {
                    assert!((x - y).abs() <= 1e-6, "{i}: {x} vs {y}");
                }
                assert!(
                    end.p.distance(there.p) <= 1e-6,
                    "{i} {length}: {end:?} vs {:?}, {:?} from {mid:?}",
                    there.p,
                    marched.0
                );
                assert!(end.along.distance(along) <= 1e-6, "{i} {length}: {end:?}");
                let n = there.su.cross(there.sv).unitize().unwrap();
                assert!(end.normal.distance(n) <= 1e-6, "{i} {length}: {end:?}");
            }
        }
    }
}

/// Straight up a cone whose box runs to a hundredth of its apex, a geodesic asked past it stops at
/// the box's top. One that would pass the apex, or a surface that is no plane, cylinder or cone, is
/// not answered in closed form.
#[test]
fn an_apex_or_another_surface_is_left_to_the_march() {
    let k = Kernel::default();
    let (s, dom) = cone(&k, 180.0, 29.99, false);
    let shoot = Shoot::new(&k, &s, &dom, None, 1.0, Side::Left, 1e-3).unwrap();
    let chart = shoot.unrolled.as_ref().unwrap();
    let from = chart.start(Vec3::new(0.0, 10.0, 10.0)).unwrap();
    let up = Vec3::new(0.0, -0.5, 1.0);
    let hyp = 0.5 * 5.0_f64.sqrt();
    let (run, _) = chart.exit(&from, up).unwrap();
    assert!((run - 19.99 * hyp).abs() <= 1e-9, "{run}");
    assert!(chart.end(&from, up, 20.0 * hyp).is_none());
    assert!(chart.end(&from, up, 19.0 * hyp).is_some());
    let mut k = Kernel::default();
    let b = create_sphere(&mut k, Point3::ZERO, 10.0).unwrap();
    let (s, dom) = face_of(&b, |_, _| true);
    let shoot = Shoot::new(&k, &s, &dom, None, 1.0, Side::Left, 1e-7).unwrap();
    assert!(shoot.unrolled.is_none());
}

/// Close by the apex and round it (#43241). On the whole cone of radius `15 - z / 2` the geodesic
/// from (10, 0, 10), `10 sqrt 5` from the apex, that passes the apex 2 off is nearest it after
/// `n = sqrt(500 - 4)`. After 50 it is `sqrt(4 + (50 - n)^2)` from the apex and has turned, unrolled,
/// `atan(n / 2) + atan((50 - n) / 2)`, times sqrt 5 round the axis: 6.66, more than a full turn. The
/// cone's bottom, `15 sqrt 5` from the apex, it meets after `n + sqrt(1125 - 4)`. Where the box ends
/// at z = 20, `5 sqrt 5` from the apex, it leaves across that end after `n - 11`, however near the
/// box its end would lie again.
#[test]
fn a_geodesic_close_by_the_apex_turns_more_than_once_round() {
    let k = Kernel::default();
    let root5 = 5.0_f64.sqrt();
    let near = 496.0_f64.sqrt();
    // up the ruling there, toward the apex, is (-1, 0, 2) / sqrt 5
    let up = Vec3::new(-1.0, 0.0, 2.0) * (1.0 / root5);
    let w = up * (near / (10.0 * root5)) + Vec3::Y * (2.0 / (10.0 * root5));
    let (s, dom) = cone(&k, 360.0, 29.0, false);
    let shoot = Shoot::new(&k, &s, &dom, None, 50.0, Side::Left, 1e-6).unwrap();
    let chart = shoot.unrolled.as_ref().unwrap();
    let from = chart.start(Vec3::new(10.0, 0.0, 10.0)).unwrap();
    let end = chart.end(&from, w, 50.0).unwrap();
    let past = 50.0 - near;
    let r = det::hypot(2.0, past) / root5;
    let turn = (det::atan(near / 2.0) + det::atan(past / 2.0)) * root5;
    assert!(turn > std::f64::consts::TAU, "{turn}");
    let want = Vec3::new(r * det::cos(turn), r * det::sin(turn), 30.0 - 2.0 * r);
    assert!(end.p.distance(want) <= 1e-9, "{end:?} vs {want:?}");
    assert!((end.along.length() - 1.0).abs() <= 1e-12, "{end:?}");
    let (run, _) = chart.exit(&from, w).unwrap();
    assert!((run - (near + 1121.0_f64.sqrt())).abs() <= 1e-9, "{run}");

    let (s, dom) = cone(&k, 360.0, 20.0, false);
    let shoot = Shoot::new(&k, &s, &dom, None, 50.0, Side::Left, 1e-6).unwrap();
    let chart = shoot.unrolled.as_ref().unwrap();
    let from = chart.start(Vec3::new(10.0, 0.0, 10.0)).unwrap();
    assert!(chart.end(&from, w, 50.0).is_none());
    let (end, ran) = shoot
        .unrolled_to_side(chart, &from, w, 50.0)
        .unwrap()
        .unwrap();
    assert!(
        ran.is_some_and(|ran| (ran - (near - 11.0)).abs() <= 1e-9),
        "{ran:?}"
    );
    assert!((end.p.z - 20.0).abs() <= 1e-9, "{end:?}");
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
