//! solidcore's mesh fitting and repair ([`MeshFit`]): solidcore-ops' `mesh_fit` calls, their
//! values copied into kernel-api's and their errors kept in solidcore's words.

use solidcore_ops::Error;
use solidcore_ops::mesh_fit;
use solidcore_record::Vec3;
use solidcraft_kernel_api::MeshFit;
use solidcraft_kernel_api::mesh_fit::{
    ConvertedMesh, MeshFitError, MeshPart, MeshReconstruction, MeshRepair, MeshRepairReport, Overlaps, ReconstructionKind, SourceMesh,
};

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

    fn separate_mesh_parts(&self, positions: &[Vec3], triangles: &[[u32; 3]]) -> Result<Vec<MeshPart>, MeshFitError> {
        let parts = crate::watch::under_stop(|| mesh_fit::separate_mesh_parts(positions, triangles)).map_err(failed)?;
        Ok(parts.into_iter().map(|part| MeshPart { positions: part.positions, shells: part.shells }).collect())
    }

    fn repair_closes(&self, positions: &[Vec3], triangles: &[[u32; 3]], stop: &dyn Fn() -> bool) -> Result<Option<bool>, MeshFitError> {
        mesh_fit::repair_closes(positions, triangles, stop).map_err(failed)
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

    /// #38132 review: a stopped job stops the separation of a mesh into parts too, as cancelled work.
    #[test]
    fn a_stopped_job_stops_the_separation_of_a_mesh() {
        let corners = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]].map(|[x, y, z]| Vec3::new(x, y, z));
        let triangles = [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]];
        assert!(Solidcore.separate_mesh_parts(&corners, &triangles).is_ok());
        let stop = solidcraft_smlib::stop::Stop::new();
        stop.stop();
        let answer = stop.within(|| Solidcore.separate_mesh_parts(&corners, &triangles));
        assert!(matches!(answer, Err(MeshFitError::Cancelled(_))), "{:?}", answer.map(|parts| parts.len()));
    }
}
