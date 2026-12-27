//! Offset of a curve along a face ([`offset_on_face`]): closed-form values on planes, cylinders, a
//! spline extrusion (all developable: the offset unrolled) and a sphere (along its meridians), the
//! deviation reported on a ruled loft, the cut at a face's boundary, and the refusals.

use cad_geom::det::DetMath;
use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::eval_surface::ExactSurface;
use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3, brep};
use solidcraft_geom::prelude::*;
use std::f64::consts::{PI, TAU};

use crate::*;

const TOL: f64 = 1e-4;
/// Along the faces and in a straight line, one on a plane.
const MEASURES: [OffsetMeasure; 2] = [OffsetMeasure::Surface, OffsetMeasure::Straight];

fn points(c: &(brep::Curve, [f64; 2]), n: usize) -> Vec<Vec3> {
    let e = ExactCurve::read(&c.0).unwrap();
    let [a, b] = c.1;
    (0..=n).map(|k| e.point(a + (b - a) * k as f64 / n as f64).unwrap()).collect()
}

fn length(c: &(brep::Curve, [f64; 2])) -> f64 {
    points(c, 4000).windows(2).map(|w| w[0].dist(w[1])).sum()
}

fn ends(c: &(brep::Curve, [f64; 2])) -> (Vec3, Vec3) {
    let p = points(c, 1);
    (p[0], p[1])
}

/// Whether some of an offset's curves come from past the picked face's own source.
fn continued(r: &FaceOffset) -> bool {
    assert_eq!(r.pieces.len(), r.curves.len(), "{r:?}");
    r.pieces.iter().any(|p| *p != OffsetPiece::Picked)
}

/// The pair of ends in either order matches `(a, b)`.
fn same_ends((p, q): (Vec3, Vec3), a: Vec3, b: Vec3, tol: f64) -> bool {
    (p.dist(a) <= tol && q.dist(b) <= tol) || (p.dist(b) <= tol && q.dist(a) <= tol)
}

/// A strip of the XZ plane, x in [0, 40], z in [0, 30]: one planar face.
fn plane_strip() -> Body {
    extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(40.0, 0.0) }]], 0.0, 30.0).unwrap()
}

#[test]
fn offset_of_a_plane_strips_side_edge_is_the_parallel_line() {
    let body = plane_strip();
    let r = offset_on_face(&body, 0, OffsetFrom::Edge(Vec3::new(0.0, 0.0, 15.0)), 10.0, Vec3::new(20.0, 0.0, 15.0), TOL).unwrap();
    assert_eq!(r.curves.len(), 1);
    assert!(!r.clipped && r.deviation <= 1e-9, "{r:?}");
    assert!(points(&r.curves[0], 64).iter().all(|p| (p.x - 10.0).abs() < 1e-9 && p.y.abs() < 1e-9), "{r:?}");
    assert!(same_ends(ends(&r.curves[0]), Vec3::new(10.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 30.0), 1e-9));
    // The bottom edge (z = 0), by 7: the line z = 7 across the whole strip. Each names its edge.
    let side = r.picked;
    let r = offset_on_face(&body, 0, OffsetFrom::Edge(Vec3::new(20.0, 0.0, 0.0)), 7.0, Vec3::new(20.0, 0.0, 15.0), TOL).unwrap();
    assert!(points(&r.curves[0], 64).iter().all(|p| (p.z - 7.0).abs() < 1e-9));
    assert!(matches!([side, r.picked], [OffsetPiece::Edge(a), OffsetPiece::Edge(b)] if a != b), "{side:?} {:?}", r.picked);
    assert!((length(&r.curves[0]) - 40.0).abs() < 1e-9);
}

#[test]
fn offset_of_a_discs_rim_is_the_smaller_circle() {
    let body = patch_region(&Plane::XY, &Region2 { outer: Loop2::circle(Vec2::ZERO, 10.0), holes: vec![] }).unwrap();
    let r = offset_on_face(&body, 0, OffsetFrom::Edge(Vec3::new(10.0, 0.0, 0.0)), 3.0, Vec3::ZERO, TOL).unwrap();
    let total: f64 = r.curves.iter().map(length).sum();
    assert!((total - TAU * 7.0).abs() < 1e-4, "{total}");
    for c in &r.curves {
        assert!(points(c, 64).iter().all(|p| (p.x.det_hypot(p.y) - 7.0).abs() < TOL && p.z.abs() < 1e-9));
    }
    assert!(r.deviation <= TOL, "{r:?}");
}

#[test]
fn offset_past_the_radius_inward_folds_and_is_refused() {
    let body = patch_region(&Plane::XY, &Region2 { outer: Loop2::circle(Vec2::ZERO, 10.0), holes: vec![] }).unwrap();
    let e = offset_on_face(&body, 0, OffsetFrom::Edge(Vec3::new(10.0, 0.0, 0.0)), 12.0, Vec3::ZERO, TOL).unwrap_err();
    assert!(e.to_string().contains("folds over itself"), "{e}");
}

/// The scratch sheet: an arc 40 wide rising 8 (radius 29, centre (20, −21)), extruded 30 along z.
fn scratch_sheet() -> Body {
    let start = 21f64.det_atan2(20.0);
    let arc = Seg2::Arc { center: Vec2::new(20.0, -21.0), radius: 29.0, start, sweep: PI - 2.0 * start };
    extrude_sheet(&Plane::XY, &[vec![arc]], 0.0, 30.0).unwrap()
}

#[test]
fn offset_on_the_scratch_sheet_is_the_unrolled_offset_not_the_projection() {
    let body = scratch_sheet();
    assert_eq!(body.record().faces.len(), 1);
    let r = offset_on_face(&body, 0, OffsetFrom::Edge(Vec3::new(0.0, 0.0, 15.0)), 10.0, Vec3::new(20.0, 8.0, 15.0), TOL).unwrap();
    // 10 mm along the arc from (0, 0): the angle from the centre turns by 10/29.
    let phi = 21f64.det_atan2(-20.0) - 10.0 / 29.0;
    let (x, y) = (20.0 + 29.0 * phi.det_cos(), -21.0 + 29.0 * phi.det_sin());
    assert!((x - 8.276).abs() < 1e-3, "{x}");
    // The projection along the sketch normal would put it at x = 10: 1.724 mm off.
    assert!((10.0 - x - 1.724).abs() < 1e-3, "{x}");
    assert_eq!(r.curves.len(), 1);
    assert!(r.deviation <= 1e-6, "{r:?}");
    assert!(points(&r.curves[0], 64).iter().all(|p| (p.x - x).abs() < 1e-6 && (p.y - y).abs() < 1e-6), "{r:?} vs {x} {y}");
    assert!(same_ends(ends(&r.curves[0]), Vec3::new(x, y, 0.0), Vec3::new(x, y, 30.0), 1e-6));
    // The arc edge at z = 0, by 12: the same arc at z = 12, 29 × 1.52205 = 44.139 mm long.
    let r = offset_on_face(&body, 0, OffsetFrom::Edge(Vec3::new(20.0, 8.0, 0.0)), 12.0, Vec3::new(20.0, 8.0, 15.0), TOL).unwrap();
    let sweep = PI - 2.0 * 21f64.det_atan2(20.0);
    assert!((length(&r.curves[0]) - 29.0 * sweep).abs() < 1e-3, "{}", length(&r.curves[0]));
    assert!(points(&r.curves[0], 64).iter().all(|p| (p.z - 12.0).abs() < 1e-6 && ((p.x - 20.0).det_hypot(p.y + 21.0) - 29.0).abs() < TOL));
}

#[test]
fn offset_of_a_cylinders_rim_is_the_circle_up_its_side() {
    let body = cylinder(Vec3::ZERO, Vec3::Z, 5.0, 20.0).unwrap();
    let (face, _) = body
        .record()
        .faces
        .iter()
        .enumerate()
        .find(|(_, f)| !matches!(f.surface, brep::Surface::Plane { .. } | brep::Surface::PlaneThrough { .. }))
        .unwrap();
    let rim = Vec3::new(5.0 * 2f64.det_cos(), 5.0 * 2f64.det_sin(), 0.0);
    let r = offset_on_face(&body, face, OffsetFrom::Edge(rim), 6.0, Vec3::new(rim.x, rim.y, 10.0), TOL).unwrap();
    let total: f64 = r.curves.iter().map(length).sum();
    assert!((total - TAU * 5.0).abs() < 1e-3, "{total}");
    for c in &r.curves {
        assert!(points(c, 16).iter().all(|p| (p.z - 6.0).abs() < 1e-6 && (p.x.det_hypot(p.y) - 5.0).abs() < TOL));
    }
}

/// A cubic profile extruded 30 along z: a spline surface (developable).
fn spline_sheet() -> (Body, Seg2) {
    let cubic = Seg2::Cubic { p0: Vec2::new(0.0, 0.0), p1: Vec2::new(10.0, 15.0), p2: Vec2::new(30.0, -10.0), p3: Vec2::new(40.0, 5.0) };
    (extrude_sheet(&Plane::XY, &[vec![cubic]], 0.0, 30.0).unwrap(), cubic)
}

/// The point at arc length `s` along the cubic from its start (Simpson's rule, bisection).
fn cubic_at_length(c: Seg2, s: f64) -> Vec2 {
    let Seg2::Cubic { p0, p1, p2, p3 } = c else { panic!() };
    let at = |t: f64| p0 * (1.0 - t).det_powi(3) + p1 * (3.0 * t * (1.0 - t).det_powi(2)) + p2 * (3.0 * t * t * (1.0 - t)) + p3 * t.det_powi(3);
    let speed = |t: f64| ((p1 - p0) * (3.0 * (1.0 - t).det_powi(2)) + (p2 - p1) * (6.0 * t * (1.0 - t)) + (p3 - p2) * (3.0 * t * t)).len();
    let len = |b: f64| {
        let n = 2000;
        let h = b / n as f64;
        (0..=n)
            .map(|k| {
                speed(k as f64 * h)
                    * if k == 0 || k == n {
                        1.0
                    } else if k % 2 == 1 {
                        4.0
                    } else {
                        2.0
                    }
            })
            .sum::<f64>()
            * h
            / 3.0
    };
    let (mut a, mut b) = (0.0, 1.0);
    for _ in 0..60 {
        let m = 0.5 * (a + b);
        if len(m) < s { a = m } else { b = m }
    }
    at(0.5 * (a + b))
}

#[test]
fn offset_on_a_spline_extrusion_is_the_profile_point_at_that_arc_length() {
    let (body, cubic) = spline_sheet();
    let r = offset_on_face(&body, 0, OffsetFrom::Edge(Vec3::new(0.0, 0.0, 15.0)), 10.0, Vec3::new(20.0, 2.5, 15.0), TOL).unwrap();
    let q = cubic_at_length(cubic, 10.0);
    assert_eq!(r.curves.len(), 1);
    assert!(r.deviation <= TOL, "{r:?}");
    assert!(points(&r.curves[0], 64).iter().all(|p| (p.x - q.x).abs() < 1e-5 && (p.y - q.y).abs() < 1e-5), "{r:?} vs {q:?}");
    assert!((length(&r.curves[0]) - 30.0).abs() < 1e-5);
}

#[test]
fn offset_on_a_sphere_runs_down_the_meridians() {
    // A zone of the sphere of radius 20 about y, latitudes 0.2 to 1.2 rad, all the way round.
    let arc = Seg2::Arc { center: Vec2::ZERO, radius: 20.0, start: 0.2, sweep: 1.0 };
    let body = revolve_sheet(&Plane::XY, &[vec![arc]], Vec2::ZERO, Vec2::Y, 0.0, TAU).unwrap();
    // Picked opposite the profile (the seam).
    let low = Vec3::new(-20.0 * 0.2f64.det_cos(), 20.0 * 0.2f64.det_sin(), 0.0);
    let toward = Vec3::new(-20.0 * 0.7f64.det_cos(), 20.0 * 0.7f64.det_sin(), 0.0);
    let r = offset_on_face(&body, 0, OffsetFrom::Edge(low), 5.0, toward, TOL).unwrap();
    // Latitude 0.2 + 5/20: a circle of radius 20 cos 0.45 at height 20 sin 0.45.
    let (rad, h) = (20.0 * 0.45f64.det_cos(), 20.0 * 0.45f64.det_sin());
    let total: f64 = r.curves.iter().map(length).sum();
    assert!((total - TAU * rad).abs() < 1e-3, "{total} vs {}", TAU * rad);
    for c in &r.curves {
        for p in points(c, 32) {
            assert!((p.y - h).abs() < TOL && (p.x.det_hypot(p.z) - rad).abs() < TOL, "{p:?}");
        }
    }
    assert!(r.deviation <= TOL, "{r:?}");
}

#[test]
fn offset_on_a_ruled_loft_reports_its_deviation() {
    // An arc at z = 0 lofted to a line at z = 30: a ruled surface that twists.
    let arc = Seg2::Arc { center: Vec2::new(20.0, -21.0), radius: 29.0, start: 21f64.det_atan2(20.0), sweep: PI - 2.0 * 21f64.det_atan2(20.0) };
    let top = Plane { origin: Vec3::new(0.0, 0.0, 30.0), ..Plane::XY };
    let body = loft_sheet(&[(Plane::XY, vec![arc]), (top, vec![Seg2::Line { a: Vec2::new(40.0, 0.0), b: Vec2::new(0.0, 0.0) }])]).unwrap();
    let s = ExactSurface::new(body.record().faces[0].parameters()).unwrap();
    // The bottom arc, by 8 up the face.
    let r = offset_on_face(&body, 0, OffsetFrom::Edge(Vec3::new(20.0, 8.0, 0.0)), 8.0, Vec3::new(20.0, 4.0, 15.0), 0.01)
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(!r.curves.is_empty());
    assert!(r.deviation > 0.0 && r.deviation <= 0.01, "{r:?}");
    for c in &r.curves {
        for p in points(c, 32) {
            let uv = s.project(p, None, 1.0).unwrap();
            assert!(s.point(uv).unwrap().dist(p) <= 0.01, "{p:?} is off the face");
            // Along the face it is 8 from the bottom edge; straight up, no more than that.
            assert!(p.z <= 8.0 + 1e-6 && p.z > 4.0, "{p:?}");
        }
    }
}

#[test]
fn offset_of_a_trapezoids_base_is_cut_by_its_slanted_sides() {
    let outer = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(40.0, 0.0), Vec2::new(30.0, 20.0), Vec2::new(10.0, 20.0)]);
    let body = patch_region(&Plane::XY, &Region2 { outer, holes: vec![] }).unwrap();
    let r = offset_on_face(&body, 0, OffsetFrom::Edge(Vec3::new(20.0, 0.0, 0.0)), 5.0, Vec3::new(20.0, 10.0, 0.0), TOL).unwrap();
    assert!(r.clipped);
    assert_eq!(r.curves.len(), 1);
    // To the boundary test's width (10⁻⁶ of the body's size): the cut ends on the slanted sides.
    assert!(same_ends(ends(&r.curves[0]), Vec3::new(2.5, 5.0, 0.0), Vec3::new(37.5, 5.0, 0.0), 1e-4), "{r:?}");
    assert!((length(&r.curves[0]) - 35.0).abs() < 2e-4);
}

#[test]
fn offset_of_a_curve_lying_on_the_face_goes_to_the_picked_side() {
    let body = plane_strip();
    let line = (brep::Curve::Line { start: [20.0, 0.0, 0.0], end: [20.0, 0.0, 30.0] }, [0.0, 1.0]);
    for (toward, x) in [(Vec3::new(35.0, 0.0, 15.0), 32.5), (Vec3::new(5.0, 0.0, 15.0), 7.5)] {
        let r = offset_on_face(&body, 0, OffsetFrom::Curves(std::slice::from_ref(&line)), 12.5, toward, TOL).unwrap();
        assert!(points(&r.curves[0], 16).iter().all(|p| (p.x - x).abs() < 1e-9), "{r:?}");
        assert!((length(&r.curves[0]) - 30.0).abs() < 1e-9);
    }
}

/// Flip ([`offset_on_face_to`]): the same side point, the other side of the curve; from an edge
/// the offset goes into the face only, so Flip is refused there.
#[test]
fn a_flipped_offset_of_a_curve_goes_to_the_other_side_of_the_side_point() {
    let body = plane_strip();
    let line = (brep::Curve::Line { start: [20.0, 0.0, 0.0], end: [20.0, 0.0, 30.0] }, [0.0, 1.0]);
    // The line x = 20 by 12.5: toward x = 35 is x = 32.5, flipped x = 7.5; toward x = 5 flipped is 32.5.
    for (toward, x) in [(Vec3::new(35.0, 0.0, 15.0), 7.5), (Vec3::new(5.0, 0.0, 15.0), 32.5)] {
        let r = offset_on_face_to(&body, 0, OffsetFrom::Curves(std::slice::from_ref(&line)), 12.5, toward, TOL, true).unwrap();
        assert!(points(&r.curves[0], 16).iter().all(|p| (p.x - x).abs() < 1e-9), "{r:?}");
        assert!((length(&r.curves[0]) - 30.0).abs() < 1e-9);
    }
    // Not flipped, it is offset_on_face.
    let toward = Vec3::new(35.0, 0.0, 15.0);
    let r = offset_on_face_to(&body, 0, OffsetFrom::Curves(std::slice::from_ref(&line)), 12.5, toward, TOL, false).unwrap();
    assert_eq!(r, offset_on_face(&body, 0, OffsetFrom::Curves(std::slice::from_ref(&line)), 12.5, toward, TOL).unwrap());
    let e = offset_on_face_to(&body, 0, OffsetFrom::Edge(Vec3::new(0.0, 0.0, 15.0)), 10.0, toward, TOL, true).unwrap_err();
    assert!(e.to_string().contains("always goes into the face"), "{e}");
}

/// A named side is one side of the curves on every face joined to the one picked, whichever way round
/// each face is, also once a curve has moved from the one onto the other. The sheet is the plane y =
/// 0 up to x = 20 and the quarter cylinder R10 about (20, 10), 40 high; `at` is the point `s` along
/// its profile, on the cylinder at (20 + 10 sin φ, 10 - 10 cos φ) with φ = (s - 20) / 10.
/// - An upright line at s = 6 offset 3 toward the point (10, 0, 20) is at s = 9. The same side of it
///   once it has passed that point: at s = 16, 19; at 19, 22, over the smooth edge; at 25, on the
///   cylinder alone, 28, where the point itself gives 22. Flip is 3 the other way.
/// - In a straight line it is the same side. On the plane that is the same. From (19, 0) the point 3
///   away on the cylinder has (1 + 10 sin φ)² + (10 - 10 cos φ)² = 9, so 10 cos φ - sin φ = 9.6 and
///   φ = acos(9.6 / √101) - atan(0.1) = 0.2007, s = 22.007. Between points of the cylinder the chord
///   20 sin(Δφ / 2) is 3: from s = 25 they are 20 asin(0.15) = 3.011 along it to either side.
/// - A curve over both faces, the line at z = 10 and the quarter circle after it, offset 3 toward the
///   same point is z = 13. At z = 25, past the point, it is 28, and the point itself gives 22.
#[test]
fn a_named_side_is_the_same_side_on_every_joined_face() {
    use solidcraft_kernel_api::op_values::OffsetToward;
    let profile = vec![
        Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(20.0, 0.0) },
        Seg2::Arc { center: Vec2::new(20.0, 10.0), radius: 10.0, start: -PI / 2.0, sweep: PI / 2.0 },
    ];
    let sheet = extrude_sheet(&Plane::XY, &[profile], 0.0, 40.0).unwrap();
    let at = |s: f64, z: f64| {
        let phi = (s - 20.0) / 10.0;
        if s <= 20.0 { Vec3::new(s, 0.0, z) } else { Vec3::new(20.0 + 10.0 * phi.det_sin(), 10.0 - 10.0 * phi.det_cos(), z) }
    };
    let turned = [at(5.0, 5.0), at(30.0, 5.0)].map(|on| reverse_faces(&sheet, &[on]).unwrap());
    let toward = Vec3::new(10.0, 0.0, 20.0);
    let point = OffsetToward::Point(toward);
    let cases = [&sheet, &turned[0], &turned[1]].into_iter().enumerate().flat_map(|case| MEASURES.map(|measure| (case, measure)));
    for ((which, body), measure) in cases {
        // where the offsets over the smooth edge and on the cylinder to either side are
        let (over, on, back) = match measure {
            OffsetMeasure::Surface => (22.0, 28.0, 22.0),
            OffsetMeasure::Straight => {
                let chord = 20.0 * 0.15f64.det_asin();
                (20.0 + 10.0 * ((9.6 / 101f64.sqrt()).det_acos() - 0.1f64.det_atan()), 25.0 + chord, 25.0 - chord)
            }
        };
        let offset = |curves: &[(brep::Curve, [f64; 2])], toward: OffsetToward, flip: bool| {
            let face = face_at(body, Vec3::new(10.0, 0.0, 20.0));
            offset_on_face_measured(body, face, OffsetFrom::Curves(curves), 3.0, toward, TOL, flip, measure, true).unwrap()
        };
        let upright = |s: f64| [(brep::Curve::Line { start: at(s, 5.0).into(), end: at(s, 35.0).into() }, [0.0, 1.0])];
        let is_at = |r: &FaceOffset, s: f64| {
            let p: Vec<Vec3> = r.curves.iter().flat_map(|c| points(c, 16)).collect();
            assert!(!p.is_empty() && p.iter().all(|p| p.dist(at(s, p.z)) < 1e-3), "{which} {measure:?}: not at {s}: {r:?}");
        };
        let r = offset(&upright(6.0), point, false);
        is_at(&r, 9.0);
        let side = r.side.unwrap();
        for (s, kept, flipped) in [(6.0, 9.0, 3.0), (16.0, 19.0, 13.0), (19.0, over, 16.0), (25.0, on, back)] {
            let r = offset(&upright(s), OffsetToward::Side(side), false);
            is_at(&r, kept);
            assert_eq!(r.side, Some(side));
            is_at(&offset(&upright(s), OffsetToward::Side(side), true), flipped);
        }
        let r = offset(&upright(25.0), point, false);
        is_at(&r, back);
        assert!(r.side.is_some_and(|there| there != side), "{which}: the point is on the other side now: {r:?}");

        let level = |z: f64| {
            let frame = brep::Frame { origin: [20.0, 10.0, z], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] };
            [
                (brep::Curve::Line { start: at(0.0, z).into(), end: at(20.0, z).into() }, [0.0, 1.0]),
                (brep::Curve::Circle { frame, radius: 10.0 }, [-PI / 2.0, 0.0]),
            ]
        };
        let is_level = |r: &FaceOffset, z: f64| {
            assert!(r.curves.iter().all(|c| points(c, 16).iter().all(|p| (p.z - z).abs() < 1e-3)), "{which} {measure:?}: not at z = {z}: {r:?}");
            let total: f64 = r.curves.iter().map(length).sum();
            assert!((total - (20.0 + 5.0 * PI)).abs() < 2e-3, "{which} {measure:?}: {total} {r:?}");
        };
        let r = offset(&level(10.0), point, false);
        is_level(&r, 13.0);
        let side = r.side.unwrap();
        is_level(&offset(&level(10.0), OffsetToward::Side(side), false), 13.0);
        is_level(&offset(&level(25.0), OffsetToward::Side(side), false), 28.0);
        is_level(&offset(&level(25.0), OffsetToward::Side(side), true), 22.0);
        is_level(&offset(&level(25.0), point, false), 22.0);
    }
}

/// The side a point picks comes back named by the curve's direction, and asked for by that name
/// the offset stays on it wherever the curve goes (#37146): the line x = 20 up z on the sheet
/// y = 0, 5 toward x = 25, is x = 25; the line x = 30, past that point, 5 to the same side is
/// x = 35, where the point itself would give x = 25. Flip goes to the other side of it.
#[test]
fn a_named_side_stays_when_the_curve_moves_past_the_point() {
    use solidcraft_kernel_api::op_values::{CurveSide, OffsetToward};
    let body = plane_strip();
    let line = |x: f64| [(brep::Curve::Line { start: [x, 0.0, 0.0], end: [x, 0.0, 30.0] }, [0.0, 1.0])];
    let at = |x: f64, toward: OffsetToward, flip: bool| {
        let r = offset_on_face_to(&body, 0, OffsetFrom::Curves(&line(x)), 5.0, toward, TOL, flip).unwrap();
        let p = points(&r.curves[0], 16);
        assert!(p.iter().all(|q| (q.x - p[0].x).abs() < 1e-9), "{r:?}");
        (p[0].x, r.side)
    };
    let near = |x: f64, want: f64| assert!((x - want).abs() < 1e-9, "{x} is not {want}");
    let point = OffsetToward::Point(Vec3::new(25.0, 0.0, 15.0));
    let (x, side) = at(20.0, point, false);
    near(x, 25.0);
    let side = side.unwrap();
    let other = if side == CurveSide::Left { CurveSide::Right } else { CurveSide::Left };
    assert_eq!(at(30.0, point, false).1, Some(other), "the line has passed the point");
    near(at(30.0, point, false).0, 25.0);
    for (toward, flip, x) in [(side, false, 35.0), (side, true, 25.0), (other, false, 25.0), (other, true, 35.0)] {
        let (got, reported) = at(30.0, OffsetToward::Side(toward), flip);
        near(got, x);
        assert_eq!(reported, Some(toward), "the side asked for, before the flip");
    }
    // With the point on the line itself the named side still stands; the point alone is refused.
    near(at(25.0, OffsetToward::Side(side), false).0, 30.0);
    assert!(offset_on_face_to(&body, 0, OffsetFrom::Curves(&line(25.0)), 5.0, point, TOL, false).is_err());
    let edge = offset_on_face_to(&body, 0, OffsetFrom::Edge(Vec3::new(0.0, 0.0, 15.0)), 5.0, point, TOL, false).unwrap();
    assert_eq!(edge.side, None, "an edge's offset goes into the face, whatever the point");
}

/// A strip 128 × 0.2 whose top edge is split at x = 2: the point (2, 0) on the bottom edge is
/// 0.2 from the split's vertex but on the bottom edge itself, so the bottom edge is the source.
/// Offset 0.05 into the strip: the line y = 0.05, 128 long (not y = 0.15 from the top piece).
#[test]
fn the_edge_picked_is_the_one_the_point_lies_on_not_a_near_vertex() {
    let outer = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(128.0, 0.0), Vec2::new(128.0, 0.2), Vec2::new(2.0, 0.2), Vec2::new(0.0, 0.2)]);
    let body = patch_region(&Plane::XY, &Region2 { outer, holes: vec![] }).unwrap();
    let r = offset_on_face(&body, 0, OffsetFrom::Edge(Vec3::new(2.0, 0.0, 0.0)), 0.05, Vec3::new(64.0, 0.1, 0.0), TOL).unwrap();
    assert_eq!(r.curves.len(), 1, "{r:?}");
    assert!(points(&r.curves[0], 64).iter().all(|p| (p.y - 0.05).abs() < 1e-9 && p.z.abs() < 1e-9), "{r:?}");
    assert!((length(&r.curves[0]) - 128.0).abs() < 1e-6, "{}", length(&r.curves[0]));
    // The edge's point the link keeps: the pick itself, on the bottom edge.
    assert!(r.edge_at.is_some_and(|p| p.dist(Vec3::new(2.0, 0.0, 0.0)) < 1e-9), "{:?}", r.edge_at);
}

/// The side of a curve is the side the point is on however near it: on the strip the line
/// x = 20 by 12.5 toward a point 0.01 to its right is the line x = 32.5.
#[test]
fn a_side_point_near_the_curve_still_picks_its_side() {
    let body = plane_strip();
    let line = (brep::Curve::Line { start: [20.0, 0.0, 0.0], end: [20.0, 0.0, 30.0] }, [0.0, 1.0]);
    for (toward, x) in [(Vec3::new(20.01, 0.0, 15.0), 32.5), (Vec3::new(19.99, 0.0, 15.0), 7.5)] {
        let r = offset_on_face(&body, 0, OffsetFrom::Curves(std::slice::from_ref(&line)), 12.5, toward, TOL).unwrap();
        assert!(points(&r.curves[0], 16).iter().all(|p| (p.x - x).abs() < 1e-9), "{toward:?} {r:?}");
    }
}

/// A plate 1000 × 20 with a notch over x in [495, 505] down to y = 0.1, above the bottom edge's
/// middle: the bottom edge by 5 is the line y = 5 cut by the notch, x in [0, 495] and [505, 1000]
/// (990 long), not refused for want of room at the edge's middle.
#[test]
fn an_edge_with_a_notch_at_its_middle_offsets_either_side_of_it() {
    let outer = Loop2::polygon(&[
        Vec2::new(0.0, 0.0),
        Vec2::new(1000.0, 0.0),
        Vec2::new(1000.0, 20.0),
        Vec2::new(505.0, 20.0),
        Vec2::new(505.0, 0.1),
        Vec2::new(495.0, 0.1),
        Vec2::new(495.0, 20.0),
        Vec2::new(0.0, 20.0),
    ]);
    let body = patch_region(&Plane::XY, &Region2 { outer, holes: vec![] }).unwrap();
    let r = offset_on_face(&body, 0, OffsetFrom::Edge(Vec3::new(500.0, 0.0, 0.0)), 5.0, Vec3::new(200.0, 10.0, 0.0), TOL).unwrap();
    assert!(r.clipped, "{r:?}");
    assert_eq!(r.curves.len(), 2, "{r:?}");
    for c in &r.curves {
        assert!(points(c, 64).iter().all(|p| (p.y - 5.0).abs() < 1e-9 && !(495.0 + 1e-2..505.0 - 1e-2).contains(&p.x)), "{c:?}");
    }
    let total: f64 = r.curves.iter().map(length).sum();
    assert!((total - 990.0).abs() < 1e-2, "{total}");
}

/// The recovery probes of a partly leaving offset end on the range's own ends: over [-0.1, 0.2]
/// `a + (b - a) * 32 / 32` is 0.20000000000000004, past a spline's interval.
#[test]
fn the_last_recovery_probe_is_the_ranges_own_end() {
    use crate::offset_curve::probe;
    assert_eq!(-0.1 + (0.2 - -0.1) * 32.0 / 32.0, 0.200_000_000_000_000_04);
    assert_eq!(probe([-0.1, 0.2], 0), -0.1);
    assert_eq!(probe([-0.1, 0.2], 32), 0.2);
    assert_eq!(probe([0.0, 1.0], 16), 0.5);
}

#[test]
fn offset_curve_refusals() {
    let body = plane_strip();
    let inside = Vec3::new(20.0, 0.0, 15.0);
    let edge = OffsetFrom::Edge(Vec3::new(0.0, 0.0, 15.0));
    let msg = |r: Result<FaceOffset>| r.unwrap_err().to_string();
    // The strip is 40 wide: 50 leaves it everywhere.
    assert!(msg(offset_on_face(&body, 0, edge, 50.0, inside, TOL)).contains("runs off the face everywhere"));
    assert!(msg(offset_on_face(&body, 0, edge, 0.0, inside, TOL)).contains("positive"));
    assert!(msg(offset_on_face(&body, 0, edge, -1.0, inside, TOL)).contains("positive"));
    assert!(msg(offset_on_face(&body, 0, edge, 5.0, inside, 0.0)).contains("tolerance"));
    assert!(msg(offset_on_face(&body, 0, OffsetFrom::Edge(Vec3::new(20.0, 9.0, 15.0)), 5.0, inside, TOL)).contains("not on an edge"));
    let off = (brep::Curve::Line { start: [20.0, 3.0, 0.0], end: [20.0, 3.0, 30.0] }, [0.0, 1.0]);
    assert!(msg(offset_on_face(&body, 0, OffsetFrom::Curves(std::slice::from_ref(&off)), 5.0, inside, TOL)).contains("not on the face"));
    let on = (brep::Curve::Line { start: [20.0, 0.0, 0.0], end: [20.0, 0.0, 30.0] }, [0.0, 1.0]);
    assert!(
        msg(offset_on_face(&body, 0, OffsetFrom::Curves(std::slice::from_ref(&on)), 5.0, Vec3::new(20.0, 0.0, 3.0), TOL))
            .contains("lies on the curve")
    );
    assert!(msg(offset_on_face(&body, 0, OffsetFrom::Curves(&[]), 5.0, inside, TOL)).contains("no curve"));
    assert!(offset_on_face(&body, 7, edge, 5.0, inside, TOL).is_err());
}

/// Two curves on a 20 mm square, an L from (18, 4) up to (18, 8) and on to (8, 8), offset 5
/// toward (19, 14): the upright piece's offset (x = 23) runs off the square everywhere, the other
/// is the line y = 13 from x = 18 to 8. A piece with no run left is still a cut: `clipped`.
#[test]
fn a_piece_whose_offset_leaves_everywhere_still_says_clipped() {
    let outer = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)]);
    let body = patch_region(&Plane::XY, &Region2 { outer, holes: vec![] }).unwrap();
    let up = (brep::Curve::Line { start: [18.0, 4.0, 0.0], end: [18.0, 8.0, 0.0] }, [0.0, 1.0]);
    let across = (brep::Curve::Line { start: [18.0, 8.0, 0.0], end: [8.0, 8.0, 0.0] }, [0.0, 1.0]);
    let r = offset_on_face(&body, 0, OffsetFrom::Curves(&[up, across]), 5.0, Vec3::new(19.0, 14.0, 0.0), TOL).unwrap();
    assert!(r.clipped, "{r:?}");
    let total: f64 = r.curves.iter().map(length).sum();
    assert!((total - 10.0).abs() < 1e-6, "{total} {r:?}");
    assert!(r.curves.iter().all(|c| points(c, 16).iter().all(|p| (p.y - 13.0).abs() < 1e-9)), "{r:?}");
}

/// The issue's sheet (#34046): a plane x in [0, 20] and a quarter cylinder R10 about (20, 10)
/// tangent to it, 10 up z. From the cylinder's bottom arc the offset 5 up runs on along the
/// plane's bottom edge too, but the picked edge's offset comes first, where it was before the
/// chain (a refresh reuses curve ids by place): the quarter circle at z = 5, its points x >= 20.
#[test]
fn the_picked_edges_offset_comes_first_in_a_chain() {
    let quarter = Seg2::Arc { center: Vec2::new(20.0, 10.0), radius: 10.0, start: -PI / 2.0, sweep: PI / 2.0 };
    let body = extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(20.0, 0.0) }, quarter]], 0.0, 10.0).unwrap();
    let at = Vec3::new(20.0 + 10.0 * (-0.5f64).det_cos(), 10.0 + 10.0 * (-0.5f64).det_sin(), 0.0);
    // the cylinder: the face whose surface holds the point on the arc
    let face = (0..2).find(|&f| crate::iso::FaceTrims::new(&body, f).unwrap().uv_of(at, 1e-6).is_some()).unwrap();
    let r = offset_on_face(&body, face, OffsetFrom::Edge(at), 5.0, Vec3::new(at.x, at.y, 5.0), TOL).unwrap();
    assert_eq!(r.curves.len(), 2, "{r:?}");
    assert!(continued(&r), "{r:?}");
    assert!(points(&r.curves[0], 8).iter().all(|p| p.x >= 20.0 - 1e-6 && (p.z - 5.0).abs() < 1e-3), "{r:?}");
    let total: f64 = r.curves.iter().map(length).sum();
    assert!((total - (20.0 + 5.0 * PI)).abs() < 2e-3, "{total}");
}

/// On the face alone ([`offset_on_face_alone`]) nothing runs on: on the issue's sheet (#34046) the
/// plane's bottom edge offset 5 is the line z = 5 over the plane, 20 long, where the offset that
/// runs on has the quarter circle's 5 π too, and its left edge offset 25 is off the plane, refused,
/// where the one that runs on has a line on the cylinder.
#[test]
fn an_offset_on_the_face_alone_does_not_run_on_across_a_smooth_edge() {
    let quarter = Seg2::Arc { center: Vec2::new(20.0, 10.0), radius: 10.0, start: -PI / 2.0, sweep: PI / 2.0 };
    let body = extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(20.0, 0.0) }, quarter]], 0.0, 10.0).unwrap();
    let on_plane = Vec3::new(10.0, 0.0, 2.0);
    let plane = (0..2).find(|&f| crate::iso::FaceTrims::new(&body, f).unwrap().uv_of(on_plane, 1e-6).is_some()).unwrap();
    let total = |r: &FaceOffset| r.curves.iter().map(length).sum::<f64>();
    let bottom = || OffsetFrom::Edge(Vec3::new(10.0, 0.0, 0.0));
    let on = offset_on_face(&body, plane, bottom(), 5.0, on_plane, TOL).unwrap();
    assert!((total(&on) - (20.0 + 5.0 * PI)).abs() < 2e-3, "{on:?}");
    let r = offset_on_face_alone(&body, plane, bottom(), 5.0, on_plane, TOL, false).unwrap();
    assert_eq!(r.curves.len(), 1, "{r:?}");
    assert!((total(&r) - 20.0).abs() < 1e-9 && !r.clipped && !continued(&r) && r.warnings.is_empty(), "{r:?}");
    assert!(points(&r.curves[0], 16).iter().all(|p| (p.z - 5.0).abs() < 1e-9 && p.y.abs() < 1e-9 && p.x <= 20.0 + 1e-9), "{r:?}");
    let left = || OffsetFrom::Edge(Vec3::new(0.0, 0.0, 5.0));
    assert!(offset_on_face(&body, plane, left(), 25.0, on_plane, TOL).is_ok());
    let off = offset_on_face_alone(&body, plane, left(), 25.0, on_plane, TOL, false);
    assert!(off.as_ref().is_err_and(|e| e.to_string().contains("runs off the face everywhere")), "{off:?}");
}

/// An offset of an offset across a smooth edge (#34046): on the issue's sheet the plane's bottom
/// edge offset 5 runs on round the quarter cylinder (the line z = 5 and the quarter circle R10 at
/// z = 5). Offset again 3 from those curves, toward (10, 0, 9) on the plane, it is the line z = 8
/// (20) and the quarter circle at z = 8 (5 π, the cylinder's rulings its geodesics up), 20 + 5 π
/// in all: the part of the source on the cylinder is offset from there, not refused as off the
/// plane (a saved offset of an offset keeps building where its source now runs on).
#[test]
fn an_offset_of_an_offset_that_runs_on_across_a_smooth_edge_runs_on_too() {
    let quarter = Seg2::Arc { center: Vec2::new(20.0, 10.0), radius: 10.0, start: -PI / 2.0, sweep: PI / 2.0 };
    let body = extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(20.0, 0.0) }, quarter]], 0.0, 10.0).unwrap();
    let on_plane = Vec3::new(10.0, 0.0, 2.0);
    let plane = (0..2).find(|&f| crate::iso::FaceTrims::new(&body, f).unwrap().uv_of(on_plane, 1e-6).is_some()).unwrap();
    let first = offset_on_face(&body, plane, OffsetFrom::Edge(Vec3::new(10.0, 0.0, 0.0)), 5.0, on_plane, TOL).unwrap();
    let total: f64 = first.curves.iter().map(length).sum();
    assert!((total - (20.0 + 5.0 * PI)).abs() < 2e-3, "{total} {first:?}");
    let r = offset_on_face(&body, plane, OffsetFrom::Curves(&first.curves), 3.0, Vec3::new(10.0, 0.0, 9.0), TOL).unwrap();
    let total: f64 = r.curves.iter().map(length).sum();
    assert!((total - (20.0 + 5.0 * PI)).abs() < 4e-3, "{total} {r:?}");
    assert!(r.curves.iter().all(|c| points(c, 16).iter().all(|p| (p.z - 8.0).abs() < 1e-3)), "{r:?}");
    assert_eq!(r.picked, OffsetPiece::Face(plane));
    // the part on the picked plane (x <= 20) comes first, given last too: ids go by place
    assert!(continued(&r), "{r:?}");
    let turned: Vec<_> = first.curves.iter().rev().cloned().collect();
    assert!(points(&turned[0], 8).iter().all(|p| p.x >= 20.0 - 1e-6), "the cylinder's part first: {turned:?}");
    let r = offset_on_face(&body, plane, OffsetFrom::Curves(&turned), 3.0, Vec3::new(10.0, 0.0, 9.0), TOL).unwrap();
    assert!(points(&r.curves[0], 8).iter().all(|p| p.x <= 20.0 + 1e-3), "{r:?}");
    assert!(points(&r.curves[r.curves.len() - 1], 8).iter().all(|p| p.x >= 20.0 - 1e-3), "{r:?}");
}

/// `pieces` says which curves come from past the picked face's own source. The quarter cylinder
/// R10 alone: its bottom arc offset 5 is its own. On the issue's sheet (#34046) the plane's left
/// edge (x = 0) offset 25 has every geodesic run 20 over the plane and 5 on round the cylinder, but
/// from the picked edge alone (its chain stops at the sheet's corners): one line up z at the arc's
/// angle 5 / 10 = 0.5, x = 20 + 10 sin 0.5, 10 long, not continued. (A bottom edge's chain, which
/// is, is in `the_picked_edges_offset_comes_first_in_a_chain`.)
#[test]
fn an_offset_from_the_picked_edge_alone_is_not_continued() {
    let quarter = Seg2::Arc { center: Vec2::new(20.0, 10.0), radius: 10.0, start: -PI / 2.0, sweep: PI / 2.0 };
    let lone = extrude_sheet(&Plane::XY, &[vec![quarter]], 0.0, 10.0).unwrap();
    let at = Vec3::new(20.0 + 10.0 * (-0.5f64).det_cos(), 10.0 + 10.0 * (-0.5f64).det_sin(), 0.0);
    let r = offset_on_face(&lone, 0, OffsetFrom::Edge(at), 5.0, Vec3::new(at.x, at.y, 5.0), TOL).unwrap();
    assert!(!r.curves.is_empty() && !continued(&r), "{r:?}");

    let body = extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(20.0, 0.0) }, quarter]], 0.0, 10.0).unwrap();
    let on_plane = Vec3::new(10.0, 0.0, 5.0);
    let plane = (0..2).find(|&f| crate::iso::FaceTrims::new(&body, f).unwrap().uv_of(on_plane, 1e-6).is_some()).unwrap();
    let r = offset_on_face(&body, plane, OffsetFrom::Edge(Vec3::new(0.0, 0.0, 5.0)), 25.0, on_plane, TOL).unwrap();
    let x = 20.0 + 10.0 * 0.5f64.det_sin();
    assert!(r.curves.iter().all(|c| points(c, 16).iter().all(|p| (p.x - x).abs() < 1e-3)), "{r:?}");
    let total: f64 = r.curves.iter().map(length).sum();
    assert!((total - 10.0).abs() < 2e-3, "{total}");
    assert!(!continued(&r), "{r:?}");
}

/// Carrying on that fails says so and keeps the face's own offset. A plane 200 long (y = 0) runs
/// smoothly through a quarter cylinder R0.25 about (200, 0.25) into the plane x = 200.25, 200 tall.
/// The line on the first plane from (100, 0, 50) to (160, 0, 130), 100 long along (3, 4) / 5, offset
/// 80 toward +x along (4, -3) / 5 is the line (164, 0, 2)-(224, 0, 82) unrolled: it crosses onto the
/// cylinder at x = 200, 3/5 along. The curvature jumps there (the plane's 0 to the cylinder's
/// (3/5)² / 0.25 = 1.44), so no cubic through the kernel's 1025 stations, 0.098 apart, is within
/// 1e-4 of it (an error of about 1.44 · 0.098² / 30 = 5e-4), though every sliver of it is. It stays
/// on the plane, as before #34046, where the offset is straight: (164, 0, 2)-(200, 0, 50), 60 long,
/// with a warning.
#[test]
fn an_offset_that_cannot_be_carried_on_stays_on_its_face_and_says_why() {
    let line = |a: [f64; 2], b: [f64; 2]| Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) };
    let quarter = Seg2::Arc { center: Vec2::new(200.0, 0.25), radius: 0.25, start: -PI / 2.0, sweep: PI / 2.0 };
    let profile = vec![line([0.0, 0.0], [200.0, 0.0]), quarter, line([200.25, 0.25], [200.25, 100.0])];
    let body = extrude_sheet(&Plane::XY, &[profile], 0.0, 200.0).unwrap();
    let toward = Vec3::new(180.0, 0.0, 50.0);
    let plane = (0..3).find(|&f| crate::iso::FaceTrims::new(&body, f).unwrap().uv_of(toward, 1e-6).is_some()).unwrap();
    let source = [(brep::Curve::Line { start: [100.0, 0.0, 50.0], end: [160.0, 0.0, 130.0] }, [0.0, 1.0])];
    let r = offset_on_face(&body, plane, OffsetFrom::Curves(&source), 80.0, toward, TOL).unwrap();
    let total: f64 = r.curves.iter().map(length).sum();
    assert!((total - 60.0).abs() < 1e-3, "{total} {r:?}");
    assert!(r.curves.iter().all(|c| points(c, 16).iter().all(|p| p.y.abs() < 1e-6 && p.x < 200.0 + 1e-3)), "{r:?}");
    assert!(r.clipped, "{r:?}");
    assert_eq!(r.warnings.len(), 1, "{r:?}");
    assert!(r.warnings[0].contains("not carried on across a smooth edge") && r.warnings[0].contains("tolerance"), "{r:?}");
}

/// A piece of the chain that cannot be offset is left out and said. Two coplanar sheets sewn along
/// x = 20: the square A, x and y in [0, 20], and B beside it, whose bottom edge is the quarter
/// circle R3 about (20, 3) up from A's bottom edge, tangent to it. The offset 5 of A's bottom edge
/// is the line y = 5, 20 long; along the arc, 5 is past its radius 3, so it folds over itself.
#[test]
fn a_piece_of_the_chain_that_folds_is_said() {
    let a = patch_region(
        &Plane::XY,
        &Region2 { outer: Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), Vec2::new(20.0, 20.0), Vec2::new(0.0, 20.0)]), holes: vec![] },
    )
    .unwrap();
    let side = |a: [f64; 2], b: [f64; 2]| Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) };
    let arc = Seg2::Arc { center: Vec2::new(20.0, 3.0), radius: 3.0, start: -PI / 2.0, sweep: PI / 2.0 };
    let outer = Loop2 { segs: vec![arc, side([23.0, 3.0], [23.0, 20.0]), side([23.0, 20.0], [20.0, 20.0]), side([20.0, 20.0], [20.0, 0.0])] };
    let b = patch_region(&Plane::XY, &Region2 { outer, holes: vec![] }).unwrap();
    let body = stitch(&[&a, &b], 1e-6).unwrap();
    let on_a = Vec3::new(10.0, 10.0, 0.0);
    // both faces lie on the plane z = 0: A's trims hold the point
    let holds = |f: usize| {
        let trims = crate::iso::FaceTrims::new(&body, f).unwrap();
        trims.uv_of(on_a, 1e-6).is_some_and(|uv| trims.contains(uv, [1e-6; 2]))
    };
    let face = (0..2).find(|&f| holds(f)).unwrap();
    let r = offset_on_face(&body, face, OffsetFrom::Edge(Vec3::new(10.0, 0.0, 0.0)), 5.0, on_a, TOL).unwrap();
    let total: f64 = r.curves.iter().map(length).sum();
    assert!((total - 20.0).abs() < 1e-3 && r.curves.iter().all(|c| points(c, 16).iter().all(|p| (p.y - 5.0).abs() < 1e-6)), "{total} {r:?}");
    assert!(!continued(&r), "{r:?}");
    assert!(r.warnings.iter().any(|w| w.contains("folds over itself")), "{r:?}");
}

/// A stop met anywhere in an offset comes back as a stop, never as an offset with a part missing.
/// On the issue's sheet (#34046), from the plane's bottom edge (its chain runs on along the
/// cylinder's arc) and from that offset's own two curves (the second a part on the joined
/// cylinder): cancelled at any of 32 polls spread over the whole call, the last among them, it is
/// `Stopped`; with a limit on each kernel call's work, from none up, it is `Stopped` until the
/// limit is enough for every call, and then what it is without one. The edge's offset measured
/// straight as well.
#[test]
fn a_stop_in_any_part_of_an_offset_comes_back_as_a_stop() {
    use solidcore_ops::cancel::{self, CancelToken};
    use solidcore_ops::fuel::{self, Fuel};
    let quarter = Seg2::Arc { center: Vec2::new(20.0, 10.0), radius: 10.0, start: -PI / 2.0, sweep: PI / 2.0 };
    let body = extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(20.0, 0.0) }, quarter]], 0.0, 10.0).unwrap();
    let on_plane = Vec3::new(10.0, 0.0, 9.0);
    let plane = (0..2).find(|&f| crate::iso::FaceTrims::new(&body, f).unwrap().uv_of(on_plane, 1e-6).is_some()).unwrap();
    let edge_by = |measure| {
        let from = OffsetFrom::Edge(Vec3::new(10.0, 0.0, 0.0));
        offset_on_face_measured(&body, plane, from, 5.0, on_plane, TOL, false, measure, true)
    };
    let edge = || edge_by(OffsetMeasure::Surface);
    let straight = || edge_by(OffsetMeasure::Straight);
    let first = edge().unwrap();
    assert!(continued(&first), "{first:?}");
    let curves = || offset_on_face(&body, plane, OffsetFrom::Curves(&first.curves), 3.0, on_plane, TOL);
    let calls: [(&str, &dyn Fn() -> Result<FaceOffset>); 3] = [("edge", &edge), ("curves", &curves), ("edge, straight", &straight)];
    let mut lost = Vec::new();
    for (from, call) in calls {
        let whole = call().unwrap();
        assert!(continued(&whole) && whole.warnings.is_empty(), "{from}: {whole:?}");
        let counting = CancelToken::after_polls(u64::MAX);
        assert_eq!(cancel::within(&counting, call).unwrap(), whole, "{from}");
        let polls = counting.polls().unwrap();
        assert!(polls >= 32, "{from}: {polls} polls");
        for i in 1..=32 {
            let at = polls * i / 32;
            let r = cancel::within(&CancelToken::after_polls(at), call);
            if !matches!(r, Err(KernelError::Stopped(_))) {
                lost.push(format!("{from}, cancelled at poll {at} of {polls}: {r:?}"));
            }
        }
        let (mut stopped, mut enough) = (0, false);
        for limit in std::iter::once(0).chain((0..40).map(|i| 1u64 << i)) {
            match fuel::within(Fuel::Limit(limit), call) {
                Err(KernelError::Stopped(_)) => stopped += 1,
                Ok(r) if r == whole => {
                    enough = true;
                    break;
                }
                r => lost.push(format!("{from}, {limit} units a call: {r:?}")),
            }
        }
        if stopped == 0 {
            lost.push(format!("{from}: no limit stopped it"));
        }
        if !enough {
            lost.push(format!("{from}: no limit was enough"));
        }
    }
    assert!(lost.is_empty(), "{} stops lost:\n{}", lost.len(), lost.join("\n"));
}

/// An offset that folds where its source bends more tightly than the distance is made in bounded
/// work (#35320, minutes before). A spline on the plane of the issue's sheet (#34046), 60 tall
/// here, through (2, 12), (9, 21), (16, 30), (18, 31.5) and (19.5, 32) in x and z, its smallest
/// radius 4.4 near (18, 31.5), offset 8 toward (18, 20): it folds, so the runs that stay are
/// searched for and fitted up to where the fold starts, some of their geodesics crossing onto the
/// cylinder. The work is counted in the kernel's polls (a poll a step of each geodesic carried on),
/// the same on every machine: about 84,000, against 6 million with each probe and leg fitted.
#[test]
fn an_offset_that_folds_beside_a_smooth_edge_is_made_in_bounded_work() {
    let quarter = Seg2::Arc { center: Vec2::new(20.0, 10.0), radius: 10.0, start: -PI / 2.0, sweep: PI / 2.0 };
    let body = extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(20.0, 0.0) }, quarter]], 0.0, 60.0).unwrap();
    let toward = Vec3::new(18.0, 0.0, 20.0);
    let plane = (0..2).find(|&f| crate::iso::FaceTrims::new(&body, f).unwrap().uv_of(toward, 1e-6).is_some()).unwrap();
    // the C2 cubic through those points with no curvature at its ends, on their chord lengths
    let end = 26.884647;
    let points = [
        [2.0, 0.0, 12.0],
        [4.396271, 0.0, 14.95412],
        [9.188813, 0.0, 20.862359],
        [13.66872, 0.0, 28.029257],
        [17.660379, 0.0, 31.503025],
        [18.986303, 0.0, 31.861224],
        [19.5, 0.0, 32.0],
    ];
    let knots = vec![0.0, 0.0, 0.0, 0.0, 11.401754, 22.803509, 25.303509, end, end, end, end];
    let source = [(brep::Curve::Spline { knots, points: points.to_vec() }, [0.0, end])];
    let counting = solidcore_ops::cancel::CancelToken::after_polls(u64::MAX);
    let r = solidcore_ops::cancel::within(&counting, || offset_on_face(&body, plane, OffsetFrom::Curves(&source), 8.0, toward, TOL)).unwrap();
    let polls = counting.polls().unwrap();
    assert!(r.clipped && !r.curves.is_empty(), "{r:?}");
    // the reason some of it is missing: a fold, not the outline
    assert!(r.warnings.len() == 1 && r.warnings[0].contains("folds"), "{r:?}");
    assert!(polls <= 500_000, "{polls} polls");
}

/// An offset cut where its geodesics leave a solid with many smooth edges is made in bounded work: the
/// faces they join are read once, not for each of the hundred or so geodesics that look for where it
/// is cut (22 s before). A box of 18 faces, its uprights rounded and its front top edge, most of them
/// joined smoothly round corners that are no plane and no cylinder; a spline on its front, 27.444 to
/// the side of (19.88, 0, 21.13), of which only a short piece in the front's lower left corner is
/// left. Counted in the kernel's own units of work, the same on every machine.
#[test]
fn an_offset_beside_many_smooth_edges_is_made_in_bounded_work() {
    let [l, w, h] = [52.257, 32.684, 38.3];
    let block = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(l, w, h)).unwrap();
    let uprights = [[0.0, 0.0], [0.0, w], [l, 0.0], [l, w]].map(|[x, y]| Vec3::new(x, y, 0.5 * h));
    let posts = fillet(&block, &uprights, 3.724).unwrap();
    let body = fillet(&posts, &[Vec3::new(0.5 * l, 0.0, h)], 2.789).unwrap();
    let through = vec![[32.347, 0.0, 21.986], [21.445, 0.0, 24.893], [28.334, 0.0, 15.144]];
    let source = [(brep::Curve::Spline { knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], points: through }, [0.0, 1.0])];
    let toward = Vec3::new(19.88, 0.0, 21.13);
    let made = |body: &Body| {
        let face = face_at(body, toward);
        solidcore_ops::fuel::counting(|| offset_on_face(body, face, OffsetFrom::Curves(&source), 27.444, toward, 1e-2).unwrap())
    };
    let ((plain, few), (r, units)) = (made(&posts), made(&body));
    println!("units: {few} without the top edge rounded, {units} with it");
    assert!(few <= 16_000 && units <= 16_000, "{few} {units}");
    // the end at the bottom is on both; the other, at the top, is cut off with the rounded edge
    assert_eq!((plain.curves.len(), r.curves.len()), (2, 1), "{plain:?} {r:?}");
    for o in [&plain, &r] {
        assert!(o.clipped && o.warnings.is_empty(), "{o:?}");
        let c = points(o.curves.last().unwrap(), 1);
        assert!(c[0].dist(Vec3::new(3.7239, 0.0, 2.6441)) < 1e-3 && c[1].dist(Vec3::new(5.4382, 0.0, 0.0)) < 2e-3, "{c:?}");
    }
}

/// An offset is not cut on a joined face that rises past its own edges, whose box by them doesn't
/// hold it. A flat sheet, x from -20 to 0 and y from 0 to 40, joined smoothly along x = 0 to a spline
/// face on to x = 40: cubic along x and straight along y between its knots, which are 1 apart where it
/// rises from its flat sides y = 0 and y = 40, along a cubic step 3 t² - 2 t³, to a hill the same
/// from y = 10 to 30. All four of its edges are straight, at z = 0. Of the hill's profile only the middle
/// one of five control points is up, by 2.5, with a weight of 1/2 at x = 20: the hill is 1.25 high
/// there and the same on either side. Offset by the sheet's 20 and half the profile's length, its
/// edge at x = -20 gives one curve, over the hill's top at (20, 20, 1.25) and, along the straight
/// sides, to x = 20.047 at both ends. By the edges' box, all of it more than a hundredth of the
/// body's size (0.72) above z = 0 was cut out.
#[test]
fn an_offset_runs_over_a_joined_face_that_rises_past_its_edges() {
    use crate::sew::{PartEdge, PartFace, PartUse, Parts, assemble};
    let step = |t: f64| t * t * (3.0 - 2.0 * t);
    // each row's y and how far up it is
    let mut rows: Vec<(f64, f64)> = (0..=10).map(|j| f64::from(j) / 10.0).flat_map(|t| [(10.0 * t, step(t)), (40.0 - 10.0 * t, step(t))]).collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    let u_knots = vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0];
    let v_knots: Vec<f64> = [0.0].into_iter().chain(rows.iter().map(|(y, _)| y / 40.0)).chain([1.0]).collect();
    // at these x the five control points run evenly along it
    let profile = [[0.0, 0.0], [20.0 / 3.0, 0.0], [20.0, 2.5], [100.0 / 3.0, 0.0], [40.0, 0.0]];
    let net: Vec<Vec<[f64; 3]>> = profile.map(|[x, z]| rows.iter().map(|&(y, up)| [x, y, z * up]).collect()).to_vec();
    let vertices: Vec<[f64; 3]> =
        [[-20.0, 0.0], [0.0, 0.0], [0.0, 40.0], [-20.0, 40.0], [40.0, 0.0], [40.0, 40.0]].map(|[x, y]| [x, y, 0.0]).to_vec();
    let edges = [[0, 1], [1, 2], [2, 3], [3, 0], [1, 4], [4, 5], [5, 2]]
        .map(|[a, b]: [u32; 2]| PartEdge {
            nurbs: None,
            curve: brep::Curve::Line { start: vertices[a as usize], end: vertices[b as usize] },
            interval: [0.0, 1.0],
            vertices: [a, b],
        })
        .into_iter()
        .collect();
    let flat = brep::Surface::Plane { origin: [0.0; 3], u_axis: [1.0, 0.0, 0.0], v_axis: [0.0, 1.0, 0.0] };
    let hill = brep::Surface::Spline { u_knots: u_knots.clone(), v_knots, points: net };
    let around = |edges: [(u32, bool); 4]| vec![Vec::from(edges.map(|(edge, forward)| PartUse { edge, forward, given: None }))];
    let faces = vec![
        PartFace { surface: flat, forward: true, loops: around([(0, true), (1, true), (2, true), (3, true)]) },
        PartFace { surface: hill, forward: true, loops: around([(4, true), (5, true), (6, true), (1, false)]) },
    ];
    let body = Body::from_record(assemble(Parts { vertices, edges, faces, tolerance: 1e-7 }, false).unwrap().brep).unwrap();
    let profile = brep::Curve::Spline { knots: u_knots, points: profile.map(|[x, z]| [x, 0.0, z]).to_vec() };
    let half = length(&(profile, [0.0, 0.5]));
    assert!((half - 20.0468).abs() < 1e-4, "{half}");
    let on = Vec3::new(-10.0, 20.0, 0.0);
    let r = offset_on_face(&body, face_at(&body, on), OffsetFrom::Edge(Vec3::new(-20.0, 20.0, 0.0)), 20.0 + half, on, 1e-2).unwrap();
    assert!(!r.clipped && r.curves.len() == 1 && r.warnings.is_empty(), "{r:?}");
    assert!(same_ends(ends(&r.curves[0]), Vec3::new(half, 0.0, 0.0), Vec3::new(half, 40.0, 0.0), 1e-3), "{r:?}");
    let top = Vec3::new(20.0, 20.0, 1.25);
    assert!(points(&r.curves[0], 4000).iter().any(|p| p.dist(top) < 2e-2), "{r:?}");
}

/// The offset of what is picked is refused where none of its own is left, whatever runs on from it
/// (#34046), as a face alone refuses it. Two coplanar sheets sewn along x = 20: A, x in [0, 20] and
/// y in [0, 5], and B, x in [20, 40] and y in [0, 20], whose bottom edges run on into each other.
/// From A's, 3 up, the offset is the line y = 3 over both, 20 on each; 8 up it is off A everywhere,
/// though B's, the line y = 8, is there. From B's edge that is the picked one's own, and stays.
#[test]
fn an_offset_with_nothing_left_of_the_picked_edges_own_is_refused() {
    let patch = |corners: &[[f64; 2]]| {
        let corners: Vec<Vec2> = corners.iter().map(|p| Vec2::new(p[0], p[1])).collect();
        patch_region(&Plane::XY, &Region2 { outer: Loop2::polygon(&corners), holes: vec![] }).unwrap()
    };
    let a = patch(&[[0.0, 0.0], [20.0, 0.0], [20.0, 5.0], [0.0, 5.0]]);
    let b = patch(&[[20.0, 0.0], [40.0, 0.0], [40.0, 20.0], [20.0, 20.0], [20.0, 5.0]]);
    let body = stitch(&[&a, &b], 1e-6).unwrap();
    let holding = |p: Vec3| {
        let holds = |f: usize| {
            let trims = crate::iso::FaceTrims::new(&body, f).unwrap();
            trims.uv_of(p, 1e-6).is_some_and(|uv| trims.contains(uv, [1e-6; 2]))
        };
        (0..2).find(|&f| holds(f)).unwrap()
    };
    let from = |x: f64, distance: f64| {
        let on = Vec3::new(x, 2.0, 0.0);
        offset_on_face(&body, holding(on), OffsetFrom::Edge(Vec3::new(x, 0.0, 0.0)), distance, on, TOL)
    };
    let both = from(10.0, 3.0).unwrap();
    assert!(continued(&both), "{both:?}");
    let total: f64 = both.curves.iter().map(length).sum();
    assert!((total - 40.0).abs() < 1e-3, "{total} {both:?}");
    let e = from(10.0, 8.0).unwrap_err().to_string();
    assert!(e.contains("runs off the face everywhere"), "{e}");
    let own = from(30.0, 8.0).unwrap();
    assert!(!continued(&own), "{own:?}");
    let total: f64 = own.curves.iter().map(length).sum();
    assert!((total - 20.0).abs() < 1e-3, "{total} {own:?}");
}

/// The plane z = 0 patch of the polygon `corners`.
fn flat(corners: &[[f64; 2]]) -> Body {
    let corners: Vec<Vec2> = corners.iter().map(|p| Vec2::new(p[0], p[1])).collect();
    patch_region(&Plane::XY, &Region2 { outer: Loop2::polygon(&corners), holes: vec![] }).unwrap()
}

/// The face of `body` within whose trims `p` lies.
fn face_at(body: &Body, p: Vec3) -> usize {
    let holds = |f: usize| {
        let trims = crate::iso::FaceTrims::new(body, f).unwrap();
        trims.uv_of(p, 1e-6).is_some_and(|uv| trims.contains(uv, [1e-6; 2]))
    };
    (0..body.record().faces.len()).find(|&f| holds(f)).unwrap()
}

/// A piece of the source gives no curve where its offset only touches the faces beside it. Three
/// coplanar sheets in a row, 20 wide each: L and R, 20 tall, and M between them, 5 tall, their
/// bottom edges one line. Offset 8 up, L's and R's edges give the line y = 8 over each, 20 long.
/// M's is off M everywhere, and at both its ends, where a geodesic runs up beside L or R within the
/// reading of a point as on them, there is no curve and no stop at y = 8. From M's edge nothing of
/// its own is left: refused.
#[test]
fn a_piece_between_two_others_that_only_touches_them_gives_no_curve() {
    let l = flat(&[[0.0, 0.0], [20.0, 0.0], [20.0, 5.0], [20.0, 20.0], [0.0, 20.0]]);
    let m = flat(&[[20.0, 0.0], [40.0, 0.0], [40.0, 5.0], [20.0, 5.0]]);
    let r = flat(&[[40.0, 0.0], [60.0, 0.0], [60.0, 20.0], [40.0, 20.0], [40.0, 5.0]]);
    let body = stitch(&[&l, &m, &r], 1e-6).unwrap();
    let from = |x: f64| {
        let on = Vec3::new(x, 2.0, 0.0);
        offset_on_face(&body, face_at(&body, on), OffsetFrom::Edge(Vec3::new(x, 0.0, 0.0)), 8.0, on, TOL)
    };
    for (x, first, second) in [(10.0, 0.0, 40.0), (50.0, 40.0, 0.0)] {
        let o = from(x).unwrap();
        assert_eq!(o.curves.len(), 2, "{o:?}");
        assert_eq!(o.pieces[0], OffsetPiece::Picked, "{o:?}");
        assert!(matches!(o.pieces[1], OffsetPiece::Edge(_)), "{o:?}");
        for (c, x0) in o.curves.iter().zip([first, second]) {
            assert!(same_ends(ends(c), Vec3::new(x0, 8.0, 0.0), Vec3::new(x0 + 20.0, 8.0, 0.0), 1e-6), "{o:?}");
        }
        assert!(o.clipped && o.stopped_at.iter().all(|p| p.y.abs() < 1e-9), "{o:?}");
    }
    let e = from(30.0).unwrap_err().to_string();
    assert!(e.contains("runs off the face everywhere"), "{e}");
}

/// The same beside a curved face. The issue's sheet (#34046) 5 tall, the plane x in [0, 20] and the
/// quarter cylinder R10 tangent to it, with the cylinder alone going on up to 20. Offset 8 up, the
/// plane's bottom edge has nothing of its own left, whatever its end does beside the cylinder:
/// refused. The cylinder's bottom arc is the quarter circle at z = 8, 5 π long, all its own.
#[test]
fn a_piece_that_only_touches_a_curved_face_gives_no_curve() {
    let quarter = Seg2::Arc { center: Vec2::new(20.0, 10.0), radius: 10.0, start: -PI / 2.0, sweep: PI / 2.0 };
    let line = Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(20.0, 0.0) };
    let low = extrude_sheet(&Plane::XY, &[vec![line, quarter]], 0.0, 5.0).unwrap();
    let high = extrude_sheet(&Plane::XY, &[vec![quarter]], 5.0, 20.0).unwrap();
    let body = stitch(&[&low, &high], 1e-6).unwrap();
    let on_plane = Vec3::new(10.0, 0.0, 2.0);
    let e = offset_on_face(&body, face_at(&body, on_plane), OffsetFrom::Edge(Vec3::new(10.0, 0.0, 0.0)), 8.0, on_plane, TOL);
    let e = e.unwrap_err().to_string();
    assert!(e.contains("runs off the face everywhere"), "{e}");
    let round = |z: f64| Vec3::new(20.0 + 10.0 * (-0.5f64).det_cos(), 10.0 + 10.0 * (-0.5f64).det_sin(), z);
    let o = offset_on_face(&body, face_at(&body, round(2.0)), OffsetFrom::Edge(round(0.0)), 8.0, round(2.0), TOL).unwrap();
    assert!(!continued(&o), "{o:?}");
    assert!(o.curves.iter().all(|c| points(c, 16).iter().all(|p| (p.z - 8.0).abs() < 1e-3)), "{o:?}");
    let total: f64 = o.curves.iter().map(length).sum();
    assert!((total - 5.0 * PI).abs() < 2e-3, "{total} {o:?}");
}

/// What the picked face gives alone is kept, however short: nothing main offsets is refused. The
/// triangle (0, 0), (20, 0), (10, 10), alone and with a square sewn on below it. The line y = 1 from
/// x = 5 to 15, offset up to 1e-5 below the apex, is on the triangle for 2e-5 about x = 10, widened
/// by the reading of its sides (about 1e-4 in all): shorter than the tolerance 1e-3, and there.
#[test]
fn a_short_piece_the_face_has_alone_is_kept_beside_a_joined_face() {
    let a = flat(&[[0.0, 0.0], [20.0, 0.0], [10.0, 10.0]]);
    let b = flat(&[[0.0, -10.0], [20.0, -10.0], [20.0, 0.0], [0.0, 0.0]]);
    let joined = stitch(&[&a, &b], 1e-6).unwrap();
    let source = [(brep::Curve::Line { start: [5.0, 1.0, 0.0], end: [15.0, 1.0, 0.0] }, [0.0, 1.0])];
    let toward = Vec3::new(10.0, 5.0, 0.0);
    for body in [&a, &joined] {
        let o = offset_on_face(body, face_at(body, toward), OffsetFrom::Curves(&source), 9.0 - 1e-5, toward, 1e-3).unwrap();
        assert_eq!((o.curves.len(), &o.pieces[..]), (1, &[OffsetPiece::Picked][..]), "{o:?}");
        assert!(o.clipped && length(&o.curves[0]) < 1e-3, "{o:?}");
        assert!(points(&o.curves[0], 4).iter().all(|p| p.dist(Vec3::new(10.0, 10.0, 0.0)) < 1e-3), "{o:?}");
    }
}

/// The same with an arc, whose offset has the parameters of the kernel's form of it (its degrees)
/// and not the arc's own. The circle R15 about (10, -10) from 4.83 to 5.17, its frame turned so that
/// it is at its top, (10, 5), at 5: its offset 5 - 1e-5 up is the circle R19.99999, whose top is 1e-5
/// below the apex, there where the source is halfway. Read as the arc's own, the 286.48 its middle
/// has (5 in degrees) is 45 turns and 3.74, (24.3, -5.5), off the triangle. Alone and sewn on, and
/// with the arc as a rational spline (its middle point where the ends' tangents meet, 15 / cos 0.17
/// from the centre, its weight cos 0.17), whose offset has its own parameters.
#[test]
fn a_short_piece_of_an_arcs_offset_is_kept_beside_a_joined_face() {
    let a = flat(&[[0.0, 0.0], [20.0, 0.0], [10.0, 10.0]]);
    let b = flat(&[[0.0, -10.0], [20.0, -10.0], [20.0, 0.0], [0.0, 0.0]]);
    let joined = stitch(&[&a, &b], 1e-6).unwrap();
    let turn = PI / 2.0 - 5.0;
    let frame =
        brep::Frame { origin: [10.0, -10.0, 0.0], x_axis: [turn.det_cos(), turn.det_sin(), 0.0], y_axis: [-turn.det_sin(), turn.det_cos(), 0.0] };
    let (half, w) = (0.17f64, 0.17f64.det_cos());
    let (x, y) = (15.0 * half.det_sin(), 15.0 * w - 10.0);
    let spline = brep::Curve::RationalSpline {
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        homogeneous: vec![[10.0 + x, y, 0.0, 1.0], [10.0 * w, 15.0 - 10.0 * w, 0.0, w], [10.0 - x, y, 0.0, 1.0]],
    };
    let arc = brep::Curve::Circle { frame, radius: 15.0 };
    let toward = Vec3::new(10.0, 8.0, 0.0);
    for (kind, source) in [("arc", [(arc, [5.0 - half, 5.0 + half])]), ("spline", [(spline, [0.0, 1.0])])] {
        for (name, body) in [("alone", &a), ("joined", &joined)] {
            let o = offset_on_face(body, face_at(body, toward), OffsetFrom::Curves(&source), 5.0 - 1e-5, toward, 1e-3)
                .unwrap_or_else(|e| panic!("{kind} {name}: {e}"));
            assert_eq!((o.curves.len(), &o.pieces[..]), (1, &[OffsetPiece::Picked][..]), "{o:?}");
            assert!(o.clipped && length(&o.curves[0]) < 1e-3, "{o:?}");
            assert!(points(&o.curves[0], 4).iter().all(|p| p.dist(Vec3::new(10.0, 10.0, 0.0)) < 1e-3), "{o:?}");
            let halfway = |[from, to, whole]: &[f64; 3]| (from / whole - 0.5).abs() < 1e-3 && (to / whole - 0.5).abs() < 1e-3;
            assert!(o.spans.iter().all(|s| s.as_ref().is_some_and(halfway)), "{o:?}");
        }
    }
}

/// An arc whose offset runs off the face between its ends is cut there, not refused. The arc R20 from
/// 0.3 either side of its top (16, 10), on the rectangle 40 × 20: 11 up it is the circle R31 about
/// (16, -10), over the top side y = 20 up to acos(30 / 31) = 0.254688 either side, and on the face
/// from there to its ends, 31 (0.3 - 0.254688) = 1.40467 each. The kernel doesn't take every sliver of
/// a circle, which the search for where the geodesics stay asks for. Alone and with a square sewn on.
#[test]
fn an_arc_whose_offset_runs_off_between_its_ends_is_cut_there() {
    let a = flat(&[[0.0, 0.0], [40.0, 0.0], [40.0, 20.0], [0.0, 20.0]]);
    let b = flat(&[[0.0, -10.0], [40.0, -10.0], [40.0, 0.0], [0.0, 0.0]]);
    let joined = stitch(&[&a, &b], 1e-6).unwrap();
    let frame = brep::Frame { origin: [16.0, -10.0, 0.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] };
    let source = [(brep::Curve::Circle { frame, radius: 20.0 }, [PI / 2.0 - 0.3, PI / 2.0 + 0.3])];
    let toward = Vec3::new(16.0, 15.0, 0.0);
    for (name, body) in [("alone", &a), ("joined", &joined)] {
        let o =
            offset_on_face(body, face_at(body, toward), OffsetFrom::Curves(&source), 11.0, toward, 1e-3).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(o.clipped && o.curves.len() == 2, "{name}: {o:?}");
        for c in &o.curves {
            assert!((length(c) - 1.40467).abs() < 5e-3, "{name}: {} {o:?}", length(c));
            assert!(points(c, 8).iter().all(|p| (p.dist(Vec3::new(16.0, -10.0, 0.0)) - 31.0).abs() < 2e-3 && p.y < 20.0 + 1e-3), "{name}: {o:?}");
        }
    }
}

/// Where along its source each curve comes from. The quarter circle R10, 5 π = 15.707963 long, about
/// the corner (0, 0) of a face whose outline runs from (20, 0) up x = 20 to the ray y = x / 2, in
/// along the ray to 12 from the corner, (10.7331, 5.3666), and straight to (0, 16). Offset 5 out, the
/// circle R15 is on it from y = 0 up to the ray, 10 atan(1 / 2) = 4.636476 of the source; and from the
/// slanted side to x = 0. That side is y = 16 - 0.990712 x, on the circle at (1.046250, 14.963467),
/// atan(1.046250 / 14.963467) = 0.069806 short of the quarter's end: from 15.009903 on. A source of
/// two curves, two parts 3 √2 long of the line x + y = 12 over the square [0, 10]², neither cut: the
/// second's comes after the first's.
#[test]
fn each_curve_says_where_along_its_source_it_comes_from() {
    let near = |spans: &[Option<[f64; 3]>], at: &[[f64; 3]], by: f64| {
        let known: Vec<[f64; 3]> = spans.iter().copied().map(Option::unwrap).collect();
        assert_eq!(known.len(), at.len(), "{spans:?}");
        assert!(known.iter().flatten().zip(at.iter().flatten()).all(|(a, b)| (a - b).abs() < by), "{spans:?} {at:?}");
    };
    let (c, s) = (2.0 / 5.0f64.sqrt(), 1.0 / 5.0f64.sqrt());
    let body = flat(&[[0.0, 0.0], [20.0, 0.0], [20.0, 10.0], [12.0 * c, 12.0 * s], [0.0, 16.0]]);
    let frame = brep::Frame { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] };
    let source = [(brep::Curve::Circle { frame, radius: 10.0 }, [0.0, PI / 2.0])];
    let o = offset_on_face(&body, 0, OffsetFrom::Curves(&source), 5.0, Vec3::new(16.0, 3.0, 0.0), TOL).unwrap();
    near(&o.spans, &[[0.0, 4.636476, 5.0 * PI], [15.009903, 5.0 * PI, 5.0 * PI]], 1e-3);
    let square = flat(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]);
    let line = |x: f64| (brep::Curve::Line { start: [x, 12.0 - x, 0.0], end: [x - 3.0, 15.0 - x, 0.0] }, [0.0, 1.0]);
    let o = offset_on_face(&square, 0, OffsetFrom::Curves(&[line(9.0), line(5.5)]), 1.0, Vec3::new(3.0, 3.0, 0.0), TOL).unwrap();
    let l = 3.0 * 2.0f64.sqrt();
    near(&o.spans, &[[0.0, l, 2.0 * l], [l, 2.0 * l, 2.0 * l]], 1e-9);
}

/// Where along its source a curve comes from is told in mm along it, whatever its parameter does. The
/// line y = 1 from x = 0 to 10 as a quadratic spline with its middle point at x = 1, x = 2 t + 8 t²,
/// or at x = 9, x = 18 t - 8 t², or as a line: on a face whose top is at y = 2 but for a tooth from
/// x = 2.08 to 3, offset 2 up only the tooth's part is on it, from 2.08 to 3 of 10. The parameters
/// there are 0.4 and 0.5 of the first, 0.122 and 0.181 of the second.
#[test]
fn a_curve_says_where_it_comes_from_in_mm_whatever_the_sources_parameter() {
    let body = flat(&[[0.0, 0.0], [10.0, 0.0], [10.0, 2.0], [3.0, 2.0], [3.0, 5.0], [2.08, 5.0], [2.08, 2.0], [0.0, 2.0]]);
    let spline =
        |x: f64| brep::Curve::Spline { knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], points: vec![[0.0, 1.0, 0.0], [x, 1.0, 0.0], [10.0, 1.0, 0.0]] };
    let line = brep::Curve::Line { start: [0.0, 1.0, 0.0], end: [10.0, 1.0, 0.0] };
    for source in [spline(1.0), spline(9.0), line] {
        let source = [(source, [0.0, 1.0])];
        let o = offset_on_face(&body, 0, OffsetFrom::Curves(&source), 2.0, Vec3::new(2.5, 4.0, 0.0), TOL).unwrap();
        assert_eq!(o.spans.len(), 1, "{o:?}");
        let at = o.spans[0].unwrap();
        assert!(at.iter().zip([2.08, 3.0, 10.0]).all(|(a, b)| (a - b).abs() < 1e-3), "{at:?} {source:?}");
    }
}

/// An edge is read along its face's loop, whichever way its curve runs. Two sheets sewn along x = 20,
/// from (20, 0) to (20, 20), their tops falling 10 over the 20 to either side: offset 10 from that
/// edge into each, the curve goes up from y = 0 to 15, where the top cuts it. The loops run along the
/// edge opposite ways, up for one sheet and down for the other: 0 to 15 of 20, and 5 to 20. The
/// edge's curve runs with one of them, so just one says its larger end first.
#[test]
fn an_edges_curves_lie_along_it_as_its_faces_loop_runs() {
    let a = flat(&[[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 10.0]]);
    let b = flat(&[[20.0, 0.0], [40.0, 0.0], [40.0, 10.0], [20.0, 20.0]]);
    let body = stitch(&[&a, &b], 1e-6).unwrap();
    let mut spans: Vec<[f64; 3]> = [10.0, 30.0]
        .into_iter()
        .map(|x| {
            let on = Vec3::new(x, 5.0, 0.0);
            let o = offset_on_face(&body, face_at(&body, on), OffsetFrom::Edge(Vec3::new(20.0, 8.0, 0.0)), 10.0, on, TOL).unwrap();
            assert_eq!(o.pieces[0], OffsetPiece::Picked, "{o:?}");
            o.spans[0].unwrap()
        })
        .collect();
    assert_eq!(spans.iter().filter(|[from, to, _]| from > to).count(), 1, "{spans:?}");
    spans.iter_mut().for_each(|[from, to, _]| (*from, *to) = (from.min(*to), from.max(*to)));
    spans.sort_by(|a, b| a[0].total_cmp(&b[0]));
    let at = [0.0, 15.0, 20.0, 5.0, 20.0, 20.0];
    assert!(spans.iter().flatten().zip(at).all(|(span, at)| (span - at).abs() < 1e-3), "{spans:?}");
}

/// A source curve on a joined face that only touches the picked one is offset whole from its own.
/// Two coplanar squares sewn along x = 20, 20 wide each. The line y = 3 over the second starts on
/// the seam, within the first one's reading; picked on the first and offset 2 up it is the one line
/// y = 5 from x = 20 to 40, of the second face, with no piece of the first's.
#[test]
fn a_source_that_only_touches_the_picked_face_is_offset_whole_from_its_own() {
    let a = flat(&[[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]]);
    let b = flat(&[[20.0, 0.0], [40.0, 0.0], [40.0, 20.0], [20.0, 20.0]]);
    let body = stitch(&[&a, &b], 1e-6).unwrap();
    let (picked, other) = (face_at(&body, Vec3::new(10.0, 10.0, 0.0)), face_at(&body, Vec3::new(30.0, 10.0, 0.0)));
    let source = [(brep::Curve::Line { start: [20.0, 3.0, 0.0], end: [40.0, 3.0, 0.0] }, [0.0, 1.0])];
    let o = offset_on_face(&body, picked, OffsetFrom::Curves(&source), 2.0, Vec3::new(30.0, 10.0, 0.0), TOL).unwrap();
    assert_eq!((o.curves.len(), &o.pieces[..]), (1, &[OffsetPiece::Face(other)][..]), "{o:?}");
    assert!(same_ends(ends(&o.curves[0]), Vec3::new(20.0, 5.0, 0.0), Vec3::new(40.0, 5.0, 0.0), 1e-6), "{o:?}");
}

/// Tolerances whose reading past x = 20, 20 - (20 - t), rounds to either side of t.
const ROUNDED: [f64; 5] = [9e-5, 1e-4, 1.1e-4, 1.5e-4, 2e-4];

/// A touch as long as the reading itself is left out, whichever way its length rounds. A solid 20
/// tall whose front, corner and right side are smooth: the profile (0, 0)-(20, 0), the quarter
/// circle R10 about (20, 10), (30, 10)-(30, 30), (0, 30). Its front is notched from the top down to
/// z = 5, from x = 8 to 20, where the corner starts. The front's bottom edge offset 8 up, over the
/// notch, is the front's own from x = 0 to 8, 8 long, and has nothing at x = 20, though it reads as
/// on the corner for one reading before it. The corner's and the side's edges give 5 π and 20.
/// Notched from x = -1 the front has nothing of its own left: refused.
#[test]
fn a_touch_as_long_as_the_reading_is_left_out_however_it_rounds() {
    let line = |a: [f64; 2], b: [f64; 2]| Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) };
    let segs = vec![
        line([0.0, 0.0], [20.0, 0.0]),
        Seg2::Arc { center: Vec2::new(20.0, 10.0), radius: 10.0, start: -PI / 2.0, sweep: PI / 2.0 },
        line([30.0, 10.0], [30.0, 30.0]),
        line([30.0, 30.0], [0.0, 30.0]),
        line([0.0, 30.0], [0.0, 0.0]),
    ];
    let block = extrude(&Plane::XY, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], 0.0, 20.0).unwrap().remove(0);
    let notched = |from: f64| {
        let notch = box_solid(Vec3::new(from, -5.0, 5.0), Vec3::new(20.0, 5.0, 25.0)).unwrap();
        boolean(&block, &notch, BoolOp::Cut).unwrap().unwrap()
    };
    let on = Vec3::new(4.0, 0.0, 2.0);
    let offset =
        |body: &Body, tolerance: f64| offset_on_face(body, face_at(body, on), OffsetFrom::Edge(Vec3::new(4.0, 0.0, 0.0)), 8.0, on, tolerance);
    let (some, none) = (notched(8.0), notched(-1.0));
    for tolerance in ROUNDED {
        let o = offset(&some, tolerance).unwrap();
        assert_eq!(o.pieces.iter().filter(|p| **p == OffsetPiece::Picked).count(), 1, "{tolerance}: {o:?}");
        assert_eq!(o.pieces[0], OffsetPiece::Picked, "{tolerance}: {o:?}");
        assert!(same_ends(ends(&o.curves[0]), Vec3::new(0.0, 0.0, 8.0), Vec3::new(8.0, 0.0, 8.0), 1e-3), "{tolerance}: {o:?}");
        let onward: f64 = o.curves[1..].iter().map(length).sum();
        assert!((onward - (5.0 * PI + 20.0)).abs() < 1e-3, "{tolerance}: {onward} {o:?}");
        // it stops where the notch cuts it and at the chain's two ends, not beside the corner
        assert!(o.stopped_at.iter().all(|p| p.dist(Vec3::new(20.0, 0.0, 8.0)) > 1.0), "{tolerance}: {o:?}");
        let e = offset(&none, tolerance).unwrap_err().to_string();
        assert!(e.contains("runs off the face everywhere"), "{tolerance}: {e}");
    }
}

/// The same of a source curve. The issue's sheet (#34046) 20 tall, the plane x in [0, 20] and the
/// quarter cylinder R10 tangent to it. The line z = 3 over the plane ends on the seam, where it
/// reads as on the cylinder for one reading; picked on the cylinder and offset 2 up it is the one
/// line z = 5 from x = 0 to 20, the plane's, with no piece of the cylinder's.
#[test]
fn a_source_that_touches_a_curved_face_for_the_reading_is_offset_whole() {
    let quarter = Seg2::Arc { center: Vec2::new(20.0, 10.0), radius: 10.0, start: -PI / 2.0, sweep: PI / 2.0 };
    let line = Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(20.0, 0.0) };
    let body = extrude_sheet(&Plane::XY, &[vec![line, quarter]], 0.0, 20.0).unwrap();
    let toward = Vec3::new(20.0 + 10.0 * (-0.5f64).det_cos(), 10.0 + 10.0 * (-0.5f64).det_sin(), 12.0);
    let (picked, plane) = (face_at(&body, toward), face_at(&body, Vec3::new(10.0, 0.0, 10.0)));
    let source = [(brep::Curve::Line { start: [0.0, 0.0, 3.0], end: [20.0, 0.0, 3.0] }, [0.0, 1.0])];
    for tolerance in ROUNDED {
        let o = offset_on_face(&body, picked, OffsetFrom::Curves(&source), 2.0, toward, tolerance).unwrap();
        assert_eq!((o.curves.len(), &o.pieces[..]), (1, &[OffsetPiece::Face(plane)][..]), "{tolerance}: {o:?}");
        assert!(same_ends(ends(&o.curves[0]), Vec3::new(0.0, 0.0, 5.0), Vec3::new(20.0, 0.0, 5.0), 1e-6), "{tolerance}: {o:?}");
    }
}

/// A short part of a source that no other face has is offset, not taken for a touch. Two coplanar
/// squares sewn along x = 20, 20 wide each, and the line y = 3 from x = 19.985 to 40, picked on the
/// second and offset 2 up at the tolerance 0.01: 0.015 of it is on the first, between one and two
/// readings of a point as on a face (0.01) long. The offset is y = 5 over all of it, 20.015 long, the
/// second's part first, with nothing cut. The same of a part shorter than one reading: the line from
/// x = 10 to 20.008, picked on the first, has 0.008 on the second, and its offset is 10.008 long.
#[test]
fn a_short_part_of_a_source_on_a_joined_face_is_offset_too() {
    let a = flat(&[[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]]);
    let b = flat(&[[20.0, 0.0], [40.0, 0.0], [40.0, 20.0], [20.0, 20.0]]);
    let body = stitch(&[&a, &b], 1e-6).unwrap();
    let (first, second) = (face_at(&body, Vec3::new(10.0, 10.0, 0.0)), face_at(&body, Vec3::new(30.0, 10.0, 0.0)));
    for (from, to, picked, other, x) in [(19.985, 40.0, second, first, 30.0), (10.0, 20.008, first, second, 10.0)] {
        let source = [(brep::Curve::Line { start: [from, 3.0, 0.0], end: [to, 3.0, 0.0] }, [0.0, 1.0])];
        let o = offset_on_face(&body, picked, OffsetFrom::Curves(&source), 2.0, Vec3::new(x, 10.0, 0.0), 0.01).unwrap();
        assert_eq!(o.pieces, [OffsetPiece::Picked, OffsetPiece::Face(other)], "{o:?}");
        assert!(!o.clipped && o.warnings.is_empty(), "{o:?}");
        let total: f64 = o.curves.iter().map(length).sum();
        assert!((total - (to - from)).abs() < 1e-6, "{total} {o:?}");
        assert!(o.curves.iter().all(|c| points(c, 4).iter().all(|p| (p.y - 5.0).abs() < 1e-6)), "{o:?}");
    }
}

/// A source curve is parted between two curved faces at their shared edge, not where the picked
/// one's reading ends past it. A half cylinder R10 about (20, 10), 20 tall, of two quarter faces that
/// meet along the ruling through (30, 10). The arc at z = 3 round it, from the first face's far side
/// or from 0.0015 rad (0.015 long) before the ruling, to the second's far side, offset 2 up at the
/// tolerance 0.01 with either face picked: the arcs at z = 5, 10 long per radian, that meet on the
/// ruling at (30, 10, 5). The 0.015 is longer than the reading (0.01), so it is not lost.
#[test]
fn a_source_over_two_curved_faces_is_parted_at_their_shared_edge() {
    // Sewn from two sheets: extruded together, two arcs of one circle make one face.
    let quarter = |start: f64| {
        let arc = Seg2::Arc { center: Vec2::new(20.0, 10.0), radius: 10.0, start, sweep: PI / 2.0 };
        extrude_sheet(&Plane::XY, &[vec![arc]], 0.0, 20.0).unwrap()
    };
    let body = stitch(&[&quarter(-PI / 2.0), &quarter(0.0)], 1e-6).unwrap();
    // the point at `t` round from the first face's far side, the ruling they share at π / 2
    let round = |t: f64, z: f64| Vec3::new(20.0 + 10.0 * t.det_sin(), 10.0 - 10.0 * t.det_cos(), z);
    let frame = brep::Frame { origin: [20.0, 10.0, 3.0], x_axis: [0.0, -1.0, 0.0], y_axis: [1.0, 0.0, 0.0] };
    let (first, second) = (face_at(&body, round(0.8, 3.0)), face_at(&body, round(2.3, 3.0)));
    assert_ne!(first, second);
    let seam = Vec3::new(30.0, 10.0, 5.0);
    for from in [0.0, PI / 2.0 - 0.0015] {
        let source = [(brep::Curve::Circle { frame: frame.clone(), radius: 10.0 }, [from, PI])];
        let parts = [(first, round(from, 5.0), 10.0 * (PI / 2.0 - from)), (second, round(PI, 5.0), 5.0 * PI)];
        for (picked, other, toward) in [(0, 1, 0.8), (1, 0, 2.3)] {
            let faces = [first, second];
            let o = offset_on_face(&body, faces[picked], OffsetFrom::Curves(&source), 2.0, round(toward, 12.0), 0.01).unwrap();
            assert_eq!(o.pieces, [OffsetPiece::Picked, OffsetPiece::Face(faces[other])], "{from}: {o:?}");
            assert!(!o.clipped && o.warnings.is_empty(), "{from}: {o:?}");
            for (c, part) in o.curves.iter().zip([picked, other]) {
                let (_, far, long) = parts[part];
                assert!(same_ends(ends(c), far, seam, 1e-6), "{from}: {o:?}");
                assert!((length(c) - long).abs() < 1e-4, "{from}: {} {o:?}", length(c));
            }
        }
    }
}

/// A source curve that ends at a smooth edge at a shallow angle is offset from its own face alone,
/// however long the next face reads it. The issue's sheet (#34046) 20 tall, the plane x in [0, 20]
/// and the quarter cylinder R10 tangent to it, and on the plane the line from (18, 0, 3) that meets
/// the seam x = 20 at 10°, 2 / sin 10° long: read as on the cylinder for one reading over sin 10°,
/// almost six. Picked on the cylinder and offset 2 toward it, the sheet unrolled gives the parallel
/// line as long, from x = 18 + 2 cos 10° at z = 3 - 2 sin 10°: one curve, the plane's. The same where
/// the line stops 1e-5 short of the seam, still read as on the cylinder, and is that much shorter.
#[test]
fn a_source_that_ends_at_a_smooth_edge_at_a_shallow_angle_is_offset_from_its_own_face() {
    let quarter = Seg2::Arc { center: Vec2::new(20.0, 10.0), radius: 10.0, start: -PI / 2.0, sweep: PI / 2.0 };
    let line = Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(20.0, 0.0) };
    let body = extrude_sheet(&Plane::XY, &[vec![line, quarter]], 0.0, 20.0).unwrap();
    let round = |along: f64, z: f64| Vec3::new(20.0 + 10.0 * (along / 10.0).det_sin(), 10.0 - 10.0 * (along / 10.0).det_cos(), z);
    let toward = round(5.0, 8.0);
    let (picked, plane) = (face_at(&body, toward), face_at(&body, Vec3::new(10.0, 0.0, 10.0)));
    let (sin, cos) = ((PI / 18.0).det_sin(), (PI / 18.0).det_cos());
    for x in [20.0, 19.99999] {
        let (long, top) = ((x - 18.0) / sin, 3.0 + (x - 18.0) * cos / sin);
        let source = [(brep::Curve::Line { start: [18.0, 0.0, 3.0], end: [x, 0.0, top] }, [0.0, 1.0])];
        let o = offset_on_face(&body, picked, OffsetFrom::Curves(&source), 2.0, toward, TOL).unwrap();
        assert_eq!((o.curves.len(), &o.pieces[..]), (1, &[OffsetPiece::Face(plane)][..]), "{x}: {o:?}");
        let (low, high) = (Vec3::new(18.0 + 2.0 * cos, 0.0, 3.0 - 2.0 * sin), round(x - 20.0 + 2.0 * cos, top - 2.0 * sin));
        assert!(same_ends(ends(&o.curves[0]), low, high, 1e-3), "{x}: {o:?}");
        assert!((length(&o.curves[0]) - long).abs() < 1e-3, "{x}: {} {o:?}", length(&o.curves[0]));
    }
}

/// Where the whole body cannot be read for the faces that carry on, the offset stays on the face
/// picked and says why; a body of one face has none, and says nothing. On the issue's sheet
/// (#34046) the plane's bottom edge offset 5 is then the plane's own, z = 5 and 20 long.
#[test]
fn an_offset_on_a_body_that_cannot_be_read_whole_says_why_it_stays() {
    let line = Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(20.0, 0.0) };
    let quarter = Seg2::Arc { center: Vec2::new(20.0, 10.0), radius: 10.0, start: -PI / 2.0, sweep: PI / 2.0 };
    for (profile, faces) in [(vec![line, quarter], 2), (vec![line], 1)] {
        let body = extrude_sheet(&Plane::XY, &[profile], 0.0, 10.0).unwrap();
        body.ops.refuse(crate::body::OpsRefusal { why: "surface derive failed".into(), internal: false });
        let on_plane = Vec3::new(10.0, 0.0, 2.0);
        let plane = (0..faces).find(|&f| crate::iso::FaceTrims::new(&body, f).unwrap().uv_of(on_plane, 1e-6).is_some()).unwrap();
        let r = offset_on_face(&body, plane, OffsetFrom::Edge(Vec3::new(10.0, 0.0, 0.0)), 5.0, on_plane, TOL).unwrap();
        let total: f64 = r.curves.iter().map(length).sum();
        assert!((total - 20.0).abs() < 1e-6, "{total} {r:?}");
        let said = r.warnings.iter().any(|w| w.contains("could not be read") && w.contains("surface derive failed"));
        assert_eq!((said, r.warnings.len()), (faces > 1, faces - 1), "{r:?}");
    }
}

/// An offset that does not cross onto a solid's fillet (#35318) ends at the face's edge whatever its
/// tolerance, as before offsets ran on. A block 200 x 100 x 200 with its edge at (200, 0) rounded R10:
/// the front ends at x = 190, though its surface runs on to x = 200. The line (100, 0, 50)-(160, 0,
/// 130) on it offset 80 along (4, -3) / 5 starts at (164, 0, 2), and at x = 190 it has run 26 / 0.6 =
/// 43.333 and is at z = 2 + 0.8 * 43.333 = 36.667. The front is read a millionth of the size (300) and
/// 1e-7 past its edge. Read on the fillet too, tangent there, the straight line would run on until it
/// is a tolerance off it: √(2 * 10 * 0.01) = 0.447 more in x at 0.01. The same at a twentieth of the
/// size and at thirty times it. On a plane a straight distance is the distance along it, so measured
/// straight it ends there too.
#[test]
fn an_offset_that_does_not_cross_ends_at_the_faces_edge_at_any_tolerance() {
    for k in [0.05, 1.0, 30.0] {
        let at = |x: f64, z: f64| Vec3::new(x * k, 0.0, z * k);
        let block = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(200.0 * k, 100.0 * k, 200.0 * k)).unwrap();
        let body = fillet(&block, &[at(200.0, 100.0)], 10.0 * k).unwrap();
        let (start, end) = (at(100.0, 50.0), at(160.0, 130.0));
        let source = [(brep::Curve::Line { start: start.into(), end: end.into() }, [0.0, 1.0])];
        let toward = at(180.0, 50.0);
        for (tolerance, measure) in [1e-4, 1e-2].into_iter().flat_map(|t| MEASURES.map(|m| (t, m))) {
            let from = OffsetFrom::Curves(&source);
            let o = offset_on_face_measured(&body, face_at(&body, toward), from, 80.0 * k, toward, tolerance, false, measure, true).unwrap();
            assert_eq!((o.curves.len(), &o.pieces[..]), (1, &[OffsetPiece::Picked][..]), "{k} {tolerance} {measure:?}: {o:?}");
            assert!(o.clipped, "{k} {tolerance} {measure:?}: {o:?}");
            let past = 300.0 * k * 1e-6 + 1e-7;
            // along the line the reading past the edge is 1 / 0.6 of that across it
            let want = at(190.0, 2.0 + 26.0 * 4.0 / 3.0);
            assert!(
                same_ends(ends(&o.curves[0]), at(164.0, 2.0), want, 1.01 * past / 0.6),
                "{k} {tolerance} {measure:?}: {:?} {want:?}",
                ends(&o.curves[0])
            );
            assert!(
                o.stopped_at.iter().all(|p| p.dist(want) < 1.01 * past / 0.6) && !o.stopped_at.is_empty(),
                "{k} {tolerance} {measure:?}: {:?}",
                o.stopped_at
            );
        }
    }
}

/// Pieces of one face split in two are one surface: a geodesic that runs over the split ends on it,
/// and the offset is whole over both.
/// - The top of a block 40 x 20 x 10 split by the upright plane x + y / 2 = 25, from (25, 0) to (15,
///   20): its left edge offset 20 is the line x = 20, over the split at y = 10, and offset 30 the line
///   x = 30, all on the other piece, each 20 long, by either measure.
/// - The cubic profile extruded 30 split by the plane z = 15 - (x - 20) / 2, from z = 25 at x = 0 to
///   5 at x = 40: its bottom edge offset 20 is the profile at z = 20, over the split at x = 10, as
///   long as it is on the sheet whole.
#[test]
fn an_offset_runs_over_the_split_of_a_face_in_two() {
    let split = |body: &Body, on: Vec3, normal: Vec3| {
        let tool = SplitTool::Plane(Plane::from_normal(on, normal).unwrap());
        let out = split_faces(body, &[face_at(body, on)], &tool).unwrap();
        assert_eq!(out.record().faces.len(), body.record().faces.len() + 1);
        out
    };
    let block = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(40.0, 20.0, 10.0)).unwrap();
    let body = split(&block, Vec3::new(20.0, 10.0, 10.0), Vec3::new(1.0, 0.5, 0.0));
    let on = Vec3::new(5.0, 10.0, 10.0);
    let cases = [(20.0, TOL), (30.0, TOL), (20.0, 1e-2), (30.0, 1e-2)];
    for ((distance, tolerance), measure) in cases.into_iter().flat_map(|c| MEASURES.map(|m| (c, m))) {
        let from = OffsetFrom::Edge(Vec3::new(0.0, 10.0, 10.0));
        let o = offset_on_face_measured(&body, face_at(&body, on), from, distance, on, tolerance, false, measure, true).unwrap();
        assert!(o.curves.len() == 1 && !o.clipped, "{o:?}");
        let want = [Vec3::new(distance, 0.0, 10.0), Vec3::new(distance, 20.0, 10.0)];
        assert!(same_ends(ends(&o.curves[0]), want[0], want[1], 1e-6), "{o:?}");
    }

    let (sheet, _) = spline_sheet();
    let body = split(&sheet, Vec3::new(20.0, 2.5, 15.0), Vec3::new(0.5, 0.0, 1.0));
    let (edge, on) = (Vec3::new(20.0, 2.5, 0.0), Vec3::new(20.0, 2.5, 5.0));
    let offset = |body: &Body| offset_on_face(body, face_at(body, on), OffsetFrom::Edge(edge), 20.0, on, TOL).unwrap();
    let (whole, o) = (offset(&sheet), offset(&body));
    assert!(o.curves.len() == 1 && !o.clipped, "{o:?}");
    assert!(points(&o.curves[0], 64).iter().all(|p| (p.z - 20.0).abs() < 1e-3), "{o:?}");
    assert!((length(&o.curves[0]) - length(&whole.curves[0])).abs() < 1e-3, "{o:?} {whole:?}");
}

/// A gap narrower than the offset's stations are apart ends at the face's edge too. A plate 200 x 100 x
/// 10 with a hole R1 at (103.1, 50), its rim rounded R1: the top ends on the circle R2 round it. The
/// edge y = 0 offset 50 runs through the hole's centre, so it stops at x = 101.1 and goes on from
/// 105.1. Its first 33 geodesics are 200 / 32 = 6.25 apart, at 100 and 106.25 there, and all end on the
/// top; read on the rounded rim as well, the line would run √(2 * 1 * 0.01) = 0.141 further over it.
/// The same by either measure, on a plane.
#[test]
fn an_offset_over_a_small_rounded_hole_ends_at_its_rim() {
    let plate = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(200.0, 100.0, 10.0)).unwrap();
    let drill = cylinder(Vec3::new(103.1, 50.0, -5.0), Vec3::new(0.0, 0.0, 1.0), 1.0, 20.0).unwrap();
    let holed = boolean(&plate, &drill, BoolOp::Cut).unwrap().unwrap();
    let body = fillet(&holed, &[Vec3::new(104.1, 50.0, 10.0)], 1.0).unwrap();
    let on = Vec3::new(20.0, 20.0, 10.0);
    let past = f64::sqrt(200.0 * 200.0 + 100.0 * 100.0 + 10.0 * 10.0) * 1e-6 + 1e-7;
    for (tolerance, measure) in [1e-4, 1e-2].into_iter().flat_map(|t| MEASURES.map(|m| (t, m))) {
        let from = OffsetFrom::Edge(Vec3::new(20.0, 0.0, 10.0));
        let o = offset_on_face_measured(&body, face_at(&body, on), from, 50.0, on, tolerance, false, measure, true).unwrap();
        assert!(o.clipped && o.curves.len() == 2, "{tolerance}: {o:?}");
        for [a, b] in [[0.0, 101.1], [105.1, 200.0]] {
            let (a, b) = (Vec3::new(a, 50.0, 10.0), Vec3::new(b, 50.0, 10.0));
            assert!(o.curves.iter().any(|c| same_ends(ends(c), a, b, 1.01 * past)), "{tolerance}: {a:?} {b:?} {o:?}");
        }
    }
}

/// Two faces in one plane with others between them are not one face. A block 100 x 20 x 20 with a
/// half-round groove R5 across its top at x = 50, its rims rounded R1: the top is two faces, up to x =
/// 50 - √(6² - 1²) = 44.084 and from 55.916, joined smoothly through the groove. Straight on over the
/// groove the left edge offset 60 would be the line x = 60 on the far one, but the way there along the
/// faces is longer; it is refused as 47, which ends over the groove, is. Measured straight too: the
/// straightest path from the edge that far off runs past the top's rim.
#[test]
fn an_offset_does_not_run_straight_over_a_groove_onto_the_same_plane() {
    let block = box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(100.0, 20.0, 20.0)).unwrap();
    let mill = cylinder(Vec3::new(50.0, -5.0, 20.0), Vec3::new(0.0, 1.0, 0.0), 5.0, 30.0).unwrap();
    let grooved = boolean(&block, &mill, BoolOp::Cut).unwrap().unwrap();
    let body = fillet(&grooved, &[Vec3::new(45.0, 10.0, 20.0), Vec3::new(55.0, 10.0, 20.0)], 1.0).unwrap();
    let on = Vec3::new(10.0, 10.0, 20.0);
    for measure in MEASURES {
        let offset = |distance: f64| {
            let from = OffsetFrom::Edge(Vec3::new(0.0, 10.0, 20.0));
            offset_on_face_measured(&body, face_at(&body, on), from, distance, on, 1e-2, false, measure, true)
        };
        let o = offset(44.0).unwrap();
        assert!(o.curves.len() == 1 && !o.clipped, "{o:?}");
        for distance in [47.0, 60.0] {
            let e = offset(distance).unwrap_err().to_string();
            assert!(e.contains("runs off the face everywhere"), "{measure:?} {distance}: {e}");
        }
    }
}

/// A piece of an edge's tangent chain that cannot be offset is left out (the chain stops before
/// it); measured straight, only where it leaves the faces: one the straight distance does not
/// reach, or any other refusal, refuses the offset as the picked edge would (#34047): the kernel's
/// own refusal, read from a ruling of three quarters of a cylinder R10 offset 25 (its chord grows to
/// 20 half way round, then shrinks).
#[test]
fn a_chained_piece_out_of_straight_reach_refuses_the_offset() {
    let arc = Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: 0.0, sweep: 1.5 * PI };
    let body = extrude_sheet(&Plane::XY, &[vec![arc]], 0.0, 30.0).unwrap();
    let ruling = Vec3::new(10.0, 0.0, 15.0);
    let e = offset_on_face_measured(&body, 0, OffsetFrom::Edge(ruling), 25.0, Vec3::new(0.0, 10.0, 15.0), TOL, false, OffsetMeasure::Straight, true)
        .unwrap_err();
    let trims = KernelError::Invalid("offset curve: a joined face's trims".into());
    let leaving = KernelError::Invalid("offset curve: the offset leaves the surface".into());
    assert!(!crate::offset_curve::leaves_out(true, true, &e), "{e}");
    assert!(!crate::offset_curve::leaves_out(true, true, &trims));
    assert!(crate::offset_curve::leaves_out(true, true, &leaving));
    assert!(crate::offset_curve::leaves_out(true, false, &trims));
    assert!(!crate::offset_curve::leaves_out(false, false, &trims));
}

/// Measured straight across a smooth edge, each point is found on the face it lies on: 15 from its
/// source point and square to the source there. The sheet is the plane y = 0 up to x = 20 and the
/// quarter cylinder R10 about (20, 10) from there, 60 high. The line from (5, 0, 12) to (14, 0, 24),
/// along T = (0.6, 0, 0.8), is offset to (0.8, 0, -0.6)'s side: on the plane that starts at
/// (5 + 12, 0, 12 - 9) = (17, 0, 3) and reaches the edge a third of the way along, at source x = 8.
/// From there on the points are on the cylinder, where the straightest path square to the line leaves
/// the plane square to it, so each is moved onto it.
#[test]
fn a_straight_offset_slanting_over_a_smooth_edge_is_square_and_as_far_on_both_faces() {
    let line = Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(20.0, 0.0) };
    let quarter = Seg2::Arc { center: Vec2::new(20.0, 10.0), radius: 10.0, start: -PI / 2.0, sweep: PI / 2.0 };
    let body = extrude_sheet(&Plane::XY, &[vec![line, quarter]], 0.0, 60.0).unwrap();
    let (start, end) = (Vec3::new(5.0, 0.0, 12.0), Vec3::new(14.0, 0.0, 24.0));
    let source = [(brep::Curve::Line { start: start.into(), end: end.into() }, [0.0, 1.0])];
    let toward = Vec3::new(18.0, 0.0, 5.0);
    let from = OffsetFrom::Curves(&source);
    let o = offset_on_face_measured(&body, face_at(&body, toward), from, 15.0, toward, TOL, false, OffsetMeasure::Straight, true).unwrap();
    assert!(o.curves.len() == 1 && !o.clipped && o.warnings.is_empty(), "{o:?}");
    let [t0, t1] = o.curves[0].1;
    assert!(t0.abs() < 1e-12 && (t1 - 1.0).abs() < 1e-12, "on the source's own parameter: {t0} {t1}");
    let along = Vec3::new(0.6, 0.0, 0.8);
    let mut round = 0;
    for (i, q) in points(&o.curves[0], 30).into_iter().enumerate() {
        let p = start + (end - start) * (i as f64 / 30.0);
        let away = q - p;
        assert!((q.dist(p) - 15.0).abs() < 3e-4 && away.dot(along).abs() < 3e-4, "{i}: {q:?} from {p:?}");
        let off = if q.x > 20.0 { (q.x - 20.0).det_hypot(q.y - 10.0) - 10.0 } else { q.y };
        assert!(off.abs() < 3e-4, "{i}: {q:?}");
        // a third of the way along, at the tenth of thirty steps, it reaches the edge
        assert!((q.x - 20.0).abs() < 3e-4 || (q.x > 20.0) == (i > 10), "{i}: {q:?}");
        round += usize::from(q.x > 20.0 + 3e-4);
    }
    assert_eq!(round, 20);
}

/// The same across the smooth edge on a sheet that starts at z = 11: the offset is cut where its own
/// points come below it, not where the straightest paths to them do. The source point s along the
/// line is (5 + 0.6 s, 0, 12 + 0.8 s); its point on the cylinder at the angle a and z = 11 is
/// (20 + 10 sin a, 10 - 10 cos a, 11), 15 away and square to T where
/// 0.6 (15 + 10 sin a - 0.6 s) - 0.8 (1 + 0.8 s) = 0, so s = 8.2 + 6 sin a, and
/// (15 + 10 sin a - 0.6 s)² + (10 - 10 cos a)² + (1 + 0.8 s)² = 225: a = 0.303777, s = 9.99476, the
/// point (22.99126, 0.45786, 11). The straightest path leaves the plane square to the line on the
/// cylinder and ends at z = 10.978 there: it stays only from s = 10.0226 on, 0.028 farther.
#[test]
fn a_straight_offset_across_a_smooth_edge_is_cut_where_its_own_points_leave() {
    let line = Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(20.0, 0.0) };
    let quarter = Seg2::Arc { center: Vec2::new(20.0, 10.0), radius: 10.0, start: -PI / 2.0, sweep: PI / 2.0 };
    let body = extrude_sheet(&Plane::XY, &[vec![line, quarter]], 11.0, 60.0).unwrap();
    let source = [(brep::Curve::Line { start: [5.0, 0.0, 12.0], end: [14.0, 0.0, 24.0] }, [0.0, 1.0])];
    let toward = Vec3::new(19.0, 0.0, 12.0);
    let from = OffsetFrom::Curves(&source);
    let o = offset_on_face_measured(&body, face_at(&body, toward), from, 15.0, toward, TOL, false, OffsetMeasure::Straight, true).unwrap();
    assert!(o.curves.len() == 1 && o.clipped && o.warnings.is_empty(), "{o:?}");
    let want = Vec3::new(22.99126, 0.45786, 11.0);
    let (a, b) = ends(&o.curves[0]);
    assert!([a, b].iter().any(|p| p.dist(want) < 1e-3), "{a:?} {b:?}");
    assert!(o.stopped_at.iter().any(|p| p.dist(want) < 1e-3), "{o:?}");
}

/// Measured straight, an offset is cut where its own points leave the face, wherever the straightest
/// paths they are searched along do. The cylinder R10 about z from the angle 0 to 1.4, up to z = `top`,
/// trimmed below by the plane z = 1.5 y: its slanted side is E(t) = (10 cos t, 10 sin t, 15 sin t),
/// along E'(t) = (-10 sin t, 10 cos t, 15 cos t). A point at the angle t - δ and square to it is
/// 10 sin δ / (1.5 cos t) above E(t), so d² = 200 (1 - cos δ) + (10 sin δ / (1.5 cos t))² from it.
/// - Down the side the points run toward the straight side at the angle 0, δ = t. With d that of
///   t = 0.8, 10.3816, the offset is cut at z = 17.6246 there: the part of the side from t = 0.8 on has
///   one. The straightest path to it is longer than d and stays; that to a point farther down leaves.
/// - Up the side the points pass `top`. At 20 that is E(0.96482)'s, δ = 0.71465, at the angle 0.25017;
///   at 18.5 E(0.85975)'s, δ = 0.77325, at 0.08650. There the paths run above the points: from
///   t = 0.94321 and 0.83353 on they leave over the top though the points are up to 0.3 and 0.4 below
///   it. At 40 no point gets there and the offset ends at the side's own end, t = 1.4.
///
/// Every point of it is on the cylinder and d from the side, no nearer to another part of it.
/// Along the face the same distance is a shorter way in space: unrolled, straight lines square to the
/// side, d long, so with w = √(100 + 225 cos² t) the point is at the angle t - 1.5 d cos t / w and
/// 10 d / w above E(t). At the angle 0 that is z = 17.4063, farther down the side; at 20 the angle
/// 0.26475 and at 18.5 0.10486.
#[test]
fn a_straight_offset_is_cut_where_its_own_points_leave_the_face() {
    let at = |angle: f64, z: f64| Vec3::new(10.0 * angle.det_cos(), 10.0 * angle.det_sin(), z);
    let side = |t: f64| at(t, 15.0 * t.det_sin());
    let on = at(0.7, 14.0);
    let slant = SplitTool::Plane(Plane::from_normal(Vec3::ZERO, Vec3::new(0.0, -1.5, 1.0)).unwrap());
    let up = |t: f64| 10.0 * t.det_tan() / 1.5;
    let d = (200.0 * (1.0 - 0.8f64.det_cos()) + up(0.8) * up(0.8)).sqrt();
    let cut = side(0.8).z + up(0.8);
    assert!((d - 10.3816).abs() < 1e-4 && (cut - 17.6246).abs() < 1e-4, "{d} {cut}");
    let (straight, surface) = (OffsetMeasure::Straight, OffsetMeasure::Surface);
    for (top, measure, z, passes) in [
        (40.0, straight, cut, None),
        (20.0, straight, cut, Some(0.25017)),
        (18.5, straight, cut, Some(0.0865)),
        (20.0, surface, 17.4063, Some(0.26475)),
        (18.5, surface, 17.4063, Some(0.10486)),
    ] {
        let arc = Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: 0.0, sweep: 1.4 };
        let sheet = extrude_sheet(&Plane::XY, &[vec![arc]], -5.0, top).unwrap();
        let body = trim(&sheet, &slant, on).unwrap();
        assert_eq!(body.record().faces.len(), 1);
        let from = OffsetFrom::Edge(side(1.0));
        let o = offset_on_face_measured(&body, 0, from, d, on, TOL, false, measure, true).unwrap();
        assert!(o.curves.len() == 1 && o.clipped, "{top} {measure:?} {o:?}");
        let (a, b) = ends(&o.curves[0]);
        let cuts = std::iter::once(at(0.0, z)).chain(passes.map(|angle| at(angle, top)));
        for want in cuts {
            assert!([a, b].iter().any(|p| p.dist(want) < 1e-3), "{top} {measure:?} {want:?}: {a:?} {b:?}");
            assert!(o.stopped_at.iter().any(|p| p.dist(want) < 1e-3), "{top} {measure:?} {want:?}: {o:?}");
        }
        if measure == OffsetMeasure::Straight {
            for q in points(&o.curves[0], 16) {
                assert!((q.x.det_hypot(q.y) - 10.0).abs() < 3e-4, "{q:?}");
                let nearest = (0..=14000).map(|k| q.dist(side(k as f64 * 1e-4))).fold(f64::INFINITY, f64::min);
                assert!((nearest - d).abs() < 3e-4, "{q:?}: {nearest}");
            }
        }
    }
}

/// On a spline face each point of the straight offset is the distance from its source point and
/// square to the source there. The cubic profile P(t) extruded 30 has on it the cubic
/// S(t) = (P(t), 10 + 40 t), its control points the profile's raised by 10, 10 + 40/3, 10 + 80/3 and
/// 50. From t = 0.1 to 0.4 it is offset 14 to the side the profile runs on to. Along the face the
/// straightest path bends with the profile: at t = 0.1 its end is 13.829 from S in space and 0.858 out
/// of the plane square to it.
#[test]
fn a_straight_offset_on_a_spline_face_is_square_and_as_far() {
    let (body, cubic) = spline_sheet();
    let Seg2::Cubic { p0, p1, p2, p3 } = cubic else { panic!() };
    let profile = [p0, p1, p2, p3];
    let up = |k: usize| 10.0 + 40.0 * k as f64 / 3.0;
    let control: Vec<[f64; 3]> = profile.iter().enumerate().map(|(k, p)| [p.x, p.y, up(k)]).collect();
    let on_profile = |t: f64| {
        let w = [(1.0 - t).det_powi(3), 3.0 * t * (1.0 - t).det_powi(2), 3.0 * t * t * (1.0 - t), t.det_powi(3)];
        profile.iter().zip(w).fold(Vec2::ZERO, |sum, (p, w)| sum + *p * w)
    };
    let source = |t: f64| Vec3::new(on_profile(t).x, on_profile(t).y, 10.0 + 40.0 * t);
    let along = |t: f64| {
        let w = [3.0 * (1.0 - t).det_powi(2), 6.0 * t * (1.0 - t), 3.0 * t * t];
        let v = profile.windows(2).zip(w).fold(Vec2::ZERO, |sum, (p, w)| sum + (p[1] - p[0]) * w);
        Vec3::new(v.x, v.y, 40.0).normalized().unwrap()
    };
    let curve = brep::Curve::Spline { knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], points: control };
    let from = [(curve, [0.1, 0.4])];
    let toward = Vec3::new(on_profile(0.7).x, on_profile(0.7).y, 8.0);
    let offset = |measure| offset_on_face_measured(&body, 0, OffsetFrom::Curves(&from), 14.0, toward, TOL, false, measure, true).unwrap();
    // how far off the distance, and out of the plane square to the source, the points are at most
    let off = |o: &FaceOffset| {
        assert!(o.curves.len() == 1 && !o.clipped, "{o:?}");
        let [t0, t1] = o.curves[0].1;
        assert!((t0 - 0.1).abs() < 1e-9 && (t1 - 0.4).abs() < 1e-9, "on the source's own parameter: {t0} {t1}");
        let trims = crate::iso::FaceTrims::new(&body, 0).unwrap();
        let mut most = [0.0f64; 2];
        for (i, q) in points(&o.curves[0], 30).into_iter().enumerate() {
            let t = 0.1 + 0.3 * i as f64 / 30.0;
            assert!(trims.uv_of(q, 3e-4).is_some_and(|uv| trims.contains(uv, [1e-6; 2])), "{t}: {q:?} is off the face");
            let away = q - source(t);
            most = [most[0].max((away.len() - 14.0).abs()), most[1].max(away.dot(along(t)).abs())];
        }
        most
    };
    let [far, square] = off(&offset(OffsetMeasure::Straight));
    assert!(far < 3e-4 && square < 3e-4, "{far} {square}");
    let [far, square] = off(&offset(OffsetMeasure::Surface));
    assert!((far - 0.171).abs() < 1e-2 && (square - 0.858).abs() < 1e-2, "{far} {square}");
}

/// On a pocket's wall the offset goes where it does on a solid's outside: the wall is used against its
/// surface's own normal, which its face alone has turned over. A block 60 x 60 x 20 with the profile
/// (0, 0)-(20, 0), the quarter circle R10 about (20, 10), (30, 10)-(30, 30), (0, 30) cut through it. The
/// front wall's bottom edge offset 8 up is the line z = 8 over it, 20 long, and runs on round the corner
/// and along the right wall, 20 + 5 π + 20 in all. The line z = 10 on the front wall from x = 2 to 18
/// offset 3 is z = 13 toward a point above it and z = 7 toward one below. The edge's own offset, over
/// all three walls, offset 3 toward a point above it is as long at z = 11. So does it on the outside of
/// what is cut out, mirrored in x = 0, whose walls are backward too: from z = -5, 8 up is z = 3.
#[test]
fn an_offset_on_a_pockets_walls_goes_to_the_side_picked() {
    let line = |a: [f64; 2], b: [f64; 2]| Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) };
    let segs = vec![
        line([0.0, 0.0], [20.0, 0.0]),
        Seg2::Arc { center: Vec2::new(20.0, 10.0), radius: 10.0, start: -PI / 2.0, sweep: PI / 2.0 },
        line([30.0, 10.0], [30.0, 30.0]),
        line([30.0, 30.0], [0.0, 30.0]),
        line([0.0, 30.0], [0.0, 0.0]),
    ];
    let tool = extrude(&Plane::XY, &[Region2 { outer: Loop2 { segs }, holes: vec![] }], -5.0, 25.0).unwrap().remove(0);
    let block = box_solid(Vec3::new(-10.0, -10.0, 0.0), Vec3::new(50.0, 50.0, 20.0)).unwrap();
    let body = boolean(&block, &tool, BoolOp::Cut).unwrap().unwrap();
    let wall = face_at(&body, Vec3::new(4.0, 0.0, 2.0));
    assert!(!body.face_forward(wall), "the pocket's wall is used against its surface's normal");
    let source = [(brep::Curve::Line { start: [2.0, 0.0, 10.0], end: [18.0, 0.0, 10.0] }, [0.0, 1.0])];
    for measure in MEASURES {
        let edge = OffsetFrom::Edge(Vec3::new(4.0, 0.0, 0.0));
        let o = offset_on_face_measured(&body, wall, edge, 8.0, Vec3::new(4.0, 0.0, 2.0), TOL, false, measure, true).unwrap();
        assert!(same_ends(ends(&o.curves[0]), Vec3::new(0.0, 0.0, 8.0), Vec3::new(20.0, 0.0, 8.0), 1e-3), "{o:?}");
        let total: f64 = o.curves.iter().map(length).sum();
        assert!((total - (40.0 + 5.0 * PI)).abs() < 2e-3, "{measure:?} {total} {o:?}");
        assert!(o.curves.iter().all(|c| points(c, 16).iter().all(|p| (p.z - 8.0).abs() < 1e-3)), "{o:?}");
        let from = OffsetFrom::Curves(&o.curves);
        let o = offset_on_face_measured(&body, wall, from, 3.0, Vec3::new(10.0, 0.0, 15.0), TOL, false, measure, true).unwrap();
        let total: f64 = o.curves.iter().map(length).sum();
        assert!((total - (40.0 + 5.0 * PI)).abs() < 4e-3, "{measure:?} {total} {o:?}");
        assert!(o.curves.iter().all(|c| points(c, 16).iter().all(|p| (p.z - 11.0).abs() < 1e-3)), "{measure:?} {o:?}");
        for (toward, z) in [(15.0, 13.0), (5.0, 7.0)] {
            let from = OffsetFrom::Curves(&source);
            let o = offset_on_face_measured(&body, wall, from, 3.0, Vec3::new(10.0, 0.0, toward), TOL, false, measure, true).unwrap();
            assert_eq!(o.curves.len(), 1, "{o:?}");
            assert!(same_ends(ends(&o.curves[0]), Vec3::new(2.0, 0.0, z), Vec3::new(18.0, 0.0, z), 1e-3), "{measure:?} {o:?}");
        }
    }

    let mirror = [[-1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let mirrored = transform_matrix(&tool, mirror).unwrap();
    let on = Vec3::new(-4.0, 0.0, 2.0);
    let o = offset_on_face(&mirrored, face_at(&mirrored, on), OffsetFrom::Edge(Vec3::new(-4.0, 0.0, -5.0)), 8.0, on, TOL).unwrap();
    let total: f64 = o.curves.iter().map(length).sum();
    assert!((total - (40.0 + 5.0 * PI)).abs() < 2e-3, "{total} {o:?}");
    assert!(o.curves.iter().all(|c| points(c, 16).iter().all(|p| (p.z - 3.0).abs() < 1e-3)), "{o:?}");
}

/// The trapezoid (0, 0), (4, 0), (3, 2), (0, 2) at z = 5 as a flat face. Its slanted side, on the line 2 x +
/// y = 8, offset 0.5 into it is the side moved by 0.5 (-2, -1) / √5, from (4 - 1/√5, -0.5/√5) to (3 -
/// 1/√5, 2 - 0.5/√5), cut where it leaves the face over the side y = 0, at x = 4 - √5/4: what is left is
/// √5 - 1/4 long. The same with a line on the face there as the source, to the side of a point on it. By
/// either measure, on a plane.
/// - A patch's surface ends with the face, 4 by 2, so the geodesics from the end at (4, 0) leave it. What
///   is left of the offset ends a little short of the side: 2.9e-5 from where it should be, past the
///   tolerance 1e-6, so there it is made on a wider sheet of the plane. That one must face as the patch
///   does. Turned over, the patch is used against its surface's own normal, and on a sheet facing the
///   other way the offset would go out of the face.
/// - The floor of a pocket cut 5 deep into a block, used against its surface's normal too, and the bottom
///   of the block that has the trapezoid on its outside: their surfaces run on past the face (4.9 by
///   4.9), so no geodesic leaves them.
#[test]
fn an_offset_from_a_slanted_side_goes_into_a_pockets_floor() {
    let corners = [[0.0, 0.0], [4.0, 0.0], [3.0, 2.0], [0.0, 2.0]].map(|[x, y]| Vec2::new(x, y));
    let region = Region2 { outer: Loop2::polygon(&corners), holes: vec![] };
    let tool = extrude(&Plane::XY, &[region], 5.0, 12.0).unwrap().remove(0);
    let block = box_solid(Vec3::new(-2.0, -2.0, 0.0), Vec3::new(6.0, 4.0, 10.0)).unwrap();
    let pocket = boolean(&block, &tool, BoolOp::Cut).unwrap().unwrap();
    let at_floor = Plane { origin: Vec3::new(0.0, 0.0, 5.0), ..Plane::XY };
    let patch = patch_region(&at_floor, &Region2 { outer: Loop2::polygon(&corners), holes: vec![] }).unwrap();
    let turned = reverse_faces(&patch, &[]).unwrap();
    assert_eq!([&patch, &turned].map(|b| crate::surfaces::face_sides(b.record())), [[true], [false]]);
    let root = 5f64.sqrt();
    let want = [Vec3::new(4.0 - root / 4.0, 0.0, 5.0), Vec3::new(3.0 - 1.0 / root, 2.0 - 0.5 / root, 5.0)];
    let side = [(brep::Curve::Line { start: [4.0, 0.0, 5.0], end: [3.0, 2.0, 5.0] }, [0.0, 1.0])];
    let on = Vec3::new(1.0, 1.0, 5.0);
    for body in [&patch, &turned, &pocket, &tool] {
        let floor = face_at(body, on);
        for (tolerance, measure) in [TOL, 1e-6].into_iter().flat_map(|t| MEASURES.map(|m| (t, m))) {
            for from in [OffsetFrom::Edge(Vec3::new(3.5, 1.0, 5.0)), OffsetFrom::Curves(&side)] {
                let o = offset_on_face_measured(body, floor, from, 0.5, on, tolerance, false, measure, true).unwrap();
                assert_eq!(o.curves.len(), 1, "{o:?}");
                assert!(o.clipped && same_ends(ends(&o.curves[0]), want[0], want[1], 1e-3), "{tolerance} {o:?}");
                assert!((length(&o.curves[0]) - (root - 0.25)).abs() < 2e-3, "{tolerance} {o:?}");
            }
        }
    }
}

/// The diagonal (0, 0)-(4, 2) of a flat sheet 4 x 2 whose surface ends with it, offset 0.5: a small
/// step of it leaves the sheet at one end on either side, and the side is told all the same. It moves by
/// 0.5 (1, -2) / √5 toward (3, 0.5), onto the line y = (x - √5 / 2) / 2, cut at y = 0 and at x = 4; and
/// about the middle (2, 1) the other way toward (1, 1.5). The middle lies on neither side.
#[test]
fn the_side_of_a_line_across_a_whole_sheet_is_told() {
    let corners = [[0.0, 0.0], [4.0, 0.0], [4.0, 2.0], [0.0, 2.0]].map(|[x, y]| Vec2::new(x, y));
    let sheet = patch_region(&Plane::XY, &Region2 { outer: Loop2::polygon(&corners), holes: vec![] }).unwrap();
    let line = [(brep::Curve::Line { start: [0.0, 0.0, 0.0], end: [4.0, 2.0, 0.0] }, [0.0, 1.0])];
    let to = |x: f64, y: f64| offset_on_face(&sheet, 0, OffsetFrom::Curves(&line), 0.5, Vec3::new(x, y, 0.0), TOL);
    let root = 5f64.sqrt();
    for (toward, a, b) in [((3.0, 0.5), (root / 2.0, 0.0), (4.0, 2.0 - root / 4.0)), ((1.0, 1.5), (0.0, root / 4.0), (4.0 - root / 2.0, 2.0))] {
        let o = to(toward.0, toward.1).unwrap();
        assert_eq!(o.curves.len(), 1, "{o:?}");
        let [a, b] = [a, b].map(|(x, y)| Vec3::new(x, y, 0.0));
        assert!(o.clipped && same_ends(ends(&o.curves[0]), a, b, 1e-3), "{toward:?} {o:?}");
    }
    let e = to(2.0, 1.0).unwrap_err().to_string();
    assert!(e.contains("lies on the curve"), "{e}");
}

/// A curve that runs over several faces is offset to one side of it all along, the one the point picked
/// is on where the curve passes it, whichever way round each face is.
/// - The circle R10 about the middle of a sheet 60 x 40 of two halves that meet at x = 0, offset 2: from
///   (15, 0) it is the circle R12, 24 π long, though the left half's part is nearer that point 2
///   further in (its ends (0, ±8) are 17 from it, (0, ±12) 19.2); from (5, 0) the circle R8.
/// - A sheet folded back over itself: the plane y = 0 up to x = 50, the half cylinder R5 about (50, 5)
///   and the plane y = 10 back to x = 0. The line from (0, 0, 10) to (50, 0, 30), the half circle
///   round the fold at z = 30 and the line on to (0, 10, 50), drawn toward the fold, climb 0.4 per mm
///   of x, so 2 to the side is √(2² (1 + 0.4²)) = 2.154066 up or down. The point (10, 0, 40) is above
///   the first line (14 there) and below the last (46): the offset is above both, or below with flip.
#[test]
fn an_offset_of_a_curve_over_several_faces_stays_on_one_side_of_it() {
    let left = flat(&[[-30.0, -20.0], [0.0, -20.0], [0.0, 20.0], [-30.0, 20.0]]);
    let right = flat(&[[0.0, -20.0], [30.0, -20.0], [30.0, 20.0], [0.0, 20.0]]);
    let sheet = stitch(&[&left, &right], 1e-6).unwrap();
    let turned = [-15.0, 15.0].map(|x| reverse_faces(&sheet, &[Vec3::new(x, 0.0, 0.0)]).unwrap());
    let frame = brep::Frame { origin: [0.0; 3], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] };
    let circle = [(brep::Curve::Circle { frame, radius: 10.0 }, [0.0, TAU])];
    for body in [&sheet, &turned[0], &turned[1]] {
        for (x, radius) in [(15.0, 12.0), (5.0, 8.0), (-15.0, 12.0), (-5.0, 8.0)] {
            let toward = Vec3::new(x, 0.0, 0.0);
            let o = offset_on_face(body, face_at(body, toward), OffsetFrom::Curves(&circle), 2.0, toward, TOL).unwrap();
            assert!(!o.clipped && o.warnings.is_empty(), "{x}: {o:?}");
            assert!(o.curves.iter().all(|c| points(c, 32).iter().all(|p| (p.dist(Vec3::ZERO) - radius).abs() < 1e-3)), "{x}: {o:?}");
            let total: f64 = o.curves.iter().map(length).sum();
            assert!((total - TAU * radius).abs() < 1e-2, "{x}: {total} {o:?}");
        }
    }

    let profile = vec![
        Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(50.0, 0.0) },
        Seg2::Arc { center: Vec2::new(50.0, 5.0), radius: 5.0, start: -PI / 2.0, sweep: PI },
        Seg2::Line { a: Vec2::new(50.0, 10.0), b: Vec2::new(0.0, 10.0) },
    ];
    let body = extrude_sheet(&Plane::XY, &[profile], 0.0, 60.0).unwrap();
    let frame = brep::Frame { origin: [50.0, 5.0, 30.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] };
    let source = [
        (brep::Curve::Line { start: [0.0, 0.0, 10.0], end: [50.0, 0.0, 30.0] }, [0.0, 1.0]),
        (brep::Curve::Circle { frame, radius: 5.0 }, [-PI / 2.0, PI / 2.0]),
        (brep::Curve::Line { start: [0.0, 10.0, 50.0], end: [50.0, 10.0, 30.0] }, [0.0, 1.0]),
    ];
    let toward = Vec3::new(10.0, 0.0, 40.0);
    for (flip, up) in [(false, 2.154066), (true, -2.154066)] {
        let from = OffsetFrom::Curves(&source);
        let o = offset_on_face_to(&body, face_at(&body, toward), from, 2.0, toward, 1e-3, flip).unwrap();
        let on_planes: Vec<Vec3> = o.curves.iter().flat_map(|c| points(c, 32)).filter(|p| p.x < 49.0).collect();
        for (y, z) in [(0.0, 10.0), (10.0, 50.0)] {
            let climb = if y == 0.0 { 0.4 } else { -0.4 };
            let on: Vec<&Vec3> = on_planes.iter().filter(|p| (p.y - y).abs() < 1.0).collect();
            assert!(on.len() > 16, "{flip} {y}: {o:?}");
            assert!(on.iter().all(|p| (p.z - z - climb * p.x - up).abs() < 5e-3), "{flip} {y}: {o:?}");
        }
    }
}

#[test]
fn a_slanted_line_between_opposite_edges_offsets_on_either_side() {
    let body = extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(50.0, 0.0) }]], 0.0, 40.0).unwrap();
    let line = (brep::Curve::Line { start: [0.0, 0.0, 10.0], end: [50.0, 0.0, 30.0] }, [0.0, 1.0]);
    let from = OffsetFrom::Curves(std::slice::from_ref(&line));
    // The last two picks project into the first 1% of the line and onto its start, respectively.
    for (x, z, side) in [(25.0, 25.0, 1.0), (25.0, 15.0, -1.0), (0.0, 11.0, 1.0), (0.0, 9.0, -1.0)] {
        let r = offset_on_face(&body, 0, from, 2.0, Vec3::new(x, 0.0, z), TOL).unwrap();
        assert_eq!(r.curves.len(), 1);
        assert!(r.clipped && r.deviation <= TOL);
        // The source line has equation 5z - 2x - 50 = 0.
        let norm = 29.0_f64.sqrt();
        for p in points(&r.curves[0], 16) {
            assert!(((5.0 * p.z - 2.0 * p.x - 50.0) / norm - side * 2.0).abs() < TOL, "{p:?}");
            assert!(p.y.abs() < TOL && (-TOL..=50.0 + TOL).contains(&p.x));
        }
        // The shift in x is 4/√29. Clipping removes (4/√29)/(5/√29) mm at one end.
        let (a, b) = ends(&r.curves[0]);
        assert!((a.dist(b) - (10.0 * norm - 0.8)).abs() < 2.0 * TOL);
    }
    assert!(offset_on_face(&body, 0, from, 2.0, Vec3::new(25.0, 0.0, 20.0), TOL).unwrap_err().to_string().contains("lies on the curve"));

    // Steep slanted line where an endpoint-projected pick has tiny perpendicular separation
    // relative to tangential distance past the start: total distance to the probe can grow
    // even on the picked side, so signed transverse projection must still choose the right side.
    let narrow = extrude_sheet(&Plane::XY, &[vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(1.0, 0.0) }]], 0.0, 40.0).unwrap();
    let steep = (brep::Curve::Line { start: [0.0, 0.0, 10.0], end: [1.0, 0.0, 30.0] }, [0.0, 1.0]);
    let steep_from = OffsetFrom::Curves(std::slice::from_ref(&steep));
    let r = offset_on_face(&narrow, 0, steep_from, 0.1, Vec3::new(0.0, 0.0, 9.9), TOL).unwrap();
    assert_eq!(r.curves.len(), 1);
    let steep_norm = 401.0_f64.sqrt();
    // Pick (0, 0, 9.9) lies on the side 20x - z + 10 > 0 (since 20*0 - 9.9 + 10 = +0.1 > 0).
    for p in points(&r.curves[0], 8) {
        assert!(((20.0 * p.x - p.z + 10.0) / steep_norm - 0.1).abs() < TOL, "{p:?}");
    }
}
