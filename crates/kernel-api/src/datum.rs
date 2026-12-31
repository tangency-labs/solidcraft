//! Datum constructions ([`Datums`]): the planes, axes and points a model is laid out on. Where
//! planes and lines meet, the plane through lines or points, a plane between two or turned about
//! an axis, the plane along a path, an analytic surface's foot, axis and centre, and an edge's or
//! a record curve's line, circle and point a fraction along it. The record's values in, the
//! record's values out; a refusal stays typed ([`DatumRefused`]).

pub use cad_refusals::DatumRefusal;
use cad_values::{Plane, Vec3};
use solidcore_record::brep::{Brep, Curve};

use crate::Backend;
use crate::error::KernelError;
use crate::face_surface::FaceSurface;

/// A line as its origin and unit direction.
pub type Line = (Vec3, Vec3);

/// The plane square to a curve at a place on it, turned with the curve, and the curve's centre of
/// curvature there ([`Datums::section_along_curves`]).
pub type Section = (Plane, Vec3);

/// Where a point lies along a chain of curves ([`Datums::place_on_curves`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlaceOnCurves {
    /// How far along the chain its point nearest the given one is, as a fraction of its length.
    pub fraction: f64,
    /// The distance between the two.
    pub distance: f64,
    /// The chain's length.
    pub length: f64,
}

/// A datum construction the kernel refuses ([`Datums`]).
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum DatumRefused {
    /// The construction has no answer, by name: parallel planes, points on one line, a curve that
    /// is not straight.
    #[error("{0}")]
    Refused(DatumRefusal),
    /// A number not finite, or an index past its list, in the call named.
    #[error("{0}: a number is not finite, or an index is past its list")]
    Argument(&'static str),
    /// The kernel failed inside, in its words after the call's name.
    #[error("{0}")]
    Internal(String),
    /// Any other failure, in the kernel's words after the call's name.
    #[error("{0}")]
    Failed(String),
}

impl From<DatumRefused> for KernelError {
    /// The refusal as the application's error: a construction's refusal stays typed
    /// ([`KernelError::Datum`]).
    fn from(e: DatumRefused) -> KernelError {
        match e {
            DatumRefused::Refused(r) => KernelError::Datum(r),
            DatumRefused::Argument(_) => KernelError::Invalid(e.to_string()),
            DatumRefused::Internal(m) => KernelError::Internal(m),
            DatumRefused::Failed(m) => KernelError::Failed(m),
        }
    }
}

/// The datum constructions of one kernel ([`crate::OpKind::Datum`]).
pub trait Datums: Backend {
    /// The line of two planes.
    fn planes_meet(&self, a: &Plane, b: &Plane) -> Result<Line, DatumRefused>;
    /// The point three planes share.
    fn three_planes(&self, a: &Plane, b: &Plane, c: &Plane) -> Result<Vec3, DatumRefused>;
    /// The point where a line meets a plane.
    fn line_meets_plane(&self, l: Line, p: &Plane) -> Result<Vec3, DatumRefused>;
    /// The midpoint of the closest points of two lines.
    fn lines_closest(&self, a: Line, b: Line) -> Result<Vec3, DatumRefused>;
    /// The line through two points, along `b - a`.
    fn line_through_points(&self, a: Vec3, b: Vec3) -> Result<Line, DatumRefused>;
    /// The centroid of two or more points.
    fn centroid(&self, points: &[Vec3]) -> Result<Vec3, DatumRefused>;
    /// The plane both lines lie in (origin on `a`, x along `a`).
    fn plane_through_lines(&self, a: Line, b: Line) -> Result<Plane, DatumRefused>;
    /// The plane through three points: origin `a`, x along `b - a`.
    fn plane_through_points(&self, a: Vec3, b: Vec3, c: Vec3) -> Result<Plane, DatumRefused>;
    /// The plane through a line and a point off it.
    fn plane_through_line_and_point(&self, l: Line, p: Vec3) -> Result<Plane, DatumRefused>;
    /// The plane halfway between two planes.
    fn midplane(&self, a: &Plane, b: &Plane) -> Result<Plane, DatumRefused>;
    /// The plane through a line, square to a plane.
    fn plane_perpendicular_through_line(&self, p: &Plane, l: Line) -> Result<Plane, DatumRefused>;
    /// The plane `base` moved along its normal to hold `p`, its frame kept.
    fn plane_through_point(&self, base: &Plane, p: Vec3) -> Result<Plane, DatumRefused>;
    /// A plane turned `angle` radians about an axis (right-hand rule).
    fn plane_at_angle(&self, p: &Plane, axis: Line, angle: f64) -> Result<Plane, DatumRefused>;
    /// The plane that lies along a path at `origin`, where the path runs along `tangent`: it holds
    /// the tangent (its x axis), stands square to the plane the path turns in and faces out of the
    /// path's turn, or the side of the one of `walls` (outward face normals at `origin`) nearest
    /// its normal. `direction_at(s)` is the path's direction `s` (0 to 1) of the way along it; it
    /// is read before the kernel's construction, so it may call the kernel itself.
    fn plane_along_path(
        &self,
        origin: Vec3,
        tangent: Vec3,
        walls: &[Vec3],
        direction_at: impl FnMut(f64) -> Option<Vec3>,
    ) -> Result<Plane, DatumRefused>;
    /// The point of a face's analytic surface nearest `p`, and its unit normal there.
    fn surface_foot_and_normal(&self, s: FaceSurface, p: Vec3) -> Result<Line, DatumRefused>;
    /// The point where an analytic surface turns towards `towards`, `angle` about its axis.
    fn facing_point(&self, s: FaceSurface, at: Vec3, towards: Vec3, angle: f64) -> Result<Vec3, DatumRefused>;
    /// The axis of a cylinder, cone or torus.
    fn surface_axis(&self, s: FaceSurface) -> Result<Line, DatumRefused>;
    /// The centre of a sphere or torus.
    fn surface_centre(&self, s: FaceSurface) -> Result<Vec3, DatumRefused>;
    /// The line edge `edge` of `record` is.
    fn edge_line(&self, record: &Brep, edge: usize) -> Result<Line, DatumRefused>;
    /// The circle edge `edge` of `record` is, as (centre, unit axis, radius).
    fn edge_circle(&self, record: &Brep, edge: usize) -> Result<(Vec3, Vec3, f64), DatumRefused>;
    /// The point a fraction of the way along edge `edge` of `record` from its start, and its unit
    /// tangent there.
    fn point_along_edge(&self, record: &Brep, edge: usize, fraction: f64) -> Result<Line, DatumRefused>;
    /// The circle a record curve is, as (centre, unit axis, radius).
    fn curve_circle(&self, c: &Curve) -> Result<(Vec3, Vec3, f64), DatumRefused>;
    /// The point a fraction of the way along a chain of record curves (each with its interval),
    /// and its unit tangent there.
    fn point_along_curves(&self, curves: &[(Curve, [f64; 2])], fraction: f64) -> Result<Line, DatumRefused>;
    /// The plane square to edge `edge` of `record` a fraction of the way along it from its start,
    /// turned with the edge's curve there: normal the tangent in the direction of travel
    /// (`reversed` travels from its end), x towards the centre of curvature, y the binormal; with
    /// that centre.
    /// Refused where the curve does not bend ([`DatumRefusal::NoCurvature`]).
    fn section_along_edge(&self, record: &Brep, edge: usize, fraction: f64, reversed: bool) -> Result<Section, DatumRefused>;
    /// [`Datums::section_along_edge`] of a chain of record curves, each with its interval.
    fn section_along_curves(&self, curves: &[(Curve, [f64; 2])], fraction: f64, reversed: bool) -> Result<Section, DatumRefused>;
    /// Where along a chain of record curves, each with its interval and whether the chain runs
    /// from that interval's end, the point `p` lies: at the chain's point nearest it.
    fn place_on_curves(&self, chain: &[(Curve, [f64; 2], bool)], p: Vec3) -> Result<PlaceOnCurves, DatumRefused>;
    /// The circle record curve of an arc about `center` with `normal` and `radius`, from `start`
    /// turning `sweep` radians counter-clockwise about `normal`, on `[0, sweep]`.
    fn arc_curve(&self, center: Vec3, normal: Vec3, radius: f64, start: Vec3, sweep: f64) -> Result<(Curve, [f64; 2]), DatumRefused>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_stays_typed_and_the_rest_keep_their_words() {
        assert_eq!(KernelError::from(DatumRefused::Refused(DatumRefusal::ParallelPlanes)), KernelError::Datum(DatumRefusal::ParallelPlanes));
        assert_eq!(
            KernelError::from(DatumRefused::Argument("centroid")),
            KernelError::Invalid("centroid: a number is not finite, or an index is past its list".into())
        );
        assert_eq!(KernelError::from(DatumRefused::Internal("midplane: x".into())), KernelError::Internal("midplane: x".into()));
        assert_eq!(KernelError::from(DatumRefused::Failed("edge_line: y".into())), KernelError::Failed("edge_line: y".into()));
    }
}
