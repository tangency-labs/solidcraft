//! Meshes rebuilt as solids ([`Meshes`]): a source triangle mesh converted within a length
//! tolerance, as certified planes and cylinders where the kernel can prove them, else as the
//! mesh's own facets. Positions and triangles in, the record out.

use cad_values::Vec3;
use solidcore_record::brep::Brep;

use crate::Backend;

/// What a rebuilt mesh is made of, as the kernel certified it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReconstructionKind {
    /// Certified planes and circular cylinders, including planar shoulders.
    Analytic,
    /// The source mesh's planar facets, with adjacent coplanar triangles joined.
    Faceted,
}

/// A source mesh rebuilt as a solid.
#[derive(Clone, Debug)]
pub struct MeshRebuilt {
    /// The solid, as the record.
    pub body: Brep,
    /// What it is made of.
    pub kind: ReconstructionKind,
}

/// A mesh the kernel would not rebuild, in its words: a malformed or too large mesh, a tolerance
/// it refuses, or a failure while building.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct MeshRefused(pub String);

/// A source mesh repaired toward the closed boundary of a solid ([`Meshes::repair_mesh`]): its
/// corners and triangles, and what the repair did.
#[derive(Clone, Debug, PartialEq)]
pub struct MeshRepaired {
    /// The repaired mesh's corners (mm).
    pub positions: Vec<Vec3>,
    /// Its triangles over them.
    pub triangles: Vec<[u32; 3]>,
    /// Holes filled.
    pub holes_filled: usize,
    /// Triangles the fills added.
    pub triangles_added: usize,
    /// Triangles taken out: given twice, fins, flaps off edges of more than two, loose debris,
    /// slivers, and those a collapse, a merge or a fold laid flat leaves without area. A triangle
    /// split in two is not counted.
    pub triangles_removed: usize,
    /// Edges still of one triangle: none when the mesh is closed.
    pub open_edges: usize,
    /// Edges still of more than two triangles.
    pub crowded_edges: usize,
    /// Holes left open because their rim bounds a lone sheet, flat to within rounding, that
    /// encloses nothing: filling it would make a "solid" of no volume.
    pub sheets_left_open: usize,
}

impl MeshRepaired {
    /// Whether the repaired mesh is closed: every edge has two triangles.
    pub fn closed(&self) -> bool {
        self.open_edges == 0 && self.crowded_edges == 0
    }
}

/// The mesh rebuilding of one kernel ([`crate::OpKind::Mesh`]).
pub trait Meshes: Backend {
    /// The version of the face order a rebuilt mesh comes back in: a rebuild cached under another
    /// version is stale.
    const FACE_ORDER_VERSION: u32;
    /// `triangles` over `positions` rebuilt as a solid within `tolerance` (mm), keeping its facets
    /// where no analytic form is certified. Source normals and display settings are not used.
    fn reconstruct_mesh(&self, positions: &[Vec3], triangles: &[[u32; 3]], tolerance: f64) -> Result<MeshRebuilt, MeshRefused>;
    /// `triangles` over `positions` repaired keeping its shape: corners within a micrometre made
    /// one, doubled facets and fins taken out, faces that meet part way along an edge split
    /// there, edges of more than two facets left with two, every sheet turned one way, holes
    /// filled over their own corners, loose debris and slivers taken out, and folds in one plane
    /// laid flat. `positions` keep their places, but a repaired triangle may use another corner
    /// in place of one within 10 µm of it: the short edge of a needle is collapsed, and corners
    /// crowded round a fold are made one. A closed result faces out of its material. A mesh that
    /// cannot be closed comes back as far as it got, its open and crowded edges counted.
    fn repair_mesh(&self, positions: &[Vec3], triangles: &[[u32; 3]]) -> Result<MeshRepaired, MeshRefused>;
}
