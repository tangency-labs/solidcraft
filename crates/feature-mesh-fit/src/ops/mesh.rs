//! Convert Mesh's Standard method and its Repair option: the kernel's mesh fitting and mesh
//! repair (`solidcore_ops::mesh_fit`), which convert at the record boundary.
//!
//! The calls need the `mesh-convert` feature (on by default); without it only the
//! representation kinds and the face order version are here, which designs' names keep using.

#[cfg(feature = "mesh-convert")]
use solidcore_ops::Result;
#[cfg(feature = "mesh-convert")]
use solidcore_ops::mesh_fit::{self, MeshReconstruction as Fitted};
#[cfg(feature = "mesh-convert")]
pub use solidcore_ops::mesh_fit::{MeshRepair, RepairReport};
#[cfg(feature = "mesh-convert")]
use solidcore_record::{Vec3, brep::Brep};

/// Version of the kernel's face, edge and vertex construction order for a converted mesh
/// (`solidcore::mesh_reconstruction::FACE_ORDER_VERSION`, which it must equal). Applications
/// include the version in source-bound geometry identities rather than assuming an unstated order.
pub const FACE_ORDER_VERSION: u32 = 1;

#[cfg(feature = "mesh-convert")]
const _: () = assert!(FACE_ORDER_VERSION == mesh_fit::FACE_ORDER_VERSION);

/// How the converter represented the source mesh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReconstructionKind {
    /// Certified planes and circular cylinders, including planar shoulders.
    Analytic,
    /// The source mesh's planar facets, with adjacent coplanar triangles joined.
    Faceted,
}

#[cfg(feature = "mesh-convert")]
/// A converted source mesh at the record boundary.
#[derive(Clone, Debug)]
pub struct MeshReconstruction {
    /// The reconstructed solid as a geometry record.
    pub body: Brep,
    /// The representation certified by the kernel.
    pub kind: ReconstructionKind,
}

#[cfg(feature = "mesh-convert")]
/// Convert a source triangle mesh within the length tolerance, retaining its facets when
/// analytic reconstruction is inapplicable. Source normals and display settings are unused.
///
/// # Errors
/// Malformed source meshes, invalid tolerances and failures during construction or record export.
pub fn reconstruct_mesh(positions: &[Vec3], triangles: &[[u32; 3]], tolerance: f64) -> Result<MeshReconstruction> {
    let Fitted { body, kind } = mesh_fit::reconstruct_mesh(positions, triangles, tolerance)?;
    let kind = match kind {
        mesh_fit::ReconstructionKind::Analytic => ReconstructionKind::Analytic,
        mesh_fit::ReconstructionKind::Faceted => ReconstructionKind::Faceted,
    };
    Ok(MeshReconstruction { body, kind })
}

#[cfg(feature = "mesh-convert")]
/// Repair a damaged source mesh keeping its shape ([`mesh_fit::repair_mesh`]), under the current
/// cooperative cancellation context and the stop of the work it runs under (Cancel in the app).
/// A mesh it cannot close comes back as far as it got; its report counts what is still open.
///
/// # Errors
/// A malformed or too large mesh, and cancellation.
pub fn repair_mesh(positions: &[Vec3], triangles: &[[u32; 3]]) -> Result<MeshRepair> {
    mesh_fit::repair_mesh(positions, triangles, &|| solidcraft_kernel::stop_token().is_some_and(|token| token.is_cancelled()))
}
