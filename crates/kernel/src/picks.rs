//! The router's face and edge picks ([`solidcraft_kernel_api::FacePicks`]): the edges round a
//! face, the circle an edge lies on, the cylinder or cone a face lies on, and whether material
//! fills a ring about a face's axis; the edge nearest a point, an edge's closest point, distance
//! and middle; which side of a split tool the pieces of a split face lie. The build without
//! solidcore picks nothing.
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

#[cfg(feature = "solidcore")]
use solidcraft_kernel_api::FacePicks;
use solidcraft_kernel_api::OpKind;
use solidcraft_kernel_api::record::Vec3;

pub use solidcraft_kernel_api::picks::{
    CylinderFace, CylinderStart, EdgeBeside, EdgeCircle, EdgeSought, EndOpening, FieldKind, FlatHoleSupport, PieceSides,
};

#[cfg(not(feature = "solidcore"))]
use crate::stub::{NO_KERNEL, unanswered};
use crate::{Body, Result, SplitTool, Which, which};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::backend::Solidcore;

/// The record edges that bound face `face` of `b` (none for a face out of range).
#[must_use]
pub fn face_edge_indices(b: &Body, face: usize) -> Vec<usize> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.face_edge_indices(b, face),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("face_edge_indices", Vec::new()),
    }
}

/// The circle edge `edge` of `b` lies on, if its curve is a circle or an arc of one. `None` for
/// other curves, mesh bodies and an index out of range.
#[must_use]
pub fn edge_circle(b: &Body, edge: usize) -> Option<EdgeCircle> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.edge_circle(b, edge),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("edge_circle", None),
    }
}

/// The cylinder at face `face` of `b` bounded by circular rims square to its axis.
#[must_use]
pub fn cylinder_between_rims(b: &Body, face: usize) -> Option<CylinderFace> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.cylinder_between_rims(b, face),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("cylinder_between_rims", None),
    }
}

/// The flat face reached from the hole wall's rim nearest `near`, across widening internal
/// cones, or directly when no cone is present. Reads exact topology and whole circular rims.
#[must_use]
pub fn flat_hole_support(b: &Body, face: usize, near: Vec3) -> Option<FlatHoleSupport> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.flat_hole_support(b, face, near),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("flat_hole_support", None),
    }
}

/// The cylindrical face of `b` nearest `p`, when `p` lies on one.
#[must_use]
pub fn cylinder_face_at(b: &Body, p: Vec3) -> Option<CylinderFace> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.cylinder_face_at(b, p),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("cylinder_face_at", None),
    }
}

/// Face `face` of `b` as a cylinder in its surface frame, with its boundary extent and side.
#[must_use]
pub fn cylinder_face(b: &Body, face: usize) -> Option<CylinderFace> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.cylinder_face(b, face),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("cylinder_face", None),
    }
}

/// A cylindrical face's extent and side from exact geometry.
#[must_use]
pub fn exact_cylinder_face(b: &Body, face: usize) -> Option<CylinderFace> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.exact_cylinder_face(b, face),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("exact_cylinder_face", None),
    }
}

/// Face `face` of `b` as a cone: its apex (`axis_point`), unit axis into the cone, extent along
/// the axis, larger-end radius and side, with its half-angle in radians. `None` when the face is
/// not a cone.
#[must_use]
pub fn cone_face(b: &Body, face: usize) -> Option<(CylinderFace, f64)> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.cone_face(b, face),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("cone_face", None),
    }
}

/// The cone the end of a thread's crest (the circle of `radius` about `axis`, the way out of the
/// part, at `centre`) runs out into: one rim that circle, the other further out along the axis,
/// wider in a `bore`, narrower on a shaft. `None` where there is none.
#[must_use]
pub fn end_opening(b: &Body, centre: Vec3, axis: Vec3, radius: f64, bore: bool) -> Option<EndOpening> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.end_opening(b, centre, axis, radius, bore),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("end_opening", None),
    }
}

/// The cylindrical face of `b` one of whose end circles is centred at `p`, the nearest when
/// several are.
#[must_use]
pub fn cylinder_end_at(b: &Body, p: Vec3) -> Option<CylinderFace> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.cylinder_end_at(b, p),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("cylinder_end_at", None),
    }
}

/// Whether any of `b`'s material lies in the ring between radii `r_in` and `r_out` about `c`'s
/// axis, over `along` (an interval of the axis coordinate `c`'s `start` and `end` are in).
///
/// # Errors
/// A ring that is not one (radii or interval out of order, not finite), or the kernel's failure.
pub fn material_in_ring(b: &Body, c: &CylinderFace, r_in: f64, r_out: f64, along: (f64, f64)) -> Result<bool> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.material_in_ring(b, c, r_in, r_out, along),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(crate::KernelError::Failed(format!("material_in_ring: {NO_KERNEL}"))),
    }
}

/// The edge of `b` nearest `at` and its exact distance, to the edge's own curve over its
/// interval; a periodic face's own seam and a pole are left out. `None` when `b` has no such edge.
///
/// # Errors
/// The kernel's refusal: a body it cannot read exactly, a point not finite.
pub fn comb_edge_near(b: &Body, at: Vec3) -> Result<Option<(f64, usize)>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.comb_edge_near(b, at),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(crate::KernelError::Failed(format!("comb_edge_near: {NO_KERNEL}"))),
    }
}

/// The point of edge `edge` of `b` closest to `at`, exactly; `None` when the edge cannot be
/// measured.
///
/// # Errors
/// The kernel's refusal: a body it cannot read exactly, a point not finite.
pub fn edge_closest_point(b: &Body, edge: usize, at: Vec3) -> Result<Option<Vec3>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.edge_closest_point(b, edge, at),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(crate::KernelError::Failed(format!("edge_closest_point: {NO_KERNEL}"))),
    }
}

/// The point on `edge` of `b` nearest the ray from `origin` along `direction`, including the
/// edge's ends but not its extension. `None` for a missing edge or no solution.
///
/// # Errors
/// The kernel's refusal to read the body or measure the edge, or an invalid ray.
pub fn edge_closest_to_ray(b: &Body, edge: usize, origin: Vec3, direction: Vec3) -> Result<Option<Vec3>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.edge_closest_to_ray(b, edge, origin, direction),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(crate::KernelError::Failed(format!("edge_closest_to_ray: {NO_KERNEL}"))),
    }
}

/// The exact distance from `at` to edge `edge` of `b`: to the edge's own curve over its interval,
/// ends included. `None` for a periodic face's own seam, a pole, or an edge that is not there.
///
/// # Errors
/// The kernel's refusal: a body it cannot read exactly, a point not finite.
pub fn edge_distance(b: &Body, edge: usize, at: Vec3) -> Result<Option<f64>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.edge_distance(b, edge, at),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(crate::KernelError::Failed(format!("edge_distance: {NO_KERNEL}"))),
    }
}

/// How edge `edge` of `b` runs beside `at`: which way, how far off across it, its line or circle
/// continued past its ends, and how far past its end. `None` for an edge that is not there or has
/// no direction where it is nearest `at`.
///
/// # Errors
/// The kernel's refusal: a body it cannot read exactly, a point not finite.
pub fn edge_beside(b: &Body, edge: usize, at: Vec3) -> Result<Option<EdgeBeside>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.edge_beside(b, edge, at),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(crate::KernelError::Failed(format!("edge_beside: {NO_KERNEL}"))),
    }
}

/// The point of edge `edge` of `b` at the middle of its parameter interval, on its own curve.
/// `None` for an edge that is not there or whose curve does not evaluate.
///
/// # Errors
/// The kernel's refusal: a body it cannot read exactly, a point not finite.
pub fn edge_middle(b: &Body, edge: usize) -> Result<Option<Vec3>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.edge_middle(b, edge),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(crate::KernelError::Failed(format!("edge_middle: {NO_KERNEL}"))),
    }
}

/// How far the middle of edge `edge` of `b` lies from `other`: the exact distance to `other`'s
/// nearest face. `None` for an edge that is not there, or a mesh body on either side.
///
/// # Errors
/// The kernel's refusal: a body it cannot read exactly, a point not finite.
pub fn edge_middle_offset(b: &Body, edge: usize, other: &Body) -> Result<Option<f64>> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.edge_middle_offset(b, edge, other),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(crate::KernelError::Failed(format!("edge_middle_offset: {NO_KERNEL}"))),
    }
}

/// Which side of each field of `tool` each of the faces `faces` of `split` (a body `tool` split
/// with `split_faces`) lies on, told at a point inside each face.
///
/// # Errors
/// The kernel's refusal of the body or the tool.
pub fn split_piece_sides(split: &Body, faces: &[usize], tool: &SplitTool) -> Result<PieceSides> {
    match which(OpKind::Split) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.split_piece_sides(split, faces, tool),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(crate::KernelError::Failed(format!("split_piece_sides: {NO_KERNEL}"))),
    }
}
