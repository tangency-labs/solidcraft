//! solidcore's datum constructions ([`Datums`]): the record's values in and out of solidcore-ops'
//! datum constructions, the refusals typed. Each expected value is a closed form.
#![allow(clippy::unwrap_used, clippy::panic)]
use solidcore_ops::datum::DatumRefusal;
use solidcore_record::brep::Curve;
use solidcore_record::{Plane, Vec3};
use solidcraft_geom::UnitVec3;
use solidcraft_geom::prelude::*;
use solidcraft_kernel_api::datum::{DatumRefused, Datums};

use crate::backend::Solidcore;
use crate::point_path::{SpaceBezier, record_curves};
use crate::{Body, FaceSurface, PathSeg};

const TOL: f64 = 1e-12;

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn assert_near(a: Vec3, b: Vec3, tol: f64) {
    assert!((a.x - b.x).abs() <= tol && (a.y - b.y).abs() <= tol && (a.z - b.z).abs() <= tol, "{a:?} is not {b:?} within {tol}");
}

fn z_unit() -> UnitVec3 {
    UnitVec3::new(Vec3::Z).unwrap()
}

/// Two planes meet on the line through the X axis (XY and XZ).
#[test]
fn two_planes_meet_on_their_line() {
    let (origin, dir) = Solidcore.planes_meet(&Plane::XY, &Plane::XZ).unwrap();
    assert!((dir.x.abs() - 1.0).abs() <= TOL, "{dir:?}");
    assert!(dir.y.abs() <= TOL && dir.z.abs() <= TOL, "{dir:?}");
    assert!(origin.y.abs() <= TOL && origin.z.abs() <= TOL, "{origin:?}");
}

/// Parallel planes meet in no line: a typed refusal.
#[test]
fn parallel_planes_are_a_typed_refusal() {
    let offset = Plane { origin: v(0.0, 0.0, 5.0), ..Plane::XY };
    assert_eq!(Solidcore.planes_meet(&Plane::XY, &offset), Err(DatumRefused::Refused(DatumRefusal::ParallelPlanes)));
}

/// The three coordinate planes meet at the origin.
#[test]
fn three_planes_meet_at_the_origin() {
    let p = Solidcore.three_planes(&Plane::XY, &Plane::XZ, &Plane::YZ).unwrap();
    assert_near(p, Vec3::ZERO, TOL);
}

/// The plane of three points keeps the frame the points give: origin a, x along b - a, y along c.
#[test]
fn plane_through_three_points_keeps_its_frame() {
    let p = Solidcore.plane_through_points(v(0.0, 0.0, 0.0), v(2.0, 0.0, 0.0), v(0.0, 3.0, 0.0)).unwrap();
    assert_near(p.origin, Vec3::ZERO, TOL);
    assert_near(p.x, v(1.0, 0.0, 0.0), TOL);
    assert_near(p.y, v(0.0, 1.0, 0.0), TOL);
}

/// Three points on one line have no plane.
#[test]
fn collinear_points_refuse() {
    assert_eq!(
        Solidcore.plane_through_points(v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0), v(2.0, 0.0, 0.0)),
        Err(DatumRefused::Refused(DatumRefusal::CollinearPoints))
    );
}

/// A plane through a point keeps the base's frame and moves along the base's normal to the point.
#[test]
fn plane_through_point_keeps_the_base_frame() {
    let s = 0.5_f64;
    let c = 3.0_f64.sqrt() / 2.0;
    let base = Plane::new(Vec3::ZERO, v(1.0, 0.0, 0.0), v(0.0, c, s)).unwrap();
    let p = v(1.0, 2.0, 3.0);
    let d = p.y * -s + p.z * c;
    let got = Solidcore.plane_through_point(&base, p).unwrap();
    assert_near(got.x, base.x, TOL);
    assert_near(got.y, base.y, TOL);
    assert_near(got.origin, v(0.0, -s * d, c * d), 1e-12);
}

/// A cylinder's axis runs along its axis, and the foot of a point is the nearest point on it.
#[test]
fn cylinder_face_axis_and_foot() {
    let cyl = FaceSurface::Cylinder { origin: Vec3::ZERO, axis: z_unit(), radius: 5.0 };
    let (origin, dir) = Solidcore.surface_axis(cyl).unwrap();
    assert!((dir.z.abs() - 1.0).abs() <= TOL && dir.x.abs() <= TOL && dir.y.abs() <= TOL, "{dir:?}");
    assert!(origin.x.abs() <= TOL && origin.y.abs() <= TOL, "{origin:?}");
    let (foot, normal) = Solidcore.surface_foot_and_normal(cyl, v(10.0, 0.0, 3.0)).unwrap();
    assert_near(foot, v(5.0, 0.0, 3.0), TOL);
    assert_near(normal, v(1.0, 0.0, 0.0), TOL);
}

/// A sphere has a centre and no axis.
#[test]
fn sphere_has_a_centre_and_no_axis() {
    let s = FaceSurface::Sphere { center: v(1.0, 2.0, 3.0), radius: 4.0 };
    assert_near(Solidcore.surface_centre(s).unwrap(), v(1.0, 2.0, 3.0), TOL);
    assert_eq!(Solidcore.surface_axis(s), Err(DatumRefused::Refused(DatumRefusal::NoAxis { face: None })));
}

/// A box edge is a line; a cylinder's rim is a circle, and no line.
#[test]
fn box_edge_is_a_line_and_cylinder_rim_a_circle() {
    let b = crate::box_solid(Vec3::ZERO, v(10.0, 20.0, 30.0)).unwrap();
    let i = (0..b.record().edges.len()).find(|&i| Solidcore.edge_line(b.record(), i).is_ok()).unwrap();
    let (_, dir) = Solidcore.edge_line(b.record(), i).unwrap();
    assert!((dir.x.abs() + dir.y.abs() + dir.z.abs() - 1.0).abs() <= TOL, "{dir:?}");

    let c: Body = crate::cylinder(Vec3::ZERO, Vec3::Z, 5.0, 10.0).unwrap();
    let j = (0..c.record().edges.len()).find(|&j| matches!(c.record().edges[j].curve, Curve::Circle { .. })).unwrap();
    let (centre, axis, radius) = Solidcore.edge_circle(c.record(), j).unwrap();
    assert!(centre.x.abs() <= TOL && centre.y.abs() <= TOL, "{centre:?}");
    assert!((axis.z.abs() - 1.0).abs() <= TOL, "{axis:?}");
    assert!((radius - 5.0).abs() <= TOL, "{radius}");
    assert_eq!(Solidcore.edge_line(c.record(), j), Err(DatumRefused::Refused(DatumRefusal::NotStraight { edge: Some(j) })));
}

/// Along a line edge the point a quarter of the way is 2.5 from its start vertex.
#[test]
fn along_a_line_edge() {
    let b = crate::box_solid(Vec3::ZERO, v(10.0, 20.0, 30.0)).unwrap();
    let rec = b.record();
    let i = (0..rec.edges.len())
        .find(|&i| {
            let [s, e] = rec.edges[i].vertices.map(|k| rec.vertices[k as usize].point);
            let on_x_axis = |p: [f64; 3]| p[1] == 0.0 && p[2] == 0.0;
            on_x_axis(s) && on_x_axis(e) && (s[0] - e[0]).abs() == 10.0
        })
        .unwrap();
    let [s, e] = rec.edges[i].vertices.map(|k| rec.vertices[k as usize].point);
    let start = v(s[0], s[1], s[2]);
    let end = v(e[0], e[1], e[2]);
    let (p, _) = Solidcore.point_along_edge(b.record(), i, 0.25).unwrap();
    assert_near(p, start + (end - start) * 0.25, TOL);
    assert_eq!(Solidcore.point_along_edge(b.record(), i, 1.5), Err(DatumRefused::Refused(DatumRefusal::PastEnd { fraction: 1.5 })));
}

/// A line segment and a cubic Bezier along the same axis: the half-length point is at x = 2.
#[test]
fn record_curves_of_a_line_and_a_bezier_chain() {
    let bez = SpaceBezier::cubic([v(1.0, 0.0, 0.0), v(2.0, 0.0, 0.0), v(3.0, 0.0, 0.0), v(4.0, 0.0, 0.0)]).unwrap();
    let segs = [PathSeg::Line { a: Vec3::ZERO, b: v(1.0, 0.0, 0.0) }, PathSeg::Bezier(bez)];
    let curves = record_curves(&segs).unwrap();
    assert_eq!(curves.len(), 2);
    let (p, t) = Solidcore.point_along_curves(&curves, 0.5).unwrap();
    assert_near(p, v(2.0, 0.0, 0.0), 1e-6);
    assert_near(t, v(1.0, 0.0, 0.0), 1e-6);
}

/// The arc from (2,0,0) a quarter turn about +Z is the circle's point (0,2,0) at its end, and its
/// circle is the centre, axis and radius it was drawn with.
#[test]
fn arc_curve_is_the_drawn_arc() {
    let arc = Solidcore.arc_curve(Vec3::ZERO, Vec3::Z, 2.0, v(2.0, 0.0, 0.0), std::f64::consts::FRAC_PI_2).unwrap();
    let (p, _) = Solidcore.point_along_curves(std::slice::from_ref(&arc), 1.0).unwrap();
    assert_near(p, v(0.0, 2.0, 0.0), 1e-9);
    let (centre, axis, radius) = Solidcore.curve_circle(&arc.0).unwrap();
    assert_near(centre, Vec3::ZERO, 1e-9);
    assert_near(axis, Vec3::Z, 1e-9);
    assert!((radius - 2.0).abs() <= 1e-9, "{radius}");
}

/// Two lines' midpoint sits between their closest points: crossing lines meet at the origin.
#[test]
fn lines_closest_of_crossing_lines_is_the_crossing() {
    let a = (Vec3::ZERO, v(1.0, 0.0, 0.0));
    let b = (Vec3::ZERO, v(0.0, 1.0, 0.0));
    assert_near(Solidcore.lines_closest(a, b).unwrap(), Vec3::ZERO, TOL);
}

/// The centroid of two points is their midpoint; a line through two points runs along them.
#[test]
fn centroid_and_line_through_points_are_closed_form() {
    assert_near(Solidcore.centroid(&[v(0.0, 0.0, 0.0), v(2.0, 4.0, 6.0)]).unwrap(), v(1.0, 2.0, 3.0), TOL);
    let (_, dir) = Solidcore.line_through_points(v(0.0, 0.0, 0.0), v(0.0, 0.0, 5.0)).unwrap();
    assert_near(dir, v(0.0, 0.0, 1.0), TOL);
    let meet = Solidcore.line_meets_plane((Vec3::ZERO, v(0.0, 0.0, 1.0)), &Plane::XY).unwrap();
    assert_near(meet, Vec3::ZERO, TOL);
}
