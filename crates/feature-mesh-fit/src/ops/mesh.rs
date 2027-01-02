//! Convert Mesh's Standard method and its Repair option: the kernel's mesh fitting and mesh
//! repair (`solidcraft_kernel::mesh_fit`), which convert at the record boundary.
//!
//! The calls need the `mesh-convert` feature (on by default); without it only the
//! types a conversion's options and answer use and the face order version are here.

#[cfg(feature = "mesh-convert")]
use solidcraft_kernel::api::record::Vec3;
pub use solidcraft_kernel::mesh_fit::{ConvertedMesh, FACE_ORDER_VERSION, Overlaps, ReconstructionKind, UnitedPlaces};
#[cfg(feature = "mesh-convert")]
pub use solidcraft_kernel::mesh_fit::{MeshFitError, MeshReconstruction, MeshRepair, MeshRepairReport as RepairReport, SourceMesh};

#[cfg(feature = "mesh-convert")]
/// Convert a source triangle mesh within the length tolerance, retaining its facets when
/// analytic reconstruction is inapplicable. Source normals and display settings are unused.
///
/// # Errors
/// Malformed source meshes, invalid tolerances and failures during construction or record export.
pub fn reconstruct_mesh(positions: &[Vec3], triangles: &[[u32; 3]], tolerance: f64, overlaps: Overlaps) -> Result<MeshReconstruction, MeshFitError> {
    solidcraft_kernel::mesh_fit::reconstruct_mesh(positions, triangles, tolerance, overlaps)
}

#[cfg(feature = "mesh-convert")]
/// Convert the mesh [`repair_mesh`] made of `given`, or, where that is refused for its open edges,
/// `given` itself; the answer says which.
///
/// # Errors
/// As [`reconstruct_mesh`], of `repaired`, also where both are refused.
pub fn reconstruct_repaired_mesh(
    repaired: SourceMesh<'_>,
    given: SourceMesh<'_>,
    tolerance: f64,
    overlaps: Overlaps,
) -> Result<(MeshReconstruction, ConvertedMesh), MeshFitError> {
    solidcraft_kernel::mesh_fit::reconstruct_repaired_mesh(repaired, given, tolerance, overlaps)
}

#[cfg(feature = "mesh-convert")]
/// Repair a damaged source mesh keeping its shape, under the current cooperative cancellation
/// context and the stop of the work it runs under (Cancel in the app). A mesh it cannot close
/// comes back as far as it got; its report counts what is still open.
///
/// # Errors
/// A malformed or too large mesh, and cancellation.
pub fn repair_mesh(positions: &[Vec3], triangles: &[[u32; 3]]) -> Result<MeshRepair, MeshFitError> {
    solidcraft_kernel::mesh_fit::repair_mesh(positions, triangles)
}

#[cfg(feature = "mesh-convert")]
/// Whether [`repair_mesh`] would close the mesh, asked with a small part of its work limit:
/// `None` where that is not enough to tell.
///
/// # Errors
/// A malformed mesh, and cancellation.
pub fn repair_closes(positions: &[Vec3], triangles: &[[u32; 3]]) -> Result<Option<bool>, MeshFitError> {
    solidcraft_kernel::mesh_fit::repair_closes(positions, triangles)
}
