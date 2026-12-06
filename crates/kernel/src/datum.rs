//! Datum constructions for the construct commands: the planes, axes and points a model is laid
//! out on, computed by solidcore-ops' datum module. This module moves SolidCraft's types to ops
//! and back; it computes nothing itself. A refusal stays typed as [`KernelError::Datum`].

use solidcore_ops::datum as od;
use solidcore_record::brep::{Brep, Curve, Frame};
use solidcore_record::{Plane, Vec3};
use solidcraft_geom::prelude::*;

pub use solidcore_ops::datum::DatumRefusal;

use crate::point_path::sketch_record_curve;
use crate::{Body, FaceSurface, KernelError, PathSeg, Result};

type Pair = (Vec3, Vec3);

fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

fn vec3(a: [f64; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

fn line((origin, direction): Pair) -> od::Line {
    od::Line { origin: arr(origin), direction: arr(direction) }
}

fn line_out(l: od::Line) -> Pair {
    (vec3(l.origin), vec3(l.direction))
}

fn plane(p: &Plane) -> od::Plane {
    od::Plane { origin: arr(p.origin), normal: arr(p.normal()), x: arr(p.x) }
}

/// The plane ops returns, with its y axis (`normal × x`) from ops.
fn of_plane(what: &str, p: od::Plane) -> Result<Plane> {
    let y = od::plane_y(&p).map_err(|e| err(what, e))?;
    Ok(Plane { origin: vec3(p.origin), x: vec3(p.x), y: vec3(y) })
}

fn analytic(s: FaceSurface) -> od::Analytic {
    match s {
        FaceSurface::Plane { normal, point } => od::Analytic::Plane { point: arr(point), normal: arr(normal.vec()) },
        FaceSurface::Cylinder { origin, axis, radius } => od::Analytic::Cylinder { origin: arr(origin), axis: arr(axis.vec()), radius },
        FaceSurface::Cone { apex, axis, half_angle } => od::Analytic::Cone { apex: arr(apex), axis: arr(axis.vec()), half_angle },
        FaceSurface::Sphere { center, radius } => od::Analytic::Sphere { centre: arr(center), radius },
        FaceSurface::Torus { center, axis, major, minor } => od::Analytic::Torus { centre: arr(center), axis: arr(axis.vec()), major, minor },
    }
}

/// Maps an ops error to the kernel's: a refusal stays typed.
fn err(what: &str, e: solidcore_ops::Error) -> KernelError {
    match e {
        solidcore_ops::Error::Datum(r) => KernelError::Datum(r),
        solidcore_ops::Error::Argument => KernelError::Invalid(format!("{what}: a number is not finite, or an index is past its list")),
        solidcore_ops::Error::Internal(m) => KernelError::Internal(format!("{what}: {m}")),
        other => KernelError::Failed(format!("{what}: {other}")),
    }
}

/// The record of an exact body: a mesh body has no exact edges.
fn exact_record(b: &Body) -> Result<&Brep> {
    if b.is_mesh() {
        return Err(KernelError::Invalid("a mesh body has no exact edges".into()));
    }
    Ok(b.record())
}

/// The line of two planes, as (origin, unit direction).
pub fn planes_meet(a: &Plane, b: &Plane) -> Result<Pair> {
    od::planes_meet(&plane(a), &plane(b)).map(line_out).map_err(|e| err("planes_meet", e))
}

/// The point three planes share.
pub fn three_planes(a: &Plane, b: &Plane, c: &Plane) -> Result<Vec3> {
    od::three_planes(&plane(a), &plane(b), &plane(c)).map(vec3).map_err(|e| err("three_planes", e))
}

/// The point where a line meets a plane.
pub fn line_meets_plane(l: Pair, p: &Plane) -> Result<Vec3> {
    od::line_meets_plane(&line(l), &plane(p)).map(vec3).map_err(|e| err("line_meets_plane", e))
}

/// The midpoint of the closest points of two lines (the gap is ops' and is not kept here).
pub fn lines_closest(a: Pair, b: Pair) -> Result<Vec3> {
    od::lines_closest(&line(a), &line(b)).map(|(mid, _gap)| vec3(mid)).map_err(|e| err("lines_closest", e))
}

/// The line through two points, along `b - a`.
pub fn line_through_points(a: Vec3, b: Vec3) -> Result<Pair> {
    od::line_through_points(arr(a), arr(b)).map(line_out).map_err(|e| err("line_through_points", e))
}

/// The centroid of two or more points.
pub fn centroid(points: &[Vec3]) -> Result<Vec3> {
    let pts: Vec<[f64; 3]> = points.iter().map(|p| arr(*p)).collect();
    od::centroid(&pts).map(vec3).map_err(|e| err("centroid", e))
}

/// The plane both lines lie in (origin on `a`, x along `a`).
pub fn plane_through_lines(a: Pair, b: Pair) -> Result<Plane> {
    od::plane_through_lines(&line(a), &line(b)).map_err(|e| err("plane_through_lines", e)).and_then(|p| of_plane("plane_through_lines", p))
}

/// The plane through three points: origin `a`, x along `b - a`.
pub fn plane_through_points(a: Vec3, b: Vec3, c: Vec3) -> Result<Plane> {
    od::plane_through_points(arr(a), arr(b), arr(c)).map_err(|e| err("plane_through_points", e)).and_then(|p| of_plane("plane_through_points", p))
}

/// The plane through a line and a point off it.
pub fn plane_through_line_and_point(l: Pair, p: Vec3) -> Result<Plane> {
    od::plane_through_line_and_point(&line(l), arr(p))
        .map_err(|e| err("plane_through_line_and_point", e))
        .and_then(|q| of_plane("plane_through_line_and_point", q))
}

/// The plane halfway between two planes.
pub fn midplane(a: &Plane, b: &Plane) -> Result<Plane> {
    od::midplane(&plane(a), &plane(b)).map_err(|e| err("midplane", e)).and_then(|p| of_plane("midplane", p))
}

/// The plane through a line, square to a plane.
pub fn plane_perpendicular_through_line(p: &Plane, l: Pair) -> Result<Plane> {
    od::plane_perpendicular_through_line(&plane(p), &line(l))
        .map_err(|e| err("plane_perpendicular_through_line", e))
        .and_then(|q| of_plane("plane_perpendicular_through_line", q))
}

/// The plane `base` moved along its normal to hold `p`, its frame kept.
pub fn plane_through_point(base: &Plane, p: Vec3) -> Result<Plane> {
    od::plane_through_point(&plane(base), arr(p)).map_err(|e| err("plane_through_point", e)).and_then(|q| of_plane("plane_through_point", q))
}

/// A plane turned `angle` radians about an axis (right-hand rule).
pub fn plane_at_angle(p: &Plane, axis: Pair, angle: f64) -> Result<Plane> {
    od::plane_at_angle(&plane(p), &line(axis), angle).map_err(|e| err("plane_at_angle", e)).and_then(|q| of_plane("plane_at_angle", q))
}

/// The plane that lies along a path at `origin`, where the path runs along `tangent`: it holds
/// the tangent (its x axis), stands square to the plane the path turns in and faces out of the
/// path's turn, or the side of the one of `walls` (outward face normals at `origin`) nearest its
/// normal. `direction_at(s)` is the path's direction `s` (0 to 1) of the way along it; it is
/// read before the kernel call, so it may call the kernel itself.
pub fn plane_along_path(origin: Vec3, tangent: Vec3, walls: &[Vec3], mut direction_at: impl FnMut(f64) -> Option<Vec3>) -> Result<Plane> {
    let directions = od::path_directions(|s| direction_at(s).map(arr));
    let walls: Vec<[f64; 3]> = walls.iter().map(|w| arr(*w)).collect();
    od::plane_along_path(arr(origin), arr(tangent), &walls, &directions)
        .map_err(|e| err("plane_along_path", e))
        .and_then(|q| of_plane("plane_along_path", q))
}

/// The point of a face's analytic surface nearest `p`, and its unit normal there.
pub fn surface_foot_and_normal(s: FaceSurface, p: Vec3) -> Result<Pair> {
    od::surface_foot_and_normal(&analytic(s), arr(p)).map(|(foot, normal)| (vec3(foot), vec3(normal))).map_err(|e| err("surface_foot_and_normal", e))
}

/// The point where an analytic surface turns towards `towards`, `angle` about its axis.
pub fn facing_point(s: FaceSurface, at: Vec3, towards: Vec3, angle: f64) -> Result<Vec3> {
    od::facing_point(&analytic(s), arr(at), arr(towards), angle).map(vec3).map_err(|e| err("facing_point", e))
}

/// The axis of a cylinder, cone or torus.
pub fn surface_axis(s: FaceSurface) -> Result<Pair> {
    od::surface_axis(&analytic(s)).map(line_out).map_err(|e| err("surface_axis", e))
}

/// The centre of a sphere or torus.
pub fn surface_centre(s: FaceSurface) -> Result<Vec3> {
    od::surface_centre(&analytic(s)).map(vec3).map_err(|e| err("surface_centre", e))
}

/// The line an edge's curve is, as (origin, unit direction).
pub fn edge_line(b: &Body, edge: usize) -> Result<Pair> {
    od::edge_line(exact_record(b)?, edge).map(line_out).map_err(|e| err("edge_line", e))
}

/// The circle an edge's curve is, as (centre, unit axis, radius).
pub fn edge_circle(b: &Body, edge: usize) -> Result<(Vec3, Vec3, f64)> {
    od::edge_circle(exact_record(b)?, edge).map(|c| (vec3(c.centre), vec3(c.axis), c.radius)).map_err(|e| err("edge_circle", e))
}

/// The circle a record curve is, as (centre, unit axis, radius).
pub fn curve_circle(c: &Curve) -> Result<(Vec3, Vec3, f64)> {
    od::curve_circle(c).map(|c| (vec3(c.centre), vec3(c.axis), c.radius)).map_err(|e| err("curve_circle", e))
}

/// The point a fraction of the way along a chain of record curves, and its unit tangent there.
pub fn point_along_curves(curves: &[(Curve, [f64; 2])], fraction: f64) -> Result<Pair> {
    od::point_along_curves(curves, fraction).map(|a| (vec3(a.point), vec3(a.tangent))).map_err(|e| err("point_along_curves", e))
}

/// The point a fraction of the way along edge `edge` from its start, and its unit tangent.
pub fn point_along_edge(b: &Body, edge: usize, fraction: f64) -> Result<Pair> {
    od::point_along_edge(exact_record(b)?, edge, fraction).map(|a| (vec3(a.point), vec3(a.tangent))).map_err(|e| err("point_along_edge", e))
}

/// The record curves of path segments, each with its interval, in order.
pub fn record_curves(segs: &[PathSeg]) -> Result<Vec<(Curve, [f64; 2])>> {
    segs.iter().map(record_curve).collect()
}

pub(crate) fn record_curve(seg: &PathSeg) -> Result<(Curve, [f64; 2])> {
    match seg {
        PathSeg::Line { a, b } => Ok((Curve::Line { start: arr(*a), end: arr(*b) }, [0.0, 1.0])),
        PathSeg::Bezier(z) => {
            let n = z.ctrl().len().checked_sub(1).ok_or_else(|| KernelError::Invalid("a Bezier span has no control points".into()))?;
            let knots = std::iter::repeat_n(0.0, n + 1).chain(std::iter::repeat_n(1.0, n + 1)).collect();
            let homogeneous = z.ctrl().iter().map(|h| [h.x, h.y, h.z, h.w]).collect();
            Ok((Curve::RationalSpline { knots, homogeneous }, [0.0, 1.0]))
        }
        PathSeg::Curve { plane, seg } => {
            sketch_record_curve(plane, seg).ok_or_else(|| KernelError::Invalid("a sketch segment has numbers that are not finite".into()))
        }
        PathSeg::Arc { .. } => Err(KernelError::Invalid("an arc segment: give the arc to arc_curve, which takes its radius".into())),
    }
}

/// The circle record curve of an arc about `center` with `normal` and `radius`, from `start`
/// turning `sweep` radians counter-clockwise about `normal`, on `[0, sweep]`.
pub fn arc_curve(center: Vec3, normal: Vec3, radius: f64, start: Vec3, sweep: f64) -> Result<(Curve, [f64; 2])> {
    let raw = od::Plane { origin: arr(center), normal: arr(normal), x: arr(start - center) };
    let y = od::plane_y(&raw).map_err(|e| err("arc_curve", e))?;
    let f = od::plane_from_axes(arr(center), arr(start - center), y).map_err(|e| err("arc_curve", e))?;
    Ok((Curve::Circle { frame: Frame { origin: arr(center), x_axis: f.x, y_axis: y }, radius }, [0.0, sweep]))
}
