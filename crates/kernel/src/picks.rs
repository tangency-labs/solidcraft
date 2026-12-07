//! The router's face and edge picks ([`solidcraft_kernel_api::FacePicks`]): the edges round a
//! face, the circle an edge lies on, the cylinder or cone a face lies on, and whether material
//! fills a ring about a face's axis. The build without solidcore picks nothing.
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

#[cfg(feature = "solidcore")]
use solidcraft_kernel_api::FacePicks;
use solidcraft_kernel_api::record::Vec3;
use solidcraft_kernel_api::{Mesh, OpKind};

pub use solidcraft_kernel_api::picks::{CylinderFace, EdgeCircle};

#[cfg(not(feature = "solidcore"))]
use crate::stub::{NO_KERNEL, unanswered};
use crate::{Body, Result, Which, which};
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

/// Face `face` of `b` as a cylinder: the axis and radius of its own surface, its extent along the
/// axis and side read from `mesh` (the body's tessellation). `None` when the face is not part of
/// a cylinder, or has no triangles.
#[must_use]
pub fn cylinder_face(b: &Body, mesh: &Mesh, face: usize) -> Option<CylinderFace> {
    match which(OpKind::Query) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.cylinder_face(b, mesh, face),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("cylinder_face", None),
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
