//! Straight offsets against closed forms (#34047): a ruling of a cylinder (the rulings whose
//! chord from it is the distance, `2R sin(phi / 2) = d`), the equator of a sphere (the latitudes
//! `2 asin(d / 2R)` from it), a line on a plane (the parallel line, as along the plane); a
//! generator of a cone, whose geodesics leave the plane square to it, against the two equations
//! the polish solves; a distance past what the face reaches, refused; the chord search on a
//! made-up geodesic.

use super::*;
use crate::curve::geodesic_across::geodesic_offset_across;
use crate::curve::geodesic_offset::{geodesic_offset_measured, station_params, Side};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::crv_fit::p1::ParamMethod;
use crate::primitive::api_primitives::{create_cone, create_cylinder, create_plane, create_sphere};
use crate::topology::Brep;

/// The surface and parameter box of `b`'s face whose surface holds `at`.
fn face_at(k: &Kernel, b: &Brep, at: Vec3) -> (Surface, Extent2d) {
    for &f in b.face_list() {
        let face = b.face(f).unwrap();
        if let Some(s) = face.surface.as_ref() {
            let hit = s
                .drop_point::<NoObject>(k, at, &face.uv_domain, &DropPointOptions::default())
                .is_ok_and(|f| f.success && f.gap <= 1e-9);
            if hit {
                return (s.clone(), face.uv_domain);
            }
        }
    }
    panic!("no face holds {at:?}");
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

/// `curve` offset `d` in a straight line on `(s, dom)` to `side`, within `tol`.
fn straight(
    k: &Kernel,
    (s, dom): &(Surface, Extent2d),
    curve: &Curve,
    d: f64,
    side: Side,
    tol: f64,
) -> Result<crate::curve::geodesic_offset::GeodesicOffset> {
    geodesic_offset_measured(
        k,
        s,
        dom,
        curve,
        &curve.natural_interval(),
        d,
        side,
        tol,
        Measure::Straight,
    )
    .map_err(crate::curve::geodesic_offset::GeodesicError::into_solid_error)
}

/// A ruling of a cylinder R10 at angle 1 rad, offset 10 either way: the rulings 10 from it in a
/// straight line, `2R sin(phi / 2) = 10`, phi = 2 asin(1/2) = pi / 3, at angles 1 +- pi / 3.
#[test]
fn a_ruling_of_a_cylinder_offsets_to_the_rulings_a_chord_away() {
    let mut k = Kernel::default();
    let b = create_cylinder(&mut k, Point3::ZERO, 10.0, 10.0).unwrap();
    let a = 1.0_f64;
    let wall = face_at(
        &k,
        &b,
        Vec3::new(10.0 * det::cos(a), 10.0 * det::sin(a), 5.0),
    );
    let ruling = through(4, |t| {
        Vec3::new(10.0 * det::cos(a), 10.0 * det::sin(a), 2.0 + 6.0 * t)
    });
    let third = std::f64::consts::FRAC_PI_3;
    let mut angles = Vec::new();
    for side in [Side::Left, Side::Right] {
        let o = straight(&k, &wall, &ruling, 10.0, side, 1e-6).unwrap();
        assert!(o.worst <= 1e-6, "{o:?}");
        let ivl = o.curve.natural_interval();
        for i in 0..=8 {
            let p = o
                .curve
                .evaluate_point(&k, ivl.evaluate(f64::from(i) / 8.0))
                .unwrap();
            assert!((det::hypot(p.x, p.y) - 10.0).abs() <= 1e-6, "{p:?}");
            let q = ruling
                .evaluate_point(&k, ivl.evaluate(f64::from(i) / 8.0))
                .unwrap();
            assert!((p.distance(q) - 10.0).abs() <= 1e-6, "{p:?} {q:?}");
        }
        let p = o.curve.evaluate_point(&k, ivl.min()).unwrap();
        angles.push(det::atan2(p.y, p.x));
    }
    angles.sort_by(f64::total_cmp);
    assert!((angles[0] - (a - third)).abs() <= 1e-6, "{angles:?}");
    assert!((angles[1] - (a + third)).abs() <= 1e-6, "{angles:?}");
}

/// The equator of a sphere R10 offset 3 in a straight line: the latitudes phi with
/// 2R sin(phi / 2) = 3, phi = 2 asin(0.15), at z = +-10 sin phi, radius 10 cos phi.
#[test]
fn the_equator_of_a_sphere_offsets_to_the_latitudes_a_chord_away() {
    let mut k = Kernel::default();
    let b = create_sphere(&mut k, Point3::ZERO, 10.0).unwrap();
    let ball = face_at(&k, &b, Vec3::new(10.0, 0.0, 0.0));
    let tau = std::f64::consts::TAU;
    let equator = through(65, |t| {
        Vec3::new(10.0 * det::cos(tau * t), 10.0 * det::sin(tau * t), 0.0)
    });
    let phi = 2.0 * det::asin(0.15);
    let (z, r) = (10.0 * det::sin(phi), 10.0 * det::cos(phi));
    for side in [Side::Left, Side::Right] {
        let o = straight(&k, &ball, &equator, 3.0, side, 1e-5).unwrap();
        let ivl = o.curve.natural_interval();
        for i in 0..=64 {
            let p = o
                .curve
                .evaluate_point(&k, ivl.evaluate(f64::from(i) / 64.0))
                .unwrap();
            assert!((p.z.abs() - z).abs() <= 1e-5, "{p:?}: z {z}");
            assert!((det::hypot(p.x, p.y) - r).abs() <= 1e-5, "{p:?}: r {r}");
        }
    }
}

/// On a plane the straight distance is the distance along it: a line offset 3 either way is the
/// parallel line 3 from it, as along the plane.
#[test]
fn a_line_on_a_plane_offsets_straight_as_along_it() {
    let mut k = Kernel::default();
    let b = create_plane(&mut k, Point3::ZERO, 20.0, 10.0).unwrap();
    let plane = face_at(&k, &b, Vec3::new(10.0, 5.0, 0.0));
    let line = through(5, |t| Vec3::new(2.0 + 16.0 * t, 5.0, 0.0));
    for side in [Side::Left, Side::Right] {
        let o = straight(&k, &plane, &line, 3.0, side, 1e-6).unwrap();
        let ivl = o.curve.natural_interval();
        for i in 0..=8 {
            let p = o
                .curve
                .evaluate_point(&k, ivl.evaluate(f64::from(i) / 8.0))
                .unwrap();
            assert!(
                ((p.y - 5.0).abs() - 3.0).abs() <= 1e-6 && p.z.abs() <= 1e-9,
                "{p:?}"
            );
        }
    }
}

/// A generator of a cone (base R10, top R5, 10 high) at angle 1 rad: the geodesic square to it
/// unrolls to a straight line square to it in the flat, which in space leaves the plane square to
/// the generator, so the polish moves each guess. At every station (where the fit passes through
/// the polished points) the point is on the cone, 2 from the generator's point there and square
/// to its direction: the two equations the polish solves.
#[test]
fn a_generator_of_a_cone_offsets_onto_the_plane_square_to_it() {
    let mut k = Kernel::default();
    let b = create_cone(&mut k, Point3::ZERO, 10.0, 5.0, 10.0).unwrap();
    let a = 1.0_f64;
    let at = |t: f64| {
        let r = 10.0 - 5.0 * t;
        Vec3::new(r * det::cos(a), r * det::sin(a), 10.0 * t)
    };
    let cone = face_at(&k, &b, at(0.5));
    let generator = through(4, |t| at(0.2 + 0.6 * t));
    let dir = (at(1.0) - at(0.0)).unitize().unwrap();
    for side in [Side::Left, Side::Right] {
        let o = straight(&k, &cone, &generator, 2.0, side, 1e-6).unwrap();
        let ivl = generator.natural_interval();
        let mut moved = 0.0_f64;
        for t in station_params(&ivl, o.stations) {
            let p = generator.evaluate_point(&k, t).unwrap();
            let q = o.curve.evaluate_point(&k, t).unwrap();
            assert!((q.distance(p) - 2.0).abs() <= 1e-6, "{t}: {q:?}");
            assert!((q - p).dot(dir).abs() <= 1e-6, "{t}: {q:?}");
            // on the cone: its radius at that height
            let r = 10.0 - 0.5 * q.z;
            assert!((det::hypot(q.x, q.y) - r).abs() <= 1e-6, "{t}: {q:?}");
            // the surface measure's point the same distance along: not square to the generator
            let g = crate::curve::geodesic_offset::geodesic_end(
                &k, &cone.0, &cone.1, &generator, t, 2.0, side, 1e-6,
            )
            .unwrap()
            .0;
            moved = moved.max((g - p).dot(dir).abs());
        }
        assert!(
            moved > 1e-3,
            "the geodesic stays square to the generator: {moved}"
        );
    }
}

/// A cylinder R10 offset 25 in a straight line from a ruling: the chord grows to 2R = 20 on the
/// far side and shrinks again, so no point of the face is 25 away: refused as such, not as
/// leaving the surface.
#[test]
fn a_straight_distance_past_the_faces_reach_is_refused() {
    let mut k = Kernel::default();
    let b = create_cylinder(&mut k, Point3::ZERO, 10.0, 10.0).unwrap();
    let a = 1.0_f64;
    let wall = face_at(
        &k,
        &b,
        Vec3::new(10.0 * det::cos(a), 10.0 * det::sin(a), 5.0),
    );
    let ruling = through(4, |t| {
        Vec3::new(10.0 * det::cos(a), 10.0 * det::sin(a), 2.0 + 6.0 * t)
    });
    let e = straight(&k, &wall, &ruling, 25.0, Side::Left, 1e-6).unwrap_err();
    assert!(e.to_string().contains("turns back"), "{e}");
    assert!(!e.to_string().contains("leaves the surface"), "{e}");
}

/// The chord search on a made-up geodesic: a circle of radius 10 from `p` (the chord
/// 20 sin(s / 20)). Distance 10 is reached at s = 20 asin(1/2) = 10 pi / 3; 20.5, past the
/// diameter, never (the chord turns back).
#[test]
fn the_chord_search_finds_the_first_length_and_refuses_past_the_reach() {
    let p = Vec3::new(0.0, 0.0, 0.0);
    let mut shoot = |s: f64| -> Result<(Point3, Vec3, usize)> {
        let phi = s / 10.0;
        Ok((
            Vec3::new(10.0 * det::sin(phi), 10.0 - 10.0 * det::cos(phi), 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            0,
        ))
    };
    let (q, _, _) = chord_root(p, 10.0, 1e-9, &mut shoot).unwrap();
    let s = 20.0 * det::asin(0.5);
    assert!(
        q.distance(Vec3::new(
            10.0 * det::sin(s / 10.0),
            10.0 - 10.0 * det::cos(s / 10.0),
            0.0
        )) <= 1e-6,
        "{q:?}"
    );
    assert!(chord_root(p, 20.5, 1e-9, &mut shoot)
        .unwrap_err()
        .to_string()
        .contains("turns back"));
}

/// A plane split along y = x into two faces sharing its surface and parameter box (the trims tell
/// them apart): the line (2, 1)-(5, 1) on the lower face offset 5 in a straight line ends on the
/// upper one, the line y = 6, as along the plane. The geodesics never leave the shared box, so by
/// either measure each point is given on the lower face's surface (index 0), past its trims: which
/// of the faces on that surface holds it is the caller's to read.
#[test]
fn an_offset_that_crosses_a_trim_inside_the_box_stays_on_its_surface() {
    let mut k = Kernel::default();
    let b = create_plane(&mut k, Point3::ZERO, 20.0, 10.0).unwrap();
    let (s, dom) = face_at(&k, &b, Vec3::new(10.0, 5.0, 0.0));
    let faces = [(&s, dom), (&s, dom)];
    let joined = [vec![1], vec![0]];
    let on_face = |i: usize, p: Point3| {
        if i == 0 {
            p.y <= p.x + 1e-9
        } else {
            p.y >= p.x - 1e-9
        }
    };
    let line = through(5, |t| Vec3::new(2.0 + 3.0 * t, 1.0, 0.0));
    for measure in [Measure::Surface, Measure::Straight] {
        let o = geodesic_offset_across(
            &k,
            &line,
            &line.natural_interval(),
            &faces,
            &joined,
            &on_face,
            5.0,
            Side::Left,
            1e-6,
            8,
            measure,
        )
        .unwrap();
        assert!(
            !o.ends.is_empty() && o.ends.iter().all(|e| e.face == 0),
            "{measure:?}"
        );
        let ivl = o.offset.curve.natural_interval();
        for i in 0..=8 {
            let p = o
                .offset
                .curve
                .evaluate_point(&k, ivl.evaluate(f64::from(i) / 8.0))
                .unwrap();
            assert!(
                (p.y - 6.0).abs() <= 1e-6 && p.z.abs() <= 1e-9,
                "{measure:?} {p:?}"
            );
        }
    }
}

/// A Newton step past the side of the face's box from inside it does not say the point is off the
/// face: the point may lie short of the step. The cylinder R10 cut at the angle `end`, the ruling at
/// angle 0 its curve and the straight distance 10, whose point is at 2 asin(1 / 2) = pi / 3 = 1.0472.
/// From the guess at angle 0.8 the first step runs to
/// 0.8 + (100 - 200 (1 - cos 0.8)) / (200 sin 0.8) = 1.0742, past the side at 1.06; the point is the
/// ruling at pi / 3 all the same. With the side at 1.04, short of it, the point is off the face.
#[test]
fn a_polish_step_past_the_side_is_no_point_off_the_face() {
    let mut k = Kernel::default();
    let b = create_cylinder(&mut k, Point3::ZERO, 10.0, 30.0).unwrap();
    let at = |angle: f64| Point3::new(10.0 * det::cos(angle), 10.0 * det::sin(angle), 15.0);
    let (s, dom) = face_at(&k, &b, at(0.8));
    let foot = |p: Point3| {
        let f = s
            .drop_point::<NoObject>(&k, p, &dom, &DropPointOptions::default())
            .unwrap();
        assert!(f.success && f.gap < 1e-9, "{p:?}");
        f.result_uv
    };
    for (end, inside) in [(1.06, true), (1.04, false)] {
        // the box from the angle 0.1 to `end`, in whichever parameter runs round and whichever way
        let (from, to) = (foot(at(0.1)), foot(at(end)));
        let mut cut = dom;
        if (to.x - from.x).abs() > (to.y - from.y).abs() {
            (cut.min.x, cut.max.x) = (from.x.min(to.x), from.x.max(to.x));
        } else {
            (cut.min.y, cut.max.y) = (from.y.min(to.y), from.y.max(to.y));
        }
        let one = [(&s, cut)];
        let anywhere = |_: usize, _: Point3| true;
        let none = [Vec::new()];
        let faces = Faces::new(&k, &one, &none, &anywhere).unwrap();
        let up = Vec3::new(0.0, 0.0, 1.0);
        let r = polish(&faces, at(0.0), up, 10.0, 1e-6, at(0.8), 0);
        if inside {
            let (q, face) = r.unwrap();
            let want = at(std::f64::consts::PI / 3.0);
            assert!(face == 0 && q.distance(want) <= 1e-6, "{q:?} {want:?}");
        } else {
            assert!(r.as_ref().is_err_and(is_leaving), "{r:?}");
        }
    }
}
