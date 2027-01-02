//! Straight offsets against closed forms (#34047): a ruling of a cylinder (the rulings whose
//! chord from it is the distance, `2R sin(phi / 2) = d`), the equator of a sphere (the latitudes
//! `2 asin(d / 2R)` from it), a line on a plane (the parallel line, as along the plane); a
//! generator of a cone, whose geodesics leave the plane square to it, against the two equations
//! the polish solves; a distance past what the face reaches, refused; the chord search on a
//! made-up geodesic, and on one that runs off; a spline face curved both ways, against the two
//! equations again; a point on the face though the geodesic it is searched along leaves it.

use super::*;
use crate::curve::geodesic_across::geodesic_offset_across;
use crate::curve::geodesic_offset::{
    geodesic_end, geodesic_end_measured, geodesic_offset_measured, station_params, Side,
};
use crate::nurbs::b_spline_curve::{BSplineCurve, KnotType};
use crate::nurbs::b_spline_surface::{BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData};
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
            let g = geodesic_end(&k, &cone.0, &cone.1, &generator, t, 2.0, side, 1e-6)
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

/// A spline face curved both ways, with no closed form: the bicubic of 4 x 4 control points 10
/// apart in x and y, their heights below, so x = 30 u, y = 30 v and z = `height(u, v)`, the sum of the
/// Bernstein products. Its curvature changes sign along the offset: `z_uu z_vv - z_uv^2` goes from
/// 1713 to -773. The source is its line x = 9 from y = 6 to 24 (a cubic, so given exactly by four of
/// its points), offset 12 to the side x grows on. Every point is on the face, 12 from its source
/// point and square to the source there, also between the points the fit goes through. The ends of
/// the geodesics 12 long are up to 0.28 nearer and 0.64 out of square (both integrated apart
/// from this code), so the polish moves the guess that far.
#[test]
fn a_spline_face_curved_both_ways_offsets_square_and_as_far() {
    let heights = [
        [0.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 20.0, 20.0],
        [20.0, 20.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 0.0],
    ];
    let mut net = Vec::new();
    for (i, row) in heights.iter().enumerate() {
        for (j, &z) in row.iter().enumerate() {
            net.push(Vec3::new(10.0 * i as f64, 10.0 * j as f64, z));
        }
    }
    let surface: Surface = BSplineSurface::create_canonical(&CanonicalSurfaceData {
        u_degree: 3,
        v_degree: 3,
        control_points: &net,
        form: BSplineSurfaceForm::default(),
        u_multiplicities: &[4, 4],
        v_multiplicities: &[4, 4],
        u_knots: &[0.0, 1.0],
        v_knots: &[0.0, 1.0],
        knot_type: KnotType::default(),
        weights: None,
        uv_domain: None,
    })
    .unwrap()
    .into();
    let face = (surface, Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0));
    let basis = |t: f64| {
        let r = 1.0 - t;
        [r * r * r, 3.0 * t * r * r, 3.0 * t * t * r, t * t * t]
    };
    let height = |u: f64, v: f64| -> f64 {
        let over = |row: &[f64; 4]| row.iter().zip(basis(v)).map(|(z, b)| z * b).sum::<f64>();
        heights
            .iter()
            .zip(basis(u))
            .map(|(row, b)| over(row) * b)
            .sum()
    };
    let source = through(4, |t| {
        let v = 0.2 + 0.6 * t;
        Vec3::new(9.0, 30.0 * v, height(0.3, v))
    });
    let k = Kernel::default();
    let tol = 1e-4;
    let along = |side: Side, t: f64, length: f64| {
        geodesic_end(&k, &face.0, &face.1, &source, t, length, side, 1e-6)
            .unwrap()
            .0
    };
    // told by a short one: 12 the other way runs off the face at x = 0
    let side = if along(Side::Left, 0.5, 1.0).x > 9.0 {
        Side::Left
    } else {
        Side::Right
    };
    let o = straight(&k, &face, &source, 12.0, side, tol).unwrap();
    let (mut nearer, mut out) = (0.0_f64, 0.0_f64);
    for i in 0..=50 {
        let t = f64::from(i) / 50.0;
        let c = source.evaluate(&k, t, 1, false, true).unwrap();
        let (p, dir) = (c[0], c[1].unitize().unwrap());
        assert!(
            (p.z - height(0.3, 0.2 + 0.6 * t)).abs() < 1e-9,
            "{t}: {p:?}"
        );
        let q = o.curve.evaluate_point(&k, t).unwrap();
        assert!(q.x > 9.0, "{t}: {q:?}");
        assert!((q.distance(p) - 12.0).abs() <= 2.0 * tol, "{t}: {q:?}");
        assert!((q - p).dot(dir).abs() <= 2.0 * tol, "{t}: {q:?}");
        // on the face: its height over (x, y), at most 0.65 up a unit across there
        let off = (q.z - height(q.x / 30.0, q.y / 30.0)).abs();
        assert!(off <= 2.0 * tol, "{t}: {q:?} {off}");
        let g = along(side, t, 12.0);
        nearer = nearer.max(12.0 - g.distance(p));
        out = out.max((g - p).dot(dir).abs());
    }
    assert!((nearer - 0.28).abs() < 0.01, "{nearer}");
    assert!((out - 0.64).abs() < 0.01, "{out}");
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
    assert!(!e.is_leaving(), "{e}");
}

/// The chord search on a made-up geodesic: a circle of radius 10 from `p` (the chord
/// 20 sin(s / 20)). Distance 10 is reached at s = 20 asin(1/2) = 10 pi / 3; 20.5, past the
/// diameter, never (the chord turns back).
#[test]
fn the_chord_search_finds_the_first_length_and_refuses_past_the_reach() {
    let p = Vec3::new(0.0, 0.0, 0.0);
    let mut shoot = |s: f64| -> Result<Shot> {
        let phi = s / 10.0;
        Ok(Shot {
            end: Vec3::new(10.0 * det::sin(phi), 10.0 - 10.0 * det::cos(phi), 0.0),
            carried: Vec3::new(0.0, 0.0, 1.0),
            face: 0,
            off: None,
        })
    };
    let (q, past) = chord_root(p, 10.0, 1e-9, &mut shoot).unwrap();
    assert!(q.off.is_none() && past == Vec3::ZERO, "{q:?} {past:?}");
    let s = 20.0 * det::asin(0.5);
    assert!(
        q.end.distance(Vec3::new(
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

/// The same made-up geodesic on faces that end after a length `most`: every longer shot stops there,
/// going on along the circle's tangent (cos, sin) of `most` / 10.
/// - Ending at 10.473, just past the chord 10's 10.472: the point is on the faces and found as
///   before.
/// - Ending at 10, short of it, at (10 sin 1, 10 - 10 cos 1) = (8.41471, 4.59698), 20 sin(1/2) =
///   9.58851 from `p` at half a radian to the tangent (cos 1, sin 1): the guess is `x` on along it
///   where x² + 2 (9.58851 cos(1/2)) x + 9.58851² = 100, x = 0.46604.
#[test]
fn the_chord_search_goes_straight_on_past_the_end_of_the_faces() {
    let p = Vec3::new(0.0, 0.0, 0.0);
    let round = |s: f64| {
        let phi = s / 10.0;
        Vec3::new(10.0 * det::sin(phi), 10.0 - 10.0 * det::cos(phi), 0.0)
    };
    let search = |most: f64| {
        let mut shoot = |s: f64| -> Result<Shot> {
            let phi = most / 10.0;
            Ok(Shot {
                end: round(s.min(most)),
                carried: Vec3::new(0.0, 0.0, 1.0),
                face: 0,
                off: (s > most).then(|| Vec3::new(det::cos(phi), det::sin(phi), 0.0)),
            })
        };
        chord_root(p, 10.0, 1e-9, &mut shoot).unwrap()
    };
    let (on, past) = search(10.473);
    assert!(on.off.is_none() && past == Vec3::ZERO, "{on:?} {past:?}");
    assert!(
        on.end.distance(round(20.0 * det::asin(0.5))) <= 1e-6,
        "{on:?}"
    );
    let (at, past) = search(10.0);
    assert!(at.end.distance(round(10.0)) <= 1e-12, "{at:?}");
    assert!((past.length() - 0.46604).abs() <= 1e-5, "{past:?}");
    assert!(
        ((at.end + past).distance(p) - 10.0).abs() <= 1e-9,
        "{past:?}"
    );
}

/// The point of a station is on the face though the geodesic it is searched along runs out over the
/// box's side: the cylinder R10 up to z = 20 and the curve E(t) = (10 cos t, 10 sin t, 15 sin t) on
/// it, offset d = 10.3816 to its upper side (up, and back round the axis).
/// Unrolled, the geodesic from E(t) is the line along (-15 cos t, 10) / √(100 + 225 cos² t). Its
/// first point d from E(t) in a straight line is above z = 20 from t = 0.94321 on (at 0.95 it is at
/// z = 20.0903, 10.4699 along). The point itself, at the angle t - δ and 10 sin δ / (1.5 cos t)
/// above E(t) with 200 (1 - cos δ) + (10 sin δ / (1.5 cos t))² = d², stays below z = 20 up to t =
/// 0.96482: at 0.95 it is at the angle 0.226089, z = 19.792077, and at 0.96 at 0.242300, z =
/// 19.932525. At 0.97 it is at z = 20.0723, off the face, and the station leaves.
#[test]
fn a_station_is_on_the_face_where_the_geodesic_to_it_leaves() {
    let mut k = Kernel::default();
    let b = create_cylinder(&mut k, Point3::ZERO, 10.0, 20.0).unwrap();
    let at = |angle: f64, z: f64| Vec3::new(10.0 * det::cos(angle), 10.0 * det::sin(angle), z);
    let (s, dom) = face_at(&k, &b, at(0.7, 14.0));
    // the angle t itself is its parameter
    let params: Vec<f64> = (0..=140).map(|i| f64::from(i) * 0.01).collect();
    let points: Vec<Vec3> = params.iter().map(|&t| at(t, 15.0 * det::sin(t))).collect();
    let curve = Curve::from(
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
    );
    let d = 10.381_554_938_345_671;
    // the side that goes up, about the surface's own normal
    let up = |side: Side| geodesic_end(&k, &s, &dom, &curve, 0.5, 1.0, side, 1e-6).unwrap();
    let side = if up(Side::Left).0.z > up(Side::Right).0.z {
        Side::Left
    } else {
        Side::Right
    };
    let straight =
        |t: f64| geodesic_end_measured(&k, &s, &dom, &curve, t, d, side, 1e-6, Measure::Straight);
    let along = geodesic_end(&k, &s, &dom, &curve, 0.95, 10.4699, side, 1e-6);
    assert!(
        along.as_ref().is_err_and(GeodesicError::is_leaving),
        "{along:?}"
    );
    for (t, angle, z) in [(0.95, 0.226_089, 19.792_077), (0.96, 0.242_300, 19.932_525)] {
        let (q, _) = straight(t).unwrap();
        assert!(q.distance(at(angle, z)) <= 1e-5, "{t}: {q:?}");
        assert!(
            (q.distance(at(t, 15.0 * det::sin(t))) - d).abs() <= 1e-5,
            "{t}: {q:?}"
        );
    }
    let past = straight(0.97);
    assert!(
        past.as_ref().is_err_and(GeodesicError::is_leaving),
        "{past:?}"
    );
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
        let guess = Shot {
            end: at(0.8),
            carried: up,
            face: 0,
            off: None,
        };
        let r = polish(&faces, at(0.0), up, 10.0, 1e-6, &guess, Vec3::ZERO);
        if inside {
            let (q, face) = r.unwrap();
            let want = at(std::f64::consts::PI / 3.0);
            assert!(face == 0 && q.distance(want) <= 1e-6, "{q:?} {want:?}");
        } else {
            assert!(r.as_ref().is_err_and(GeodesicError::is_leaving), "{r:?}");
        }
    }
}

/// The lines x = 17 + `past` on the plane 20 x 10, offset 3 to the side x grows on: the line x =
/// 20 + `past`, beside the plane's side x = 20. The plane's parameter runs from 0 to 1 over those 20,
/// and the geodesics read one up to 1e-4 past the box as on it (`EFF_ZERO_DEG`): 20 x 1e-4 = 0.002.
/// At the tolerance 0.1 the settling is 0.01, but a line 0.005 past the side (2.5e-4 in the
/// parameter) is off the plane all the same, by either measure; one 0.001 past it (5e-5) is read as
/// on it, and given on the side. Where another plane goes on from the side, the line is on the
/// faces, past it or given on it.
#[test]
fn a_point_within_the_settling_past_the_side_is_off_the_face() {
    let mut k = Kernel::default();
    let b = create_plane(&mut k, Point3::ZERO, 20.0, 10.0).unwrap();
    let plane = face_at(&k, &b, Vec3::new(10.0, 5.0, 0.0));
    let c = create_plane(&mut k, Point3::new(20.0, 0.0, 0.0), 20.0, 10.0).unwrap();
    let next = face_at(&k, &c, Vec3::new(30.0, 5.0, 0.0));
    let line = |x: f64| through(5, |t| Vec3::new(x, 2.0 + 6.0 * t, 0.0));
    let up = |side: Side| {
        geodesic_end(&k, &plane.0, &plane.1, &line(10.0), 0.5, 1.0, side, 1e-6)
            .unwrap()
            .0
    };
    let side = if up(Side::Left).x > 10.5 {
        Side::Left
    } else {
        Side::Right
    };
    let anywhere = |_: usize, _: Point3| true;
    let tol = 0.1;
    // the hand values above hold for the parameter as it is
    let width = plane.1.u_interval().length();
    assert!((20.0 / width * crate::math::EFF_ZERO_DEG - 2e-3).abs() < 1e-12);
    for measure in [Measure::Surface, Measure::Straight] {
        for (past, on) in [(1e-3, true), (5e-3, false)] {
            let curve = line(17.0 + past);
            let r =
                geodesic_end_measured(&k, &plane.0, &plane.1, &curve, 0.5, 3.0, side, tol, measure);
            if on {
                let (q, _) = r.unwrap();
                assert!(
                    q.distance(Vec3::new(20.0, 5.0, 0.0)) <= 1e-3 + 1e-9,
                    "{measure:?} {q:?}"
                );
            } else {
                assert!(
                    r.as_ref().is_err_and(GeodesicError::is_leaving),
                    "{measure:?} {r:?}"
                );
            }
            let o = geodesic_offset_across(
                &k,
                &curve,
                &curve.natural_interval(),
                &[(&plane.0, plane.1), (&next.0, next.1)],
                &[vec![1], vec![0]],
                &anywhere,
                3.0,
                side,
                tol,
                8,
                measure,
            )
            .unwrap();
            assert!(
                o.ends
                    .iter()
                    .all(|e| (e.point.x - 20.0).abs() <= past + 1e-9),
                "{measure:?} {past}: {:?}",
                o.ends
            );
        }
    }
}
