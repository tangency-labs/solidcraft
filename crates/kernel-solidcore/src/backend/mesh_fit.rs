//! solidcore's mesh fitting and repair ([`MeshFit`]): solidcore-ops' `mesh_fit` calls, their
//! values copied into kernel-api's and their errors kept in solidcore's words.

use solidcore_ops::Error;
use solidcore_ops::mesh_fit;
use solidcore_record::Vec3;
use solidcraft_kernel_api::MeshFit;
use solidcraft_kernel_api::mesh_fit::{MeshFitError, MeshPart, MeshReconstruction, MeshRepair, MeshRepairReport, ReconstructionKind};

use super::Solidcore;

// The construction order kernel-api names is solidcore's.
const _: () = assert!(solidcraft_kernel_api::mesh_fit::FACE_ORDER_VERSION == mesh_fit::FACE_ORDER_VERSION);

/// solidcore's failure in its own words: a cancellation apart, everything else as it says it.
fn failed(error: Error) -> MeshFitError {
    match error {
        Error::Cancelled => MeshFitError::Cancelled(error.to_string().into()),
        other => MeshFitError::Failed(other.to_string().into()),
    }
}

impl MeshFit for Solidcore {
    fn reconstruct_mesh(&self, positions: &[Vec3], triangles: &[[u32; 3]], tolerance: f64) -> Result<MeshReconstruction, MeshFitError> {
        let fitted = mesh_fit::reconstruct_mesh(positions, triangles, tolerance).map_err(failed)?;
        let kind = match fitted.kind {
            mesh_fit::ReconstructionKind::Analytic => ReconstructionKind::Analytic,
            mesh_fit::ReconstructionKind::Faceted => ReconstructionKind::Faceted,
        };
        Ok(MeshReconstruction { body: fitted.body, kind, overlapping: fitted.overlapping })
    }

    fn separate_mesh_parts(&self, positions: &[Vec3], triangles: &[[u32; 3]]) -> Result<Vec<MeshPart>, MeshFitError> {
        let parts = mesh_fit::separate_mesh_parts(positions, triangles).map_err(failed)?;
        Ok(parts.into_iter().map(|part| MeshPart { positions: part.positions, shells: part.shells }).collect())
    }

    fn repair_mesh(&self, positions: &[Vec3], triangles: &[[u32; 3]], stop: &dyn Fn() -> bool) -> Result<MeshRepair, MeshFitError> {
        let mesh_fit::MeshRepair { positions, triangles, report: r } = mesh_fit::repair_mesh(positions, triangles, stop).map_err(failed)?;
        let report = MeshRepairReport {
            triangles_before: r.triangles_before,
            triangles_after: r.triangles_after,
            facets_doubled: r.facets_doubled,
            edges_split: r.edges_split,
            facets_unhooked: r.facets_unhooked,
            holes_filled: r.holes_filled,
            triangles_added: r.triangles_added,
            pieces_removed: r.pieces_removed,
            triangles_removed: r.triangles_removed,
            slivers_removed: r.slivers_removed,
            folds_laid_flat: r.folds_laid_flat,
            corners_merged: r.corners_merged,
            open_edges: r.open_edges,
            crowded_edges: r.crowded_edges,
            sheets_left_open: r.sheets_left_open,
            shells_sharing_edges: r.shells_sharing_edges,
            pinched_edges: r.pinched_edges,
            first_pinched_edge: r.first_pinched_edge.map(|ends| ends.map(|[x, y, z]| Vec3::new(x, y, z))),
        };
        Ok(MeshRepair { positions, triangles, report })
    }
}
