//! The stub build's mesh of a body with its faces joined, under the names the solidcore build
//! re-exports from its adapter, refused. The mesh spec and report are kernel-api's, as
//! `stub::body` names them.

use solidcraft_kernel_api::record::Vec3;

use super::NO_KERNEL;
use super::body::{Body, MeshSpec, PlanStats};
use crate::{KernelError, Result};

/// A body's mesh with one vertex for each point its faces share. The stub makes none.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WeldedMesh {
    /// Vertex positions.
    pub positions: Vec<Vec3>,
    /// Triangles as vertex index triples (counter-clockwise seen from outside).
    pub triangles: Vec<[u32; 3]>,
    /// The face each triangle is on.
    pub tri_face: Vec<u32>,
    /// Each edge's nodes as vertex indices.
    pub edges: Vec<Vec<u32>>,
}

impl Body {
    /// The body meshed to `spec` with its faces joined: refused.
    ///
    /// # Errors
    /// Always: this build has no kernel.
    pub fn welded_mesh(&self, _spec: &MeshSpec, _size_at: Option<&(dyn Fn(Vec3) -> f64 + Sync)>) -> Result<(WeldedMesh, PlanStats)> {
        Err(KernelError::Failed(format!("welded mesh: {NO_KERNEL}")))
    }
}
