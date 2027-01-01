//! Faces and edges picked out of a body by their shape ([`FacePicks`]): the edges round a face,
//! the circle an edge lies on, the cylinder or cone a face lies on and how far it runs, and
//! whether material fills a ring about a face's axis; the edge nearest a point, an edge's
//! closest point, distance and middle; which side of a split tool the pieces of a split face lie.

use cad_geom::UnitVec3;
use cad_values::Vec3;

use crate::Backend;
use crate::modelling::SplitTool;

/// The cone a thread's end already runs out into (a hole's countersink, a shaft's chamfer made by
/// another feature), found from the end's crest circle ([`FacePicks::end_opening`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EndOpening {
    /// How far out along the axis from the end's plane the cone's outer rim lies.
    pub rise: f64,
    /// The outer rim's radius.
    pub rim_radius: f64,
    /// How fast the cone's radius changes along the axis: the tangent of its angle to it.
    pub slope: f64,
    /// Where the outer rim lies on a flat face square to the axis with air beyond it: the radius
    /// that face stays flat out to, by its coaxial circles beyond the rim only (a straight edge or
    /// a step wall nearer the axis is not seen; `f64::INFINITY` for a free end). `None` where it does not (the
    /// part goes on past the rim, the face is slanted or curved, or another cone follows).
    pub flat_to: Option<f64>,
}

/// A cylindrical face of a body: where its axis is, which way, its radius, the extent of the face
/// along the axis (from the axis point), and whether it is a hole (the material outside the
/// cylinder).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct CylinderFace {
    pub axis_point: Vec3,
    pub axis: UnitVec3,
    pub radius: f64,
    pub start: f64,
    pub end: f64,
    pub internal: bool,
}

impl CylinderFace {
    /// How far `p` is from the face: off its cylinder, and past its ends along the axis
    /// (`cad-geom`'s [`cad_geom::surf::off_cylinder_face`]).
    #[must_use]
    pub fn off(&self, p: Vec3) -> f64 {
        cad_geom::surf::off_cylinder_face(self.axis_point, *self.axis, self.radius, [self.start, self.end], p)
    }
}

/// Where a thread on a body's cylinder `cyl` ([`FacePicks::cylinder_face_at`]) starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CylinderStart {
    /// Round the axis: the y axis of the frame the cylinder was built on, square to the axis.
    pub across: Vec3,
    /// Along the axis: the frame's own axis, the way the cylinder was built, points against
    /// `cyl.axis`. [`FacePicks::cylinder_face_at`] reads every cylinder with its axis pointing one
    /// way, so a part turned end over end reads its cylinder the other way round.
    pub reversed: bool,
}

/// The circle (or arc of one) an edge's curve lies on, from its exact curve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeCircle {
    pub center: Vec3,
    /// Normal of the circle's plane, oriented so the edge runs counter-clockwise about it.
    pub axis: UnitVec3,
    pub radius: f64,
    /// The edge's ends (the same point for a closed circle).
    pub start: Vec3,
    pub end: Vec3,
    /// The angle the edge spans (radians, 2π for a whole circle).
    pub angle: f64,
}

/// The flat support reached from a hole wall, directly or across widening internal cones.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlatHoleSupport {
    /// The flat face's index.
    pub face: usize,
    /// A point on its circular rim.
    pub point: Vec3,
    /// The rim's centre.
    pub centre: Vec3,
    /// The direction out of the material.
    pub outward: Vec3,
    /// The rim's radius.
    pub radius: f64,
    /// Whether the walk crossed any cone.
    pub widened: bool,
}

/// How an edge runs beside a point ([`FacePicks::edge_beside`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeBeside {
    /// The unit direction the edge runs in where it is nearest the point, either way along it.
    pub direction: Vec3,
    /// How far the point is from the edge's line or circle, continued past the edge's ends; from
    /// the edge itself for any other curve.
    pub across: f64,
    /// How far past the edge's end the point lies along that line or circle: 0 beside the edge,
    /// and for any other curve.
    pub past: f64,
    /// How far the point is from the farther end of the edge; `None` for a closed edge.
    pub to_end: Option<f64>,
    /// The outward normals of the edge's two faces where it is nearest the point. `None` for an edge
    /// of one face, or where a face has no normal.
    pub normals: Option<[Vec3; 2]>,
}

/// An edge to blend, by the edge it is a copy of (`blend_edges_along`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeSought {
    /// Where the middle of the copied edge is.
    pub at: Vec3,
    /// How the copied edge runs there, moved with it; `None` where that is not known.
    pub along: Option<EdgeBeside>,
}

/// What one field of a split tool is, which says what its two sides are called.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKind {
    /// A plane: the side its normal points to, or the other.
    Plane,
    /// Another body's face: outside that body (the face's outward side), or inside.
    Face,
    /// A sketch curve that closes on itself: inside it, or outside.
    Loop,
    /// An open sketch curve: on its left (looking down the sketch normal), or its right.
    Curve,
}

/// The pieces of a Split Face told apart by the tool: what each field of the tool is, and for
/// each face asked about, which side of each field it lies on.
#[derive(Clone, Debug, PartialEq)]
pub struct PieceSides {
    pub fields: Vec<FieldKind>,
    /// By face asked about, then by field: `Some(true)` on the field's first side (a plane's
    /// normal side, outside a tool face, inside a closed curve, left of an open one), `Some(false)`
    /// on the other, `None` where it can't be told.
    pub sides: Vec<Vec<Option<bool>>>,
    /// The edges that lie along the tool between a face asked about and one that was not, in
    /// ascending order: there the tool ran along an edge the body already had (a cylinder's seam)
    /// and cut nothing.
    pub along: Vec<usize>,
}

/// The face and edge picks of one kernel ([`crate::OpKind::Query`]).
pub trait FacePicks: Backend {
    /// The record edges that bound face `face` (none for a face out of range).
    fn face_edge_indices(&self, body: &Self::Form, face: usize) -> Vec<usize>;
    /// The circle edge `edge` lies on, if its curve is a circle or an arc of one.
    fn edge_circle(&self, body: &Self::Form, edge: usize) -> Option<EdgeCircle>;
    /// The cylinder at face `face` bounded by circular rims square to its axis.
    fn cylinder_between_rims(&self, body: &Self::Form, face: usize) -> Option<CylinderFace>;
    /// From wall `face`'s whole rim nearest `near`, walk out over widening internal cones to
    /// a flat face square to their axis. With no cone return the wall's own rim on that face.
    fn flat_hole_support(&self, body: &Self::Form, face: usize, near: Vec3) -> Option<FlatHoleSupport>;
    /// The cylindrical face nearest `p`, when `p` lies on one.
    fn cylinder_face_at(&self, body: &Self::Form, p: Vec3) -> Option<CylinderFace>;
    /// Face `face` as a cylinder in its surface frame, with its boundary extent and side.
    fn cylinder_face(&self, body: &Self::Form, face: usize) -> Option<CylinderFace>;
    /// A cylinder from its exact boundary curves and oriented surface.
    fn exact_cylinder_face(&self, body: &Self::Form, face: usize) -> Option<CylinderFace>;
    /// Face `face` as a cone: apex as `axis_point`, axis into the cone, extent, larger-end radius
    /// and side, with its half-angle in radians.
    fn cone_face(&self, body: &Self::Form, face: usize) -> Option<(CylinderFace, f64)>;
    /// The cone the end of a thread's crest, the circle of `radius` about the axis through `axis`
    /// (the way out of the part) at `centre`, runs out into: a cone about the same axis with one
    /// rim that circle and the other further out, wider in a `bore`, narrower on a shaft. `None`
    /// where there is none.
    fn end_opening(&self, body: &Self::Form, centre: Vec3, axis: Vec3, radius: f64, bore: bool) -> Option<EndOpening>;
    /// The cylindrical face one of whose end circles is centred at `p`, the nearest when several
    /// are.
    fn cylinder_end_at(&self, body: &Self::Form, p: Vec3) -> Option<CylinderFace>;
    /// Whether any of `body`'s material lies in the ring between radii `r_in` and `r_out` about
    /// `c`'s axis, over `along` (an interval of the axis coordinate).
    fn material_in_ring(&self, body: &Self::Form, c: &CylinderFace, r_in: f64, r_out: f64, along: (f64, f64)) -> Result<bool, Self::Error>;
    /// The edge of `body` nearest `at` and its exact distance, a periodic face's own seam and a
    /// pole left out. `None` when the body has no such edge.
    fn comb_edge_near(&self, body: &Self::Form, at: Vec3) -> Result<Option<(f64, usize)>, Self::Error>;
    /// The point of edge `edge` closest to `at`, exactly.
    fn edge_closest_point(&self, body: &Self::Form, edge: usize, at: Vec3) -> Result<Option<Vec3>, Self::Error>;
    /// The point on the trimmed edge nearest the ray from `origin` along `direction`.
    fn edge_closest_to_ray(&self, body: &Self::Form, edge: usize, origin: Vec3, direction: Vec3) -> Result<Option<Vec3>, Self::Error>;
    /// The exact distance from `at` to edge `edge`'s own curve over its interval. `None` for a
    /// periodic face's own seam, a pole, or an edge that is not there.
    fn edge_distance(&self, body: &Self::Form, edge: usize, at: Vec3) -> Result<Option<f64>, Self::Error>;
    /// How edge `edge` runs beside `at`. `None` for an edge that is not there or has no direction
    /// where it is nearest `at`.
    fn edge_beside(&self, body: &Self::Form, edge: usize, at: Vec3) -> Result<Option<EdgeBeside>, Self::Error>;
    /// The point of edge `edge` at the middle of its parameter interval, on its own curve.
    fn edge_middle(&self, body: &Self::Form, edge: usize) -> Result<Option<Vec3>, Self::Error>;
    /// How far the middle of edge `edge` of `body` lies from `other`'s nearest face.
    fn edge_middle_offset(&self, body: &Self::Form, edge: usize, other: &Self::Form) -> Result<Option<f64>, Self::Error>;
    /// Which side of each field of `tool` each of the faces `faces` of `split` (a body `tool`
    /// split) lies on.
    fn split_piece_sides(&self, split: &Self::Form, faces: &[usize], tool: &SplitTool<'_, Self::Form>) -> Result<PieceSides, Self::Error>;
}
