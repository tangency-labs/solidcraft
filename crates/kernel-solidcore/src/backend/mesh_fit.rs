//! solidcore's mesh fitting and repair ([`MeshFit`]): solidcore-ops' `mesh_fit` calls, their
//! values copied into kernel-api's and their errors kept in solidcore's words.

use solidcore_ops::Error;
use solidcore_ops::mesh_fit;
use solidcore_record::Vec3;
use solidcraft_kernel_api::MeshFit;
use solidcraft_kernel_api::mesh_fit::{
    ConvertedMesh, MeshFitError, MeshReconstruction, MeshRepair, MeshRepairReport, Overlaps, ReconstructionKind, SourceMesh,
};

use super::Solidcore;

// The construction order kernel-api names is solidcore's.
const _: () = assert!(solidcraft_kernel_api::mesh_fit::FACE_ORDER_VERSION == mesh_fit::FACE_ORDER_VERSION);

/// solidcore's failure in its own words: a cancellation and memory that ran out apart, everything
/// else as it says it.
fn failed(error: Error) -> MeshFitError {
    match error {
        Error::Cancelled => MeshFitError::Cancelled(error.to_string().into()),
        error if error.is_out_of_memory() => MeshFitError::OutOfMemory,
        other => MeshFitError::Failed(other.to_string().into()),
    }
}

/// kernel-api's choice for parts that run through each other as solidcore's.
fn shared(overlaps: Overlaps) -> mesh_fit::Overlaps {
    match overlaps {
        Overlaps::Unite => mesh_fit::Overlaps::Unite,
        Overlaps::Keep => mesh_fit::Overlaps::Keep,
    }
}

/// solidcore's fitted mesh as kernel-api's.
fn fitted(solid: mesh_fit::MeshReconstruction) -> MeshReconstruction {
    let kind = match solid.kind {
        mesh_fit::ReconstructionKind::Analytic => ReconstructionKind::Analytic,
        mesh_fit::ReconstructionKind::Faceted => ReconstructionKind::Faceted,
    };
    MeshReconstruction { body: solid.body, kind, overlapping: solid.overlapping }
}

impl MeshFit for Solidcore {
    fn reconstruct_mesh(
        &self,
        positions: &[Vec3],
        triangles: &[[u32; 3]],
        tolerance: f64,
        overlaps: Overlaps,
    ) -> Result<MeshReconstruction, MeshFitError> {
        mesh_fit::reconstruct_mesh_with(positions, triangles, tolerance, shared(overlaps)).map(fitted).map_err(failed)
    }

    fn reconstruct_repaired_mesh(
        &self,
        repaired: SourceMesh<'_>,
        given: SourceMesh<'_>,
        tolerance: f64,
        overlaps: Overlaps,
    ) -> Result<(MeshReconstruction, ConvertedMesh), MeshFitError> {
        let (solid, converted) = mesh_fit::reconstruct_repaired_mesh_with(repaired, given, tolerance, shared(overlaps)).map_err(failed)?;
        let converted = match converted {
            mesh_fit::ConvertedMesh::Repaired => ConvertedMesh::Repaired,
            mesh_fit::ConvertedMesh::Given => ConvertedMesh::Given,
        };
        Ok((fitted(solid), converted))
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Convert Mesh that runs out of memory says so and what to do, not the name of the kernel
    /// routine that asked for it (#39650). Another refusal keeps solidcore's words.
    #[test]
    fn a_mesh_that_needs_too_much_memory_says_what_to_do() {
        let refused = |reason| failed(Error::Refused { operation: "topology::Arena::insert", reason });
        let error = refused(solidcore_ops::error::OUT_OF_MEMORY);
        assert_eq!(error, MeshFitError::OutOfMemory);
        assert_eq!(
            error.to_string(),
            "Not enough memory to convert this mesh. Reduce the mesh further, close other designs or, in a browser, use the desktop app."
        );
        assert_eq!(refused("arena is full"), MeshFitError::Failed("topology::Arena::insert: arena is full".into()));
    }
}
