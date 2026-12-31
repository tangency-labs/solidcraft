//! Tests of the ops datum calls: the closed forms of the free constructions, the surfaces of a
//! body record, its edges and its faces, and the typed refusals.
//!
//! The 32 construction cases under `crates/solidcore/tests/kernel_cases/construction/` are
//! graded by these calls (a `cov-` case's `refusal` is its expected variant):
//!
//! | Case | Ops call | Refusal |
//! |---|---|---|
//! | `cov-axis-two-planes-slanted` | [`planes_meet`] | (a line) |
//! | `cov-axis-two-planes-refuses-parallel-planes` | [`planes_meet`] | `ParallelPlanes` |
//! | `cov-axis-edge-on-a-box-edge` | [`edge_line`] | (a line) |
//! | `cov-axis-edge-refuses-a-circular-edge` | [`edge_line`] | `NotStraight { edge }` |
//! | `cov-axis-through-cylinder-refuses-a-flat-face` | [`face_axis`] | `NoAxis { face }` |
//! | `cov-axis-through-a-torus` | [`face_axis`] | (a line) |
//! | `cov-axis-normal-to-a-cylinder-through-an-outside-point` | [`normal_line`] | (a line) |
//! | `cov-axis-normal-to-a-cylinder-refuses-a-point-on-its-axis` | [`normal_line`] | `PointOnAxis` |
//! | `cov-plane-three-points-slanted` | [`plane_through_points`] | (a plane) |
//! | `cov-plane-three-points-refuses-collinear-points` | [`plane_through_points`] | `CollinearPoints` |
//! | `cov-plane-two-edges-refuses-skew-edges` | [`plane_through_lines`] | `NotCoplanar` |
//! | `cov-plane-perpendicular-through-a-diagonal-axis` | [`plane_perpendicular_through_line`] | (a plane) |
//! | `cov-plane-perpendicular-refuses-a-line-square-to-the-plane` | [`plane_perpendicular_through_line`] | `LineSquareToPlane` |
//! | `cov-plane-axis-point-refuses-a-point-on-the-axis` | [`plane_through_line_and_point`] | `PointOnAxis` |
//! | `cov-plane-midplane-of-a-plane-with-itself` | [`midplane`] | (a plane) |
//! | `cov-plane-at-angle-xy-about-x-30` | [`plane_at_angle`] | (a plane) |
//! | `cov-plane-at-angle-about-its-own-normal` | [`plane_at_angle`] | (a plane) |
//! | `cov-plane-tangent-to-a-sphere` | [`tangent_plane`] | (a plane) |
//! | `cov-plane-tangent-refuses-a-point-on-the-axis` | [`tangent_plane`] | `PointOnAxis` |
//! | `cov-point-three-planes-slanted` | [`three_planes`] | (a point) |
//! | `cov-point-three-planes-refuses-two-parallel` | [`three_planes`] | `ParallelPlanes` |
//! | `cov-point-three-planes-refuses-planes-through-one-line` | [`three_planes`] | `ParallelLines` |
//! | `cov-point-edge-plane-refuses-a-parallel-edge` | [`line_meets_plane`] | `LineParallelToPlane` |
//! | `cov-point-two-edges-refuses-parallel-edges` | [`lines_closest`] | `ParallelLines` |
//! | `cov-point-vertex-of-a-construction-point` | [`three_planes`] | (a point) |
//! | `cov-point-vertex-refuses-with-no-body` | [`nearest_vertex`] | `NoVertex` |
//! | `cov-point-center-of-a-sketch-arc` | [`curve_circle`] | (a point) |
//! | `cov-point-center-refuses-a-flat-face` | [`face_centre`] | `NoCentre { face }` |
//! | `cov-point-along-path-quarter-of-a-line` | [`point_along_curve`] | (a point) |
//! | `cov-point-along-path-a-third-of-an-arc` | [`point_along_curve`] | (a point) |
//! | `cov-point-along-path-middle-of-a-symmetric-spline` | [`point_along_curve`] | (a point; the arc-length solve, a known red) |
//! | `cov-point-along-path-past-the-end` | [`point_along_curve`] | `PastEnd { fraction }` |
//!
//! The variant of a refusal is [`DatumRefusal`]; the index a record call fills is the edge or
//! face the call read.

use super::*;
use crate::{make_box, make_cylinder, make_sphere};
use solidcore_record::brep::{Brep, Curve, Frame, Surface};
use std::f64::consts::FRAC_PI_2;

const X: Point = [1.0, 0.0, 0.0];
const Y: Point = [0.0, 1.0, 0.0];
const Z: Point = [0.0, 0.0, 1.0];
const ORIGIN: Point = [0.0, 0.0, 0.0];

fn plane(origin: Point, normal: Point, x: Point) -> Plane {
    Plane { origin, normal, x }
}

fn line(origin: Point, direction: Point) -> Line {
    Line { origin, direction }
}

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn assert_close(a: Point, b: Point, tol: f64) {
    for i in 0..3 {
        assert!(
            (a[i] - b[i]).abs() <= tol,
            "{a:?} is not {b:?} within {tol}"
        );
    }
}

/// Whether `d` is `±axis` to `tol` (both unit).
fn assert_along(d: Point, axis: Point, tol: f64) {
    assert!(
        (dot(d, axis).abs() - 1.0).abs() <= tol,
        "{d:?} is not along {axis:?}"
    );
}

/// The distance of `p` from the line `l` (its direction unit).
fn off_line(p: Point, l: &Line) -> f64 {
    let d = sub(p, l.origin);
    let t = dot(d, l.direction);
    let r = sub(
        d,
        [t * l.direction[0], t * l.direction[1], t * l.direction[2]],
    );
    dot(r, r).sqrt()
}

fn box_record() -> Brep {
    make_box([0.0, 0.0, 0.0], [40.0, 30.0, 20.0])
        .unwrap()
        .to_record()
        .unwrap()
        .0
}

fn cylinder_record() -> Brep {
    make_cylinder([60.0, 0.0, 0.0], 5.0, 10.0)
        .unwrap()
        .to_record()
        .unwrap()
        .0
}

fn sphere_record() -> Brep {
    make_sphere([0.0, 0.0, 60.0], 5.0)
        .unwrap()
        .to_record()
        .unwrap()
        .0
}

/// The first edge whose label satisfies `pred`.
fn edge_where(record: &Brep, pred: impl Fn(&Curve) -> bool) -> usize {
    record.edges.iter().position(|e| pred(&e.curve)).unwrap()
}

/// The first face whose label satisfies `pred`.
fn face_where(record: &Brep, pred: impl Fn(&Surface) -> bool) -> usize {
    record.faces.iter().position(|f| pred(&f.surface)).unwrap()
}

/// The box edge along X at y 30, z 20.
fn box_edge_at_y30_z20(record: &Brep) -> usize {
    edge_where(record, |c| {
        matches!(c, Curve::Line { start, end }
            if start[1] == 30.0 && start[2] == 20.0 && end[1] == 30.0 && end[2] == 20.0)
    })
}

#[test]
fn two_slanted_planes_meet_in_their_line() {
    let a = plane([10.0, 0.0, 0.0], [1.0, 1.0, 0.0], Z);
    let b = plane([0.0, 0.0, 6.0], [0.0, 1.0, 1.0], X);
    let l = planes_meet(&a, &b).unwrap();
    let s = 3f64.sqrt().recip();
    assert_along(l.direction, [s, -s, s], 1e-12);
    assert!(off_line([10.0, 0.0, 6.0], &l) <= 1e-12);
}

#[test]
fn parallel_planes_refuse() {
    let xy = plane(ORIGIN, Z, X);
    let top = plane([0.0, 0.0, 20.0], Z, X);
    assert_eq!(
        planes_meet(&xy, &top),
        Err(Error::Datum(DatumRefusal::ParallelPlanes))
    );
}

#[test]
fn planes_a_little_apart_still_meet() {
    // A turn of 0.4 degrees about X (sin 0.4 deg = 0.0069812): the planes meet about 7 m away
    // at 50 mm off, in a line along X.
    let xy = plane(ORIGIN, Z, X);
    let tilted = plane(ORIGIN, [0.0, -0.0069812, 0.9999756], X);
    let l = planes_meet(&xy, &tilted).unwrap();
    assert_along(l.direction, X, 1e-12);
    // A turn of 1e-8 rad is within the linear tolerance over the model's reach: parallel.
    let nearly = plane(ORIGIN, [0.0, -1e-8, 1.0], X);
    assert_eq!(
        planes_meet(&xy, &nearly),
        Err(Error::Datum(DatumRefusal::ParallelPlanes))
    );
}

#[test]
fn three_slanted_planes_meet_at_6_4_2() {
    let a = plane([10.0, 0.0, 0.0], [1.0, 1.0, 0.0], Z);
    let b = plane([0.0, 0.0, 6.0], [0.0, 1.0, 1.0], X);
    let c = plane([8.0, 0.0, 0.0], [1.0, 0.0, 1.0], Y);
    assert_close(three_planes(&a, &b, &c).unwrap(), [6.0, 4.0, 2.0], 1e-9);
}

#[test]
fn three_planes_through_one_line_refuse() {
    let xz = plane(ORIGIN, Y, X);
    let yz = plane(ORIGIN, X, Y);
    let diagonal = plane(ORIGIN, [1.0, -1.0, 0.0], Z);
    assert_eq!(
        three_planes(&xz, &yz, &diagonal),
        Err(Error::Datum(DatumRefusal::ParallelLines))
    );
}

#[test]
fn three_planes_two_parallel_refuse() {
    let xy = plane(ORIGIN, Z, X);
    let z5 = plane([0.0, 0.0, 5.0], Z, X);
    let yz = plane(ORIGIN, X, Y);
    assert_eq!(
        three_planes(&xy, &z5, &yz),
        Err(Error::Datum(DatumRefusal::ParallelPlanes))
    );
}

#[test]
fn a_line_meets_a_plane() {
    let axis = line(ORIGIN, Z);
    let z7 = plane([0.0, 0.0, 7.0], Z, X);
    assert_close(line_meets_plane(&axis, &z7).unwrap(), [0.0, 0.0, 7.0], 1e-9);
}

#[test]
fn a_line_parallel_to_a_plane_refuses() {
    let x_axis = line(ORIGIN, X);
    let y10 = plane([0.0, 10.0, 0.0], Y, X);
    assert_eq!(
        line_meets_plane(&x_axis, &y10),
        Err(Error::Datum(DatumRefusal::LineParallelToPlane))
    );
}

#[test]
fn skew_lines_give_their_midpoint_and_gap() {
    let x_axis = line(ORIGIN, X);
    let y_line = line([0.0, 5.0, 3.0], Y);
    let (mid, gap) = lines_closest(&x_axis, &y_line).unwrap();
    assert_close(mid, [0.0, 0.0, 1.5], 1e-9);
    assert!((gap - 3.0).abs() <= 1e-9);
}

#[test]
fn parallel_lines_refuse() {
    let a = line(ORIGIN, X);
    let b = line([0.0, 30.0, 0.0], X);
    assert_eq!(
        lines_closest(&a, &b),
        Err(Error::Datum(DatumRefusal::ParallelLines))
    );
}

#[test]
fn skew_edges_span_no_plane() {
    let a = line(ORIGIN, X);
    let b = line([40.0, 0.0, 20.0], Y);
    assert_eq!(
        plane_through_lines(&a, &b),
        Err(Error::Datum(DatumRefusal::NotCoplanar))
    );
}

#[test]
fn two_edges_through_a_corner_give_their_plane() {
    let a = line(ORIGIN, X);
    let b = line(ORIGIN, Y);
    let p = plane_through_lines(&a, &b).unwrap();
    assert_along(p.normal, Z, 1e-12);
}

/// Two walls at an angle, their outside faces through the origin: the plane through the outside
/// corner line and the inside one is the mitre plane, and it halves the angle between walls of one
/// thickness. (SolidCraft's Plane Through Two Face Pairs, tangency-labs/solidcraft#10114.)
#[test]
fn two_pairs_of_wall_faces_give_the_mitre_plane() {
    for degrees in [90.0_f64, 35.0, 143.0] {
        let (sin, cos) = degrees.to_radians().sin_cos();
        // One wall runs along X and the other along (cos, sin, 0). Out of each wall's outside face,
        // and out of its inside face the other way.
        let (n, m) = ([0.0, -1.0, 0.0], [-sin, cos, 0.0]);
        let at = |out: Point, depth: f64| out.map(|c| -c * depth);
        for (t, u) in [(10.0, 10.0), (4.0, 10.0), (10.0, 4.0)] {
            let outside = [plane(ORIGIN, n, X), plane(ORIGIN, m, Z)];
            let inside = [
                plane(at(n, t), n.map(|c| -c), X),
                plane(at(m, u), m.map(|c| -c), Z),
            ];
            let [a, b] = &outside;
            let [c, d] = &inside;
            let p = plane_through_plane_pairs([a, b], [c, d]).unwrap();
            let corner = [(u + t * cos) / sin, t, 0.0];
            for q in [ORIGIN, Z, corner, [corner[0], corner[1], 25.0]] {
                let off = dot(sub(q, p.origin), p.normal);
                assert!(off.abs() <= 1e-9, "{degrees} deg, {t} and {u}: {off}");
            }
            if t == u {
                assert!((dot(p.normal, n).abs() - dot(p.normal, m).abs()).abs() <= 1e-12);
            }
        }
    }
}

/// The second pair's line leans one way, is parallel to the first and leans the other way: the
/// plane is z = 0 each time, and it does not turn over.
#[test]
fn a_plane_through_two_pairs_keeps_its_face_as_a_wall_turns() {
    let ground = plane(ORIGIN, Z, X);
    let front = plane(ORIGIN, Y, X);
    let normal = |t: f64| {
        let back = plane([0.0, 1.0, 0.0], [-t, 1.0, 0.0], Z);
        plane_through_plane_pairs([&ground, &front], [&ground, &back])
            .unwrap()
            .normal
    };
    let level = normal(0.0);
    for t in [-0.01, -1e-7, 1e-7, 0.01] {
        assert_close(normal(t), level, 1e-12);
    }
}

#[test]
fn pairs_of_planes_that_give_no_plane_refuse() {
    let x0 = plane(ORIGIN, X, Y);
    let x4 = plane([4.0, 0.0, 0.0], X, Y);
    let y0 = plane(ORIGIN, Y, X);
    let z4 = plane([0.0, 0.0, 4.0], Z, X);
    for (first, second, refusal) in [
        ([&x0, &x4], [&y0, &z4], DatumRefusal::ParallelPlanes),
        ([&y0, &z4], [&x0, &x4], DatumRefusal::ParallelPlanes),
        ([&x0, &y0], [&y0, &x0], DatumRefusal::CollinearPoints),
        ([&x4, &z4], [&x0, &y0], DatumRefusal::NotCoplanar),
    ] {
        assert_eq!(
            plane_through_plane_pairs(first, second),
            Err(Error::Datum(refusal))
        );
    }
}

#[test]
fn three_box_corners_give_their_plane() {
    let p = plane_through_points([0.0, 0.0, 20.0], [40.0, 0.0, 20.0], [40.0, 30.0, 0.0]).unwrap();
    let s = 13f64.sqrt().recip();
    assert_along(p.normal, [0.0, 2.0 * s, 3.0 * s], 1e-12);
    assert_close(p.origin, [0.0, 0.0, 20.0], 1e-12);
    assert_close(p.x, X, 1e-12);
    assert!(dot(sub([0.0, 30.0, 0.0], p.origin), p.normal).abs() <= 1e-9);
}

#[test]
fn collinear_and_coincident_points_refuse() {
    assert_eq!(
        plane_through_points(ORIGIN, [10.0, 10.0, 10.0], [20.0, 20.0, 20.0]),
        Err(Error::Datum(DatumRefusal::CollinearPoints))
    );
    assert_eq!(
        plane_through_points([1.0, 2.0, 3.0], [1.0, 2.0, 3.0], ORIGIN),
        Err(Error::Datum(DatumRefusal::CoincidentPoints))
    );
}

#[test]
fn a_point_on_the_axis_refuses() {
    let axis = line(ORIGIN, Z);
    assert_eq!(
        plane_through_line_and_point(&axis, [0.0, 0.0, 50.0]),
        Err(Error::Datum(DatumRefusal::PointOnAxis))
    );
    let p = plane_through_line_and_point(&axis, [5.0, 0.0, 0.0]).unwrap();
    assert_along(p.normal, Y, 1e-12);
}

#[test]
fn the_midplane_of_a_plane_with_itself_is_the_plane() {
    let xy = plane(ORIGIN, Z, X);
    let m = midplane(&xy, &xy).unwrap();
    assert_close(m.origin, ORIGIN, 1e-12);
    assert_along(m.normal, Z, 1e-12);
    assert_along(m.x, X, 1e-12);
}

#[test]
fn the_midplane_of_parallel_planes_is_half_way() {
    let xy = plane(ORIGIN, Z, X);
    let z10 = plane([0.0, 0.0, 10.0], Z, X);
    let m = midplane(&xy, &z10).unwrap();
    assert_close(m.origin, [0.0, 0.0, 5.0], 1e-9);
}

#[test]
fn the_midplane_of_meeting_planes_bisects() {
    let xy = plane(ORIGIN, Z, X);
    let xz = plane(ORIGIN, Y, X);
    let m = midplane(&xy, &xz).unwrap();
    let s = 2f64.sqrt().recip();
    assert_along(m.normal, [0.0, -s, s], 1e-12);
    assert_along(m.x, X, 1e-12);
}

#[test]
fn a_perpendicular_plane_through_a_diagonal() {
    let xy = plane(ORIGIN, Z, X);
    let diagonal = line(ORIGIN, [1.0, 1.0, 0.0]);
    let p = plane_perpendicular_through_line(&xy, &diagonal).unwrap();
    let s = 2f64.sqrt().recip();
    assert_along(p.normal, [s, -s, 0.0], 1e-12);
    assert_along(p.x, [s, s, 0.0], 1e-12);
}

#[test]
fn a_line_square_to_the_plane_refuses() {
    let xy = plane(ORIGIN, Z, X);
    let axis = line(ORIGIN, Z);
    assert_eq!(
        plane_perpendicular_through_line(&xy, &axis),
        Err(Error::Datum(DatumRefusal::LineSquareToPlane))
    );
}

#[test]
fn xy_turned_30_degrees_about_x() {
    let xy = plane(ORIGIN, Z, X);
    let x_axis = line(ORIGIN, X);
    let turned = plane_at_angle(&xy, &x_axis, 30f64.to_radians()).unwrap();
    assert_close(turned.normal, [0.0, -0.5, 3f64.sqrt() / 2.0], 1e-12);
}

#[test]
fn xy_turned_about_its_own_normal_is_xy() {
    let xy = plane([3.0, 4.0, 0.0], Z, X);
    let z_axis = line([3.0, 4.0, 0.0], Z);
    let turned = plane_at_angle(&xy, &z_axis, 0.7).unwrap();
    assert_along(turned.normal, Z, 1e-12);
    assert_close(turned.origin, [3.0, 4.0, 0.0], 1e-12);
}

#[test]
fn a_turn_is_about_the_world_axis() {
    let p = plane(ORIGIN, Y, X);
    let z_axis = line(ORIGIN, Z);
    let turned = plane_at_angle(&p, &z_axis, FRAC_PI_2).unwrap();
    assert_close(turned.normal, [-1.0, 0.0, 0.0], 1e-12);
    assert_close(turned.x, Y, 1e-12);
}

#[test]
fn a_frame_from_axes_is_square() {
    let p = plane_from_axes(ORIGIN, X, [0.0, 0.0, -1.0]).unwrap();
    assert_close(p.normal, Y, 1e-12);
}

#[test]
fn a_plane_y_is_normal_cross_x() {
    let xy = plane(ORIGIN, Z, X);
    assert_close(plane_y(&xy).unwrap(), Y, 1e-12);
}

#[test]
fn a_square_to_a_line_is_its_plane() {
    let l = line([1.0, 2.0, 3.0], Z);
    let p = plane_square_to_line(&l, [1.0, 2.0, 3.0]).unwrap();
    assert_along(p.normal, Z, 1e-12);
    assert_close(p.origin, [1.0, 2.0, 3.0], 1e-12);
}

#[test]
fn a_line_through_two_points_is_their_direction() {
    let l = line_through_points([0.0, 0.0, 0.0], [0.0, 0.0, 4.0]).unwrap();
    assert_along(l.direction, Z, 1e-12);
    assert_eq!(
        line_through_points(ORIGIN, ORIGIN),
        Err(Error::Datum(DatumRefusal::CoincidentPoints))
    );
}

#[test]
fn centroid_of_two_points_and_the_refusal_of_one() {
    assert_close(
        centroid(&[ORIGIN, [2.0, 4.0, 6.0]]).unwrap(),
        [1.0, 2.0, 3.0],
        1e-12,
    );
    assert_eq!(centroid(&[ORIGIN]), Err(Error::Argument));
}

#[test]
fn a_coordinate_not_finite_is_an_argument_error() {
    let xy = plane(ORIGIN, Z, X);
    let nan = plane([f64::NAN, 0.0, 0.0], Z, X);
    assert_eq!(planes_meet(&xy, &nan), Err(Error::Argument));
    assert_eq!(
        centroid(&[ORIGIN, [f64::INFINITY, 0.0, 0.0]]),
        Err(Error::Argument)
    );
}

#[test]
fn the_tangent_of_a_sphere_at_a_point() {
    let sphere = Analytic::Sphere {
        centre: [0.0, 0.0, 60.0],
        radius: 5.0,
    };
    let (foot, normal) = surface_foot_and_normal(&sphere, [0.0, 3.0, 64.0]).unwrap();
    assert_close(foot, [0.0, 3.0, 64.0], 1e-9);
    assert_close(normal, [0.0, 0.6, 0.8], 1e-12);
    assert_close(surface_centre(&sphere).unwrap(), [0.0, 0.0, 60.0], 1e-12);
}

#[test]
fn a_cylinder_has_its_axis_and_a_plane_none() {
    let cylinder = Analytic::Cylinder {
        origin: [60.0, 0.0, 0.0],
        axis: Z,
        radius: 5.0,
    };
    let axis = surface_axis(&cylinder).unwrap();
    assert_along(axis.direction, Z, 1e-12);
    assert!(off_line([60.0, 0.0, 0.0], &axis) <= 1e-12);
    let top = Analytic::Plane {
        point: [0.0, 0.0, 20.0],
        normal: Z,
    };
    assert_eq!(
        surface_axis(&top),
        Err(Error::Datum(DatumRefusal::NoAxis { face: None }))
    );
}

#[test]
fn a_sketch_arc_is_its_circle() {
    let arc = Curve::Circle {
        frame: Frame {
            origin: ORIGIN,
            x_axis: X,
            y_axis: Y,
        },
        radius: 10.0,
    };
    let c = curve_circle(&arc).unwrap();
    assert_close(c.centre, ORIGIN, 1e-9);
    assert_along(c.axis, Z, 1e-12);
    assert!((c.radius - 10.0).abs() <= 1e-9);
    assert_eq!(
        curve_circle(&Curve::Line {
            start: ORIGIN,
            end: [40.0, 0.0, 0.0]
        }),
        Err(Error::Datum(DatumRefusal::NotCircular { edge: None }))
    );
}

#[test]
fn point_along_curve_on_an_arc_is_its_third() {
    let arc = Curve::Circle {
        frame: Frame {
            origin: ORIGIN,
            x_axis: X,
            y_axis: Y,
        },
        radius: 10.0,
    };
    let along = point_along_curve(&arc, [0.0, FRAC_PI_2], 1.0 / 3.0).unwrap();
    assert_close(along.point, [8.660254037844386, 5.0, 0.0], 1e-9);
    assert_eq!(
        point_along_curve(&arc, [0.0, FRAC_PI_2], 1.5),
        Err(Error::Datum(DatumRefusal::PastEnd { fraction: 1.5 }))
    );
}

/// A plane along a path whose directions are read through ops itself, as a design's edge path
/// is: the reading runs outside a kernel call, so it is not refused as reentered. A quarter of
/// the way round a circle of radius 10 in XY, anticlockwise, the plane faces out of the circle.
#[test]
fn a_plane_along_a_circle_read_through_ops_faces_out() {
    let circle = Curve::Circle {
        frame: Frame {
            origin: ORIGIN,
            x_axis: X,
            y_axis: Y,
        },
        radius: 10.0,
    };
    let interval = [0.0, std::f64::consts::TAU];
    let directions = path_directions(|s| {
        point_along_curve(&circle, interval, s)
            .ok()
            .map(|a| a.tangent)
    });
    assert!(directions.len() > 16, "{directions:?}");
    let at = point_along_curve(&circle, interval, 0.25).unwrap();
    let p = plane_along_path(at.point, at.tangent, &[], &directions).unwrap();
    assert_close(p.normal, Y, 1e-9);
    assert_close(p.x, [-1.0, 0.0, 0.0], 1e-9);
}

#[test]
fn the_box_edge_is_a_line_through_its_corner() {
    let record = box_record();
    let edge = box_edge_at_y30_z20(&record);
    let l = edge_line(&record, edge).unwrap();
    assert_along(l.direction, X, 1e-12);
    assert!(off_line([0.0, 30.0, 20.0], &l) <= 1e-9);
}

#[test]
fn a_box_face_has_no_axis_and_no_centre() {
    let record = box_record();
    let top = face_where(&record, |s| matches!(s, Surface::Plane { .. }));
    assert_eq!(
        face_axis(&record, top),
        Err(Error::Datum(DatumRefusal::NoAxis { face: Some(top) }))
    );
    assert_eq!(
        face_centre(&record, top),
        Err(Error::Datum(DatumRefusal::NoCentre { face: Some(top) }))
    );
}

#[test]
fn the_nearest_vertex_is_the_corner() {
    let record = box_record();
    let (index, p) = nearest_vertex(&record, [41.0, 31.0, 21.0]).unwrap();
    assert_close(p, [40.0, 30.0, 20.0], 1e-12);
    assert_close(record.vertices[index].point, [40.0, 30.0, 20.0], 1e-12);
}

#[test]
fn a_body_with_no_vertex_has_no_nearest_one() {
    let mut record = box_record();
    record.vertices.clear();
    assert_eq!(
        nearest_vertex(&record, [0.0, 0.0, 0.0]),
        Err(Error::Datum(DatumRefusal::NoVertex))
    );
}

#[test]
fn an_edge_past_the_record_is_an_argument_error() {
    let record = box_record();
    assert_eq!(edge_line(&record, 10_000), Err(Error::Argument));
}

#[test]
fn the_cylinder_side_has_the_axis() {
    let record = cylinder_record();
    let side = face_where(&record, |s| matches!(s, Surface::Cylinder { .. }));
    let axis = face_axis(&record, side).unwrap();
    assert_along(axis.direction, Z, 1e-12);
    assert!(off_line([60.0, 0.0, 0.0], &axis) <= 1e-9);
}

#[test]
fn the_cylinder_rim_is_not_a_line_and_is_its_circle() {
    let record = cylinder_record();
    let rim = edge_where(
        &record,
        |c| matches!(c, Curve::Circle { frame, .. } if frame.origin[2] == 10.0),
    );
    assert_eq!(
        edge_line(&record, rim),
        Err(Error::Datum(DatumRefusal::NotStraight { edge: Some(rim) }))
    );
    let c = edge_circle(&record, rim).unwrap();
    assert_close(c.centre, [60.0, 0.0, 10.0], 1e-9);
    assert!((c.radius - 5.0).abs() <= 1e-9);
}

#[test]
fn a_seam_line_is_not_a_circle() {
    let record = cylinder_record();
    let seam = edge_where(&record, |c| matches!(c, Curve::Line { .. }));
    assert_eq!(
        edge_circle(&record, seam),
        Err(Error::Datum(DatumRefusal::NotCircular { edge: Some(seam) }))
    );
}

#[test]
fn the_normal_of_a_cylinder_runs_through_its_axis() {
    let record = cylinder_record();
    let side = face_where(&record, |s| matches!(s, Surface::Cylinder { .. }));
    let n = normal_line(&record, side, [66.0, 8.0, 5.0]).unwrap();
    assert_close(n.origin, [63.0, 4.0, 5.0], 1e-9);
    assert!(off_line([60.0, 0.0, 5.0], &n) <= 1e-9);
}

#[test]
fn the_normal_to_a_cylinder_on_its_axis_refuses() {
    let record = cylinder_record();
    let side = face_where(&record, |s| matches!(s, Surface::Cylinder { .. }));
    assert_eq!(
        normal_line(&record, side, [60.0, 0.0, 5.0]),
        Err(Error::Datum(DatumRefusal::PointOnAxis))
    );
}

#[test]
fn the_tangent_plane_of_a_sphere_in_a_record() {
    let record = sphere_record();
    let sphere = face_where(&record, |s| matches!(s, Surface::Sphere { .. }));
    let p = tangent_plane(&record, sphere, [0.0, 3.0, 64.0]).unwrap();
    assert_close(p.origin, [0.0, 3.0, 64.0], 1e-9);
    assert_close(p.normal, [0.0, 0.6, 0.8], 1e-12);
    assert_close(
        face_centre(&record, sphere).unwrap(),
        [0.0, 0.0, 60.0],
        1e-9,
    );
}

#[test]
fn a_point_along_a_box_edge_is_a_quarter_along() {
    let record = box_record();
    let edge = box_edge_at_y30_z20(&record);
    let along = point_along_edge(&record, edge, 0.25).unwrap();
    assert_close(along.point, [10.0, 30.0, 20.0], 1e-9);
    assert_along(along.tangent, X, 1e-12);
    assert_eq!(
        point_along_edge(&record, edge, 1.5),
        Err(Error::Datum(DatumRefusal::PastEnd { fraction: 1.5 }))
    );
}

#[test]
fn a_point_along_a_line_and_an_arc_is_on_the_arc_past_the_line() {
    // a line of 10 along X, then the quarter arc of radius 10 about (10,10,0) from (10,0,0) to
    // (20,10,0): half way round the arc is 10 + 5 pi / 2 along, at (10 + 5 sqrt2, 10 - 5 sqrt2)
    let line = Curve::Line {
        start: ORIGIN,
        end: [10.0, 0.0, 0.0],
    };
    let arc = Curve::Circle {
        frame: Frame {
            origin: [10.0, 10.0, 0.0],
            x_axis: X,
            y_axis: Y,
        },
        radius: 10.0,
    };
    let total = 10.0 + 5.0 * std::f64::consts::PI;
    let chain = [(line, [0.0, 1.0]), (arc, [-FRAC_PI_2, 0.0])];
    let a = point_along_curves(&chain, (10.0 + 2.5 * std::f64::consts::PI) / total).unwrap();
    let s = 5.0 * 2f64.sqrt();
    assert_close(a.point, [10.0 + s, 10.0 - s, 0.0], a.bound);
    assert_eq!(
        point_along_curves(&chain, 1.5),
        Err(Error::Datum(DatumRefusal::PastEnd { fraction: 1.5 }))
    );
    assert_eq!(point_along_curves(&[], 0.5), Err(Error::Argument));
}

#[test]
fn a_plane_through_a_point_keeps_its_frame() {
    // a tilted base: normal (0, 0.6, 0.8), x along X, origin (1,2,3); through (4,5,6) the
    // origin moves 0.6 * 3 + 0.8 * 3 = 4.2 along the normal, to (1, 4.52, 6.36)
    let base = plane([1.0, 2.0, 3.0], [0.0, 0.6, 0.8], X);
    let p = plane_through_point(&base, [4.0, 5.0, 6.0]).unwrap();
    // the kernel unitises the normal (a few rounded operations of it), then a dot, a product
    // and a sum on coordinates up to 6
    let gamma = solidcore::nurbs::math::gamma;
    assert_close(p.normal, [0.0, 0.6, 0.8], gamma(4));
    assert_close(p.origin, [1.0, 4.52, 6.36], gamma(12) * 6.0);
    assert_eq!(p.x, X);
    assert_eq!(
        plane_through_point(&base, [f64::NAN, 0.0, 0.0]),
        Err(Error::Argument)
    );
}

/// The box edge along X at y 30, z 20 runs from x 0 to x 40. Beside (43, 30.5, 20) it runs along
/// X, 0.5 across and 3 past its end; the farther end is the root of 43² + 0.5² away. The rim of
/// the cylinder of radius 5 about (60, 0) runs along Y beside (66, 0, 10), 1 across, and closed.
#[test]
fn an_edge_runs_beside_a_point_past_its_end() {
    let body = make_box([0.0, 0.0, 0.0], [40.0, 30.0, 20.0]).unwrap();
    let (record, order) = body.to_record().unwrap();
    let edge = box_edge_at_y30_z20(&record);
    let b = edge_beside(&body, &order, &record, edge, [43.0, 30.5, 20.0])
        .unwrap()
        .unwrap();
    assert_along(b.direction, X, 1e-12);
    assert!((b.across - 0.5).abs() < 1e-9 && (b.past - 3.0).abs() < 1e-9);
    assert!((b.to_end.unwrap() - 1849.25_f64.sqrt()).abs() < 1e-9);

    let body = make_cylinder([60.0, 0.0, 0.0], 5.0, 10.0).unwrap();
    let (record, order) = body.to_record().unwrap();
    let rim = edge_where(
        &record,
        |c| matches!(c, Curve::Circle { frame, .. } if frame.origin[2] == 10.0),
    );
    let b = edge_beside(&body, &order, &record, rim, [66.0, 0.0, 10.0])
        .unwrap()
        .unwrap();
    assert_along(b.direction, Y, 1e-9);
    assert!((b.across - 1.0).abs() < 1e-9 && b.past < 1e-4);
    assert_eq!(b.to_end, None);
    assert_eq!(
        edge_beside(&body, &order, &record, 99, ORIGIN),
        Err(Error::Argument)
    );
}

/// A cubic whose first two control points are one has no first derivative at its start. An edge on
/// it, from (0, 0) by (6, 4) to (10, 0), still runs towards (6, 4) beside a point off that end,
/// and along the leg from (6, 4) to (10, 0) beside one off its other end. A derivative of no
/// length gives no direction.
#[test]
fn an_edge_with_no_derivative_at_its_end_runs_the_way_it_leaves_it() {
    use crate::sweep::{extrude, Curve as Section, DraftCorner};
    let points = [[0.0, 0.0], [0.0, 0.0], [6.0, 4.0], [10.0, 0.0]];
    let profile = [
        Section::Nurbs {
            degree: 3,
            points: points.iter().map(|&[x, y]| [x, y, 0.0, 1.0]).collect(),
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        },
        Section::Line {
            start: [10.0, 0.0, 0.0],
            end: ORIGIN,
        },
    ];
    let body = extrude(&profile, Z, 5.0, 0.0, DraftCorner::Tangent, true).unwrap();
    let (record, order) = body.to_record().unwrap();
    let edge = edge_where(
        &record,
        |c| matches!(c, Curve::Spline { points, .. } if points.iter().all(|p| p[2] == 0.0)),
    );
    let beside = |p: Point| edge_beside(&body, &order, &record, edge, p).unwrap();
    let b = beside([-3.0, -1.0, 0.0]).unwrap();
    let out = 52.0_f64.sqrt();
    assert_along(b.direction, [6.0 / out, 4.0 / out, 0.0], 1e-6);
    let b = beside([12.0, -2.0, 0.0]).unwrap();
    let leg = std::f64::consts::FRAC_1_SQRT_2;
    assert_along(b.direction, [leg, -leg, 0.0], 1e-9);
    assert_eq!(cad_geom::vector::unit(ORIGIN), None);
}
