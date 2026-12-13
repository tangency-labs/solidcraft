//! The stub build's mesh of a body with its faces joined and its mesh bodies, under the names the
//! solidcore build re-exports from its adapter, each refused.

use solidcraft_kernel_api::record::Vec3;

use super::body::Body;
use super::{NO_KERNEL, unanswered};
use crate::{KernelError, Result};

/// The smallest angle a mesh aims for unless asked otherwise (degrees).
pub const MESH_MIN_ANGLE: f64 = 25.0;

/// How a body is asked to be meshed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshSpec {
    /// The farthest a triangle may stand off its surface (mm).
    pub chord: f64,
    /// The longest triangle side asked (mm); `None` leaves it to the mesher.
    pub size: Option<f64>,
    /// The smallest angle aimed for (degrees).
    pub min_angle: f64,
}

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

/// What a mesher reports of the faces it left short of what was asked.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlanStats {
    /// Those faces.
    pub unshaped: Vec<Unshaped>,
}

/// A face left short of what was asked, and what limited it.
#[derive(Clone, Debug, PartialEq)]
pub struct Unshaped {
    /// The face's index.
    pub face: usize,
    /// What limited it.
    pub limits: Vec<ShapeLimit>,
}

/// What limited a face's mesh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeLimit {
    /// It has all the points a face may have.
    Points,
}

impl Body {
    /// A mesh body's points and triangles: `None`, as the stub holds no mesh body of its own.
    #[must_use]
    pub fn triangle_mesh(&self) -> Option<(&[Vec3], &[[u32; 3]])> {
        unanswered("triangle_mesh", None)
    }

    /// A mesh body's shading normals: `None`, as the stub holds no mesh body of its own.
    #[must_use]
    pub fn triangle_corner_normals(&self) -> Option<&[[Vec3; 3]]> {
        unanswered("triangle_corner_normals", None)
    }

    /// The body meshed to `spec` with its faces joined: refused.
    ///
    /// # Errors
    /// Always: this build has no kernel.
    pub fn welded_mesh(&self, _spec: &MeshSpec, _size_at: Option<&(dyn Fn(Vec3) -> f64 + Sync)>) -> Result<(WeldedMesh, PlanStats)> {
        Err(KernelError::Failed(format!("welded mesh: {NO_KERNEL}")))
    }
}

/// A mesh as a body: refused.
///
/// # Errors
/// Always: this build has no kernel.
pub fn mesh_body(_positions: &[Vec3], _triangles: &[[u32; 3]]) -> Result<Body> {
    Err(KernelError::Failed(format!("mesh body: {NO_KERNEL}")))
}

/// A mesh as a body with shading normals of its own: refused.
///
/// # Errors
/// Always: this build has no kernel.
pub fn mesh_body_with_normals(_positions: &[Vec3], _triangles: &[[u32; 3]], _normals: &[[Vec3; 3]]) -> Result<Body> {
    Err(KernelError::Failed(format!("mesh body: {NO_KERNEL}")))
}
