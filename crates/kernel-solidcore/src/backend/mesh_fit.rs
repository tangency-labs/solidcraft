//! solidcore's mesh fitting and repair ([`MeshFit`]): solidcore-ops' `mesh_fit` calls, their
//! values copied into kernel-api's and their errors kept in solidcore's words.

use solidcore_ops::Error;
use solidcore_ops::mesh_fit;
use solidcore_record::Vec3;
use solidcraft_kernel_api::MeshFit;
use solidcraft_kernel_api::mesh_fit::{
    ConvertedMesh, HeightMesh, HeightPatch, MAX_HEIGHT_SAMPLES, MeshFitError, MeshReconstruction, MeshRepair, MeshRepairReport, Overlaps,
    ReconstructionKind, SourceMesh,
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
    fn mesh_heights(&self, points: &[Vec3], direction: Vec3, max_edge: f64) -> Result<HeightMesh, MeshFitError> {
        use solidcore::scan_mesh::{MAX_SAMPLES, ScanMeshError, mesh_heights};
        const _: () = assert!(MAX_HEIGHT_SAMPLES == MAX_SAMPLES);
        if points.len() > MAX_SAMPLES {
            return Err(MeshFitError::Failed(format!("{} samples exceed the limit of {MAX_SAMPLES}", points.len()).into()));
        }
        let native = |p: Vec3| solidcore::Vec3::new(p.x, p.y, p.z);
        let work = || {
            solidcore_ops::session::run("mesh height samples", |kernel| {
                let samples: Vec<_> = points.iter().copied().map(native).collect();
                match mesh_heights(kernel, &samples, native(direction), max_edge) {
                    Err(ScanMeshError::Kernel(error)) => Err(error),
                    Err(ScanMeshError::TooManySamples { count }) => {
                        Ok(Err(Error::Mesh(format!("{count} samples exceed the limit of {MAX_SAMPLES}").into())))
                    }
                    Err(ScanMeshError::ConflictingHeights { rows }) => Ok(Ok(HeightMesh::Conflict(rows))),
                    Ok(mesh) => {
                        let indexed = mesh.indexed(kernel, &samples)?;
                        Ok(Ok(HeightMesh::Patches {
                            patches: mesh
                                .patches
                                .into_iter()
                                .map(|p| HeightPatch { faces: p.triangle_count(), boundaries: p.boundaries, area: p.area })
                                .collect(),
                            discarded: mesh.discarded,
                            unused: mesh.unused,
                            duplicates: mesh.duplicates,
                            vertex_rows: indexed.vertex_rows,
                            indices: indexed.indices,
                            spacing: indexed.spacing,
                        }))
                    }
                }
            })
            .flatten()
            .map_err(failed)
        };
        match solidcraft_smlib::stop::token() {
            Some(token) => solidcore_ops::cancel::within(&token, work),
            None => work(),
        }
    }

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
