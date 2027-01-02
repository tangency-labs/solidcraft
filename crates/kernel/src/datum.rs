//! The router's datum constructions ([`solidcraft_kernel_api::Datums`]), as
//! `solidcraft_kernel::datum`: the planes, axes and points a model is laid out on, from planes,
//! lines, points, analytic surfaces, edges and record curves. A construction's refusal reaches the
//! application typed ([`crate::KernelError::Datum`]).
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

#[cfg(feature = "solidcore")]
use solidcraft_kernel_api::Datums;
use solidcraft_kernel_api::OpKind;
use solidcraft_kernel_api::face_surface::FaceSurface;
use solidcraft_kernel_api::record::brep::Curve;
use solidcraft_kernel_api::record::{Plane, Vec3};

pub use solidcraft_kernel_api::datum::{DatumRefusal, DatumRefused, Line};
#[cfg(feature = "solidcore")]
pub use solidcraft_kernel_solidcore::point_path::record_curves;

#[cfg(not(feature = "solidcore"))]
use crate::stub::NO_KERNEL;
use crate::{Body, KernelError, Result, Which, which};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::backend::Solidcore;

/// The stub build's answer: no kernel constructs a datum.
#[cfg(not(feature = "solidcore"))]
fn unbuilt(what: &str) -> KernelError {
    KernelError::Failed(format!("{what}: {NO_KERNEL}"))
}

/// The record curves of path segments, each with its interval, in order.
///
/// # Errors
/// Always, in the stub build: the curves are a kernel's.
#[cfg(not(feature = "solidcore"))]
pub fn record_curves(segs: &[crate::PathSeg]) -> Result<Vec<(Curve, [f64; 2])>> {
    Err(unbuilt("record_curves"))
}

/// The record of an exact body: a mesh body has no exact edges.
#[cfg(feature = "solidcore")]
fn exact_record(b: &Body) -> Result<&solidcraft_kernel_api::record::brep::Brep> {
    if b.is_mesh() {
        return Err(KernelError::Invalid("a mesh body has no exact edges".into()));
    }
    Ok(b.record())
}

/// The line of two planes, as (origin, unit direction).
///
/// # Errors
/// The construction's refusal ([`KernelError::Datum`]), or a number not finite.
pub fn planes_meet(a: &Plane, b: &Plane) -> Result<Line> {
    match which(OpKind::Datum) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Ok(Solidcore.planes_meet(a, b)?),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("planes_meet")),
    }
}

/// The point three planes share.
///
/// # Errors
/// The construction's refusal ([`KernelError::Datum`]), or a number not finite.
pub fn three_planes(a: &Plane, b: &Plane, c: &Plane) -> Result<Vec3> {
    match which(OpKind::Datum) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Ok(Solidcore.three_planes(a, b, c)?),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("three_planes")),
    }
}

/// The point where a line meets a plane.
///
/// # Errors
/// The construction's refusal ([`KernelError::Datum`]), or a number not finite.
pub fn line_meets_plane(l: Line, p: &Plane) -> Result<Vec3> {
    match which(OpKind::Datum) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Ok(Solidcore.line_meets_plane(l, p)?),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("line_meets_plane")),
    }
}

/// The midpoint of the closest points of two lines.
///
/// # Errors
/// The construction's refusal ([`KernelError::Datum`]), or a number not finite.
pub fn lines_closest(a: Line, b: Line) -> Result<Vec3> {
    match which(OpKind::Datum) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Ok(Solidcore.lines_closest(a, b)?),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("lines_closest")),
    }
}

/// The line through two points, along `b - a`.
///
/// # Errors
/// The construction's refusal ([`KernelError::Datum`]), or a number not finite.
pub fn line_through_points(a: Vec3, b: Vec3) -> Result<Line> {
    match which(OpKind::Datum) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Ok(Solidcore.line_through_points(a, b)?),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("line_through_points")),
    }
}

/// The centroid of two or more points.
///
/// # Errors
/// The construction's refusal ([`KernelError::Datum`]), or a number not finite.
pub fn centroid(points: &[Vec3]) -> Result<Vec3> {
    match which(OpKind::Datum) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Ok(Solidcore.centroid(points)?),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("centroid")),
    }
}

/// The plane both lines lie in (origin on `a`, x along `a`).
///
/// # Errors
/// The construction's refusal ([`KernelError::Datum`]), or a number not finite.
pub fn plane_through_lines(a: Line, b: Line) -> Result<Plane> {
    match which(OpKind::Datum) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Ok(Solidcore.plane_through_lines(a, b)?),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("plane_through_lines")),
    }
}

/// The plane through three points: origin `a`, x along `b - a`.
///
/// # Errors
/// The construction's refusal ([`KernelError::Datum`]), or a number not finite.
pub fn plane_through_points(a: Vec3, b: Vec3, c: Vec3) -> Result<Plane> {
    match which(OpKind::Datum) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Ok(Solidcore.plane_through_points(a, b, c)?),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("plane_through_points")),
    }
}

/// The plane nearest three or more points, and the root mean square and the largest of their
/// distances from it: for three points [`plane_through_points`] and 0, for more the least-squares
/// plane.
///
/// # Errors
/// The construction's refusal ([`KernelError::Datum`]), or a number not finite.
pub fn plane_nearest_points(points: &[Vec3]) -> Result<(Plane, f64, f64)> {
    match which(OpKind::Datum) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Ok(Solidcore.plane_nearest_points(points)?),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("plane_nearest_points")),
    }
}

/// The plane through a line and a point off it.
///
/// # Errors
/// The construction's refusal ([`KernelError::Datum`]), or a number not finite.
pub fn plane_through_line_and_point(l: Line, p: Vec3) -> Result<Plane> {
    match which(OpKind::Datum) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Ok(Solidcore.plane_through_line_and_point(l, p)?),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("plane_through_line_and_point")),
    }
}

/// The plane halfway between two planes.
///
/// # Errors
/// The construction's refusal ([`KernelError::Datum`]), or a number not finite.
pub fn midplane(a: &Plane, b: &Plane) -> Result<Plane> {
    match which(OpKind::Datum) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Ok(Solidcore.midplane(a, b)?),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("midplane")),
    }
}

/// The plane through a line, square to a plane.
///
/// # Errors
/// The construction's refusal ([`KernelError::Datum`]), or a number not finite.
pub fn plane_perpendicular_through_line(p: &Plane, l: Line) -> Result<Plane> {
    match which(OpKind::Datum) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Ok(Solidcore.plane_perpendicular_through_line(p, l)?),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("plane_perpendicular_through_line")),
    }
}

/// The plane `base` moved along its normal to hold `p`, its frame kept.
///
/// # Errors
/// The construction's refusal ([`KernelError::Datum`]), or a number not finite.
pub fn plane_through_point(base: &Plane, p: Vec3) -> Result<Plane> {
    match which(OpKind::Datum) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Ok(Solidcore.plane_through_point(base, p)?),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("plane_through_point")),
    }
}

/// A plane turned `angle` radians about an axis (right-hand rule).
///
/// # Errors
/// The construction's refusal ([`KernelError::Datum`]), or a number not finite.
pub fn plane_at_angle(p: &Plane, axis: Line, angle: f64) -> Result<Plane> {
    match which(OpKind::Datum) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Ok(Solidcore.plane_at_angle(p, axis, angle)?),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("plane_at_angle")),
    }
}

/// The plane that lies along a path at `origin` ([`Datums::plane_along_path`]). `direction_at(s)`
/// is the path's direction `s` (0 to 1) of the way along it; it is read before the kernel's
/// construction, so it may call the kernel itself.
///
/// # Errors
/// The construction's refusal ([`KernelError::Datum`]), or a number not finite.
pub fn plane_along_path(origin: Vec3, tangent: Vec3, walls: &[Vec3], direction_at: impl FnMut(f64) -> Option<Vec3>) -> Result<Plane> {
    match which(OpKind::Datum) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Ok(Solidcore.plane_along_path(origin, tangent, walls, direction_at)?),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("plane_along_path")),
    }
}

/// The point of a face's analytic surface nearest `p`, and its unit normal there.
///
/// # Errors
/// The construction's refusal ([`KernelError::Datum`]), or a number not finite.
pub fn surface_foot_and_normal(s: FaceSurface, p: Vec3) -> Result<Line> {
    match which(OpKind::Datum) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Ok(Solidcore.surface_foot_and_normal(s, p)?),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("surface_foot_and_normal")),
    }
}

/// The point where an analytic surface turns towards `towards`, `angle` about its axis.
///
/// # Errors
/// The construction's refusal ([`KernelError::Datum`]), or a number not finite.
pub fn facing_point(s: FaceSurface, at: Vec3, towards: Vec3, angle: f64) -> Result<Vec3> {
    match which(OpKind::Datum) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Ok(Solidcore.facing_point(s, at, towards, angle)?),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("facing_point")),
    }
}

/// The point on cylinder `a`, at `at_a`'s height, where a plane that touches cylinder `b` as well
/// touches it, and that plane's sides: whether it runs between the cylinders, and whether it touches
/// `a` on the left of the way to `b`, seen along `a`'s axis. Of the up to four such planes it is the
/// one on `sides`, or with none the one nearest the two picks.
///
/// # Errors
/// The construction's refusal ([`KernelError::Datum`]), or a number not finite.
pub fn shared_tangent(a: FaceSurface, at_a: Vec3, b: FaceSurface, at_b: Vec3, sides: Option<[bool; 2]>) -> Result<([Vec3; 2], [bool; 2])> {
    match which(OpKind::Datum) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Ok(Solidcore.shared_tangent(a, at_a, b, at_b, sides)?),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("shared_tangent")),
    }
}

/// The axis of a cylinder, cone or torus.
///
/// # Errors
/// The construction's refusal ([`KernelError::Datum`]), or a number not finite.
pub fn surface_axis(s: FaceSurface) -> Result<Line> {
    match which(OpKind::Datum) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Ok(Solidcore.surface_axis(s)?),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("surface_axis")),
    }
}

/// The point of the line along which the tangent plane at `on` touches a cylinder or cone, level
/// along the axis with `level`.
///
/// # Errors
/// The construction's refusal ([`KernelError::Datum`]), another kind of surface, or a number not
/// finite.
pub fn contact_point_level(s: FaceSurface, on: Vec3, level: Vec3) -> Result<Vec3> {
    match which(OpKind::Datum) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Ok(Solidcore.contact_point_level(s, on, level)?),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("contact_point_level")),
    }
}

/// The centre of a sphere or torus.
///
/// # Errors
/// The construction's refusal ([`KernelError::Datum`]), or a number not finite.
pub fn surface_centre(s: FaceSurface) -> Result<Vec3> {
    match which(OpKind::Datum) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Ok(Solidcore.surface_centre(s)?),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("surface_centre")),
    }
}

/// The circle a record curve is, as (centre, unit axis, radius).
///
/// # Errors
/// The construction's refusal ([`KernelError::Datum`]), or a number not finite.
pub fn curve_circle(c: &Curve) -> Result<(Vec3, Vec3, f64)> {
    match which(OpKind::Datum) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Ok(Solidcore.curve_circle(c)?),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("curve_circle")),
    }
}

/// The point a fraction of the way along a chain of record curves, and its unit tangent there.
///
/// # Errors
/// The construction's refusal ([`KernelError::Datum`]), or a number not finite.
pub fn point_along_curves(curves: &[(Curve, [f64; 2])], fraction: f64) -> Result<Line> {
    match which(OpKind::Datum) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Ok(Solidcore.point_along_curves(curves, fraction)?),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("point_along_curves")),
    }
}

/// The circle record curve of an arc about `center` with `normal` and `radius`, from `start`
/// turning `sweep` radians counter-clockwise about `normal`, on `[0, sweep]`.
///
/// # Errors
/// The construction's refusal ([`KernelError::Datum`]), or a number not finite.
pub fn arc_curve(center: Vec3, normal: Vec3, radius: f64, start: Vec3, sweep: f64) -> Result<(Curve, [f64; 2])> {
    match which(OpKind::Datum) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Ok(Solidcore.arc_curve(center, normal, radius, start, sweep)?),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("arc_curve")),
    }
}

/// The line an edge's curve is, as (origin, unit direction).
///
/// # Errors
/// A mesh body (it has no exact edges), or the construction's refusal ([`KernelError::Datum`]).
pub fn edge_line(b: &Body, edge: usize) -> Result<Line> {
    match which(OpKind::Datum) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => match b.held_edge_datum(edge) {
            // The kernel holding the body reads the edge: its line, or the refusal by name.
            Some(d) => d.line.ok_or(KernelError::Datum(DatumRefusal::NotStraight { edge: Some(edge) })),
            None => Ok(Solidcore.edge_line(exact_record(b)?, edge)?),
        },
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("edge_line")),
    }
}

/// The circle an edge's curve is, as (centre, unit axis, radius).
///
/// # Errors
/// A mesh body (it has no exact edges), or the construction's refusal ([`KernelError::Datum`]).
pub fn edge_circle(b: &Body, edge: usize) -> Result<(Vec3, Vec3, f64)> {
    match which(OpKind::Datum) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => match b.held_edge_datum(edge) {
            Some(d) => d.circle.ok_or(KernelError::Datum(DatumRefusal::NotCircular { edge: Some(edge) })),
            None => Ok(Solidcore.edge_circle(exact_record(b)?, edge)?),
        },
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("edge_circle")),
    }
}

/// The point a fraction of the way along edge `edge` from its start, and its unit tangent.
///
/// # Errors
/// A mesh body (it has no exact edges), or the construction's refusal ([`KernelError::Datum`]).
pub fn point_along_edge(b: &Body, edge: usize, fraction: f64) -> Result<Line> {
    match which(OpKind::Datum) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Ok(Solidcore.point_along_edge(exact_record(b)?, edge, fraction)?),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(unbuilt("point_along_edge")),
    }
}

#[cfg(all(test, feature = "solidcore"))]
mod tests {
    use super::*;
    use solidcraft_kernel_api::record::brep::Brep;
    use solidcraft_kernel_api::{BackendError, BackendId, EdgeDatum, Exported, HeldBody};
    use std::sync::Arc;

    /// A kernel (no solidcore form behind it) that reads its edges as datums as solidcore does:
    /// only "not straight" and "not a circle" say what an edge is not; any other refusal is an
    /// error, so the record answers. It refuses edge `refuses` outright, as a kernel's refusal of
    /// another kind (an edge with no length, say) reaches the router. Its ids are its own, not
    /// the record's indices ([`id`]): an id it does not have is refused too.
    #[derive(Debug)]
    struct Edges {
        record: Brep,
        refuses: usize,
    }

    /// The `Edges` kernel's id of the record's face, edge or vertex `index`.
    fn id(index: usize) -> u64 {
        1000 + 7 * index as u64
    }

    /// The record's index of the `Edges` kernel's id `id`, if it is one.
    fn index(id: u64) -> Option<usize> {
        id.checked_sub(1000).filter(|d| d % 7 == 0).and_then(|d| usize::try_from(d / 7).ok())
    }

    impl HeldBody for Edges {
        fn backend(&self) -> BackendId {
            BackendId("edges")
        }
        fn export(&self) -> std::result::Result<Exported, BackendError> {
            Ok(Exported { record: self.record.clone(), history: None })
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn topology(&self) -> Option<std::result::Result<solidcraft_kernel_api::HeldTopology, BackendError>> {
            use solidcraft_kernel_api::{HeldLoop, HeldShell};
            let mut t = solidcraft_kernel_api::topology::of_record(&self.record);
            let to = |i: &mut u64| *i = usize::try_from(*i).map_or(u64::MAX, id);
            for shell in t.regions.iter_mut().flat_map(|r| &mut r.shells) {
                match shell {
                    HeldShell::Faces { faces, wires } => {
                        faces.iter_mut().for_each(|(f, _)| to(f));
                        wires.iter_mut().for_each(to);
                    }
                    HeldShell::Wire { edges } => edges.iter_mut().for_each(to),
                    HeldShell::Vertex { vertex } => to(vertex),
                }
            }
            for f in &mut t.faces {
                to(&mut f.id);
                for l in &mut f.loops {
                    match l {
                        HeldLoop::Edges(edges) => edges.iter_mut().for_each(|(e, _)| to(e)),
                        HeldLoop::Vertex(v) => to(v),
                    }
                }
            }
            for e in &mut t.edges {
                to(&mut e.id);
                e.vertices.iter_mut().for_each(to);
            }
            Some(Ok(t))
        }
        fn edge_datum(&self, edge: u64) -> Option<std::result::Result<EdgeDatum, BackendError>> {
            let Some(e) = index(edge) else {
                return Some(Err(BackendError::Invalid(format!("no edge {edge}"))));
            };
            if e == self.refuses {
                return Some(Err(BackendError::Invalid(DatumRefused::Refused(DatumRefusal::NoDirection).to_string())));
            }
            let refused = |e: DatumRefused| BackendError::Invalid(e.to_string());
            let line = match Solidcore.edge_line(&self.record, e) {
                Ok(line) => Some(line),
                Err(DatumRefused::Refused(DatumRefusal::NotStraight { .. })) => None,
                Err(e) => return Some(Err(refused(e))),
            };
            let circle = match Solidcore.edge_circle(&self.record, e) {
                Ok(circle) => Some(circle),
                Err(DatumRefused::Refused(DatumRefusal::NotCircular { .. })) => None,
                Err(e) => return Some(Err(refused(e))),
            };
            Some(Ok(EdgeDatum { line, circle }))
        }
    }

    /// A held body's edges read as datums through the router give the record path's results,
    /// refusals included by kind ("not straight", "not a circle"); an edge its kernel refuses
    /// otherwise is answered by the record, as the record path answers it. Only that edge makes
    /// the record.
    #[test]
    fn a_held_bodys_edge_datums_are_the_record_paths_refusals_included() {
        let rod = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let block = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let drilled = crate::boolean(&block, &rod, crate::BoolOp::Cut).unwrap().unwrap();
        let record = drilled.record().clone();
        let edges = record.edges.len();
        let compare = |held: &Body, (mut lines, mut circles): (usize, usize)| {
            for e in 0..edges {
                let want_line = edge_line(&drilled, e);
                let want_circle = edge_circle(&drilled, e);
                lines += usize::from(want_line.is_ok());
                circles += usize::from(want_circle.is_ok());
                assert_eq!(format!("{:?}", edge_line(held, e)), format!("{want_line:?}"), "edge {e} line");
                assert_eq!(format!("{:?}", edge_circle(held, e)), format!("{want_circle:?}"), "edge {e} circle");
            }
            (lines, circles)
        };
        let held = Body::held(Arc::new(Edges { record: record.clone(), refuses: edges }));
        let (lines, circles) = compare(&held, (0, 0));
        assert!(lines > 0 && circles > 0, "straight and round edges ({lines}, {circles})");
        assert_eq!(held.held_record_reads(), Some((false, 0)), "the kernel answered every edge");
        let refusing = Body::held(Arc::new(Edges { record, refuses: 0 }));
        compare(&refusing, (0, 0));
        assert!(refusing.held_record_reads().is_some_and(|(made, _)| made), "the refused edge read the record");
    }
}
