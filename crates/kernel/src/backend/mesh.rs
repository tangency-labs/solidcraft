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
        // The repair polls solidcore's cancellation context: the stop token of the work it runs
        // under (Cancel in the app) is put there, as the other solidcore calls do.
        let run = || mesh::repair_mesh(positions, triangles);
        let repaired = match solidcraft_smlib::stop::token() {
            Some(token) => solidcore_ops::cancel::within(&token, run),
            None => run(),
        };
        let mesh::MeshRepair { positions, triangles, report: r } = repaired.map_err(|e| MeshRefused(e.to_string()))?;
        Ok(MeshRepaired {
            positions,
            triangles,
            holes_filled: r.holes_filled,
            triangles_added: r.triangles_added,
            triangles_removed: r.triangles_removed,
            open_edges: r.open_edges,
            crowded_edges: r.crowded_edges,
            sheets_left_open: r.sheets_left_open,
        })
    }
}
