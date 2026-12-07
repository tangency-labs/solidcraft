//! Faces and edges picked out of a body by their shape ([`FacePicks`]): the edges round a face,
//! the circle an edge lies on, the cylinder or cone a face lies on and how far it runs, and
//! whether material fills a ring about a face's axis.

use cad_geom::UnitVec3;
use cad_mesh::Mesh;
use cad_values::Vec3;

use crate::Backend;
use crate::vec_maths::VecMaths;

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
    /// How far `p` is from the face: off its cylinder, and past its ends along the axis.
    #[must_use]
    pub fn off(&self, p: Vec3) -> f64 {
        let v = p - self.axis_point;
        let along = v.dot(*self.axis);
        ((v - *self.axis * along).len() - self.radius).abs() + (self.start - along).max(along - self.end).max(0.0)
    }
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

/// The face and edge picks of one kernel ([`crate::OpKind::Query`]).
pub trait FacePicks: Backend {
    /// The record edges that bound face `face` (none for a face out of range).
    fn face_edge_indices(&self, body: &Self::Form, face: usize) -> Vec<usize>;
    /// The circle edge `edge` lies on, if its curve is a circle or an arc of one.
    fn edge_circle(&self, body: &Self::Form, edge: usize) -> Option<EdgeCircle>;
    /// The cylinder at face `face` bounded by circular rims square to its axis.
    fn cylinder_between_rims(&self, body: &Self::Form, face: usize) -> Option<CylinderFace>;
    /// The cylindrical face nearest `p`, when `p` lies on one.
    fn cylinder_face_at(&self, body: &Self::Form, p: Vec3) -> Option<CylinderFace>;
    /// Face `face` as a cylinder, its extent and side read from `mesh` (the body's tessellation).
    fn cylinder_face(&self, body: &Self::Form, mesh: &Mesh, face: usize) -> Option<CylinderFace>;
    /// Face `face` as a cone: apex as `axis_point`, axis into the cone, extent, larger-end radius
    /// and side, with its half-angle in radians.
    fn cone_face(&self, body: &Self::Form, face: usize) -> Option<(CylinderFace, f64)>;
    /// The cylindrical face one of whose end circles is centred at `p`, the nearest when several
    /// are.
    fn cylinder_end_at(&self, body: &Self::Form, p: Vec3) -> Option<CylinderFace>;
    /// Whether any of `body`'s material lies in the ring between radii `r_in` and `r_out` about
    /// `c`'s axis, over `along` (an interval of the axis coordinate).
    fn material_in_ring(&self, body: &Self::Form, c: &CylinderFace, r_in: f64, r_out: f64, along: (f64, f64)) -> Result<bool, Self::Error>;
}
