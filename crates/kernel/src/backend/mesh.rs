//! solidcore's mesh rebuilding ([`Meshes`]): the solidcore-ops call this crate's callers made
//! before the interface existed, its refusal's words kept whole.

use solidcore_record::Vec3;
use solidcraft_kernel_api::mesh::{MeshRebuilt, MeshRefused, MeshRepaired, Meshes, ReconstructionKind};
use solidcraft_mesh_fit::ops::mesh;

use super::Solidcore;

impl Meshes for Solidcore {
    const FACE_ORDER_VERSION: u32 = mesh::FACE_ORDER_VERSION;

    fn reconstruct_mesh(&self, positions: &[Vec3], triangles: &[[u32; 3]], tolerance: f64) -> Result<MeshRebuilt, MeshRefused> {
        let made = mesh::reconstruct_mesh(positions, triangles, tolerance).map_err(|e| MeshRefused(e.to_string()))?;
        let kind = match made.kind {
            mesh::ReconstructionKind::Analytic => ReconstructionKind::Analytic,
            mesh::ReconstructionKind::Faceted => ReconstructionKind::Faceted,
        };
        Ok(MeshRebuilt { body: made.body, kind })
    }

    fn repair_mesh(&self, positions: &[Vec3], triangles: &[[u32; 3]]) -> Result<MeshRepaired, MeshRefused> {
        let mesh::MeshRepair { positions, triangles, report: r } = mesh::repair_mesh(positions, triangles).map_err(|e| MeshRefused(e.to_string()))?;
        Ok(MeshRepaired {
            positions,
            triangles,
            holes_filled: r.holes_filled,
            triangles_added: r.triangles_added,
            triangles_removed: (r.triangles_before + r.triangles_added).saturating_sub(r.triangles_after),
            open_edges: r.open_edges,
            crowded_edges: r.crowded_edges,
        })
    }
}
