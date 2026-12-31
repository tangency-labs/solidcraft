//! The router's mesh fitting and repair ([`solidcraft_kernel_api::MeshFit`]), as
//! `solidcraft_kernel::mesh_fit`: a closed source triangle mesh fitted as a solid, and a damaged
//! source mesh repaired toward a closed one, by the kernel that runs the call. Convert Mesh's
//! Standard method and its Repair option call them; the stub build refuses both.
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

#[cfg(feature = "solidcore")]
use solidcraft_kernel_api::MeshFit;
use solidcraft_kernel_api::OpKind;
use solidcraft_kernel_api::record::Vec3;

pub use solidcraft_kernel_api::mesh_fit::{
    ConvertedMesh, FACE_ORDER_VERSION, MeshFitError, MeshPart, MeshReconstruction, MeshRepair, MeshRepairReport, Overlaps, ReconstructionKind,
    SourceMesh,
};

#[cfg(not(feature = "solidcore"))]
use crate::stub::NO_KERNEL;
use crate::{Which, which};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::backend::Solidcore;

/// The closed source mesh `triangles` over `positions` fitted within the length `tolerance`, as
/// the kernel that runs the call fits it: certified planes and cylinders, or its own facets where
/// no analytic fit is certified.
///
/// # Errors
/// [`MeshFitError`]: a malformed or too large mesh, an invalid tolerance, a failure while building
/// or exporting the solid, and cancellation; always in the stub build.
pub fn reconstruct_mesh(positions: &[Vec3], triangles: &[[u32; 3]], tolerance: f64, overlaps: Overlaps) -> Result<MeshReconstruction, MeshFitError> {
    match which(OpKind::MeshFit) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.reconstruct_mesh(positions, triangles, tolerance, overlaps),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(MeshFitError::Failed(format!("fitting a mesh: {NO_KERNEL}").into())),
    }
}

/// The separate parts of the closed source mesh `triangles` over `positions`, each with the
/// hollows in it, in the order of their first facets, for a fitter that takes one part at a time
/// (Convert Mesh's Reconstruct method). Empty for a mesh that is one closed surface, or whose
/// surfaces are not all closed: it stays whole.
///
/// # Errors
/// [`MeshFitError`]: a hollow that crosses the outside of a part, a shell wound as a hollow that
/// lies in no part, and cancellation. The stub build tells no parts apart: the mesh stays whole.
pub fn separate_mesh_parts(positions: &[Vec3], triangles: &[[u32; 3]]) -> Result<Vec<MeshPart>, MeshFitError> {
    match which(OpKind::MeshFit) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.separate_mesh_parts(positions, triangles),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Ok(Vec::new()),
    }
}

/// The mesh `repaired`, what [`repair_mesh`] made of the source mesh `given`, fitted as
/// [`reconstruct_mesh`] fits a mesh, but refused where strips of zero-area triangles leave its
/// sides open: closing them could keep a notch the repair cut. Refused for its open edges, and for
/// nothing else, `given` is fitted instead. Also says which of the two the solid is made of.
///
/// # Errors
/// [`MeshFitError`]: as [`reconstruct_mesh`], of `repaired`; where both are refused, the refusal
/// of `repaired`.
pub fn reconstruct_repaired_mesh(
    repaired: SourceMesh<'_>,
    given: SourceMesh<'_>,
    tolerance: f64,
    overlaps: Overlaps,
) -> Result<(MeshReconstruction, ConvertedMesh), MeshFitError> {
    match which(OpKind::MeshFit) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.reconstruct_repaired_mesh(repaired, given, tolerance, overlaps),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(MeshFitError::Failed(format!("fitting a mesh: {NO_KERNEL}").into())),
    }
}

/// The damaged source mesh `triangles` over `positions` repaired keeping its shape, under the
/// kernel's cancellation and the stop of the work it runs under ([`crate::stop_token`], Cancel in
/// the app). A mesh it cannot close comes back as far as it got; its report counts what is still
/// open.
///
/// # Errors
/// [`MeshFitError`]: a malformed or too large mesh, and cancellation; always in the stub build.
pub fn repair_mesh(positions: &[Vec3], triangles: &[[u32; 3]]) -> Result<MeshRepair, MeshFitError> {
    match which(OpKind::MeshFit) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.repair_mesh(positions, triangles, &|| crate::stop_token().is_some_and(|token| token.is_cancelled())),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(MeshFitError::Failed(format!("repairing a mesh: {NO_KERNEL}").into())),
    }
}

/// Whether [`repair_mesh`] would close the mesh, asked with a small part of its work limit:
/// `None` where that is not enough to tell.
///
/// # Errors
/// [`MeshFitError`]: a malformed mesh, and cancellation; always in the stub build.
pub fn repair_closes(positions: &[Vec3], triangles: &[[u32; 3]]) -> Result<Option<bool>, MeshFitError> {
    match which(OpKind::MeshFit) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.repair_closes(positions, triangles, &|| crate::stop_token().is_some_and(|token| token.is_cancelled())),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(MeshFitError::Failed(format!("repairing a mesh: {NO_KERNEL}").into())),
    }
}
