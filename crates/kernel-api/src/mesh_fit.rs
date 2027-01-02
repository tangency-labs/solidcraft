//! Meshes fitted and repaired ([`MeshFit`]): a closed source triangle mesh rebuilt as a solid,
//! of certified planes and cylinders or of its own facets, and a damaged source mesh repaired
//! toward a closed one. General to any kernel: which method a feature asks for, and what it says
//! when a mesh is refused, is the application's.

use std::borrow::Cow;

use cad_values::Vec3;
use solidcore_record::brep::Brep;

use crate::Backend;

/// Version of the kernel's face, edge and vertex construction order for a fitted mesh. A kernel
/// that answers [`MeshFit::reconstruct_mesh`] builds in this order; applications include the
/// version in source-bound geometry identities rather than assuming an unstated order.
pub const FACE_ORDER_VERSION: u32 = 1;

/// How the kernel represented a fitted source mesh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReconstructionKind {
    /// Certified planes and circular cylinders, including planar shoulders.
    Analytic,
    /// The source mesh's planar facets, with adjacent coplanar triangles joined.
    Faceted,
}

/// What becomes of parts of a source mesh that run through each other, where its own facets are
/// kept.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Overlaps {
    /// They are united into one solid.
    #[default]
    Unite,
    /// Each keeps its own closed shell, and the shared volume counts twice: the solid built
    /// before parts were united (#37394), with a face per facet in the source's order.
    Keep,
}

/// A fitted source mesh as a record ([`MeshFit::reconstruct_mesh`]).
#[derive(Clone, Debug)]
pub struct MeshReconstruction {
    /// The reconstructed solid as a geometry record.
    pub body: Brep,
    /// The representation the kernel certified.
    pub kind: ReconstructionKind,
    /// The numbers of each face of `body`, by which applications name it. A face's number is its
    /// place in `body` in the order of [`FACE_ORDER_VERSION`], except where a fold's sides were
    /// joined into one face or parts of the mesh were united: there the faces have the numbers of
    /// the mesh's facets without either. A face made of several facets has all their numbers,
    /// pieces of one facet share its number, and the number of a facet that is gone is on no face.
    /// A curved face fitted to a united part has a number past the facets'.
    pub face_numbers: Vec<Vec<u32>>,
    /// The representation whose faces the numbers count: `kind`, but the facets for united parts.
    pub numbered: ReconstructionKind,
    /// Parts of the mesh may still run through each other in `body`, their shared volume
    /// counted twice.
    pub overlapping: bool,
    /// For a mesh whose parts were united, what SolidCraft 0.72.0 numbered its faces by.
    pub united: Option<UnitedPlaces>,
}

/// The numbers SolidCraft 0.72.0 gave the faces of a mesh whose parts are united: their places in
/// the solid it made, with both sides of every fold, or the numbers of the mesh's facets where it
/// did not unite the parts. Designs it saved name the faces by them.
#[derive(Clone, Debug)]
pub struct UnitedPlaces {
    /// The representation of that solid.
    pub kind: ReconstructionKind,
    /// 0.72.0 left the parts as shells of their own, their shared volume counted for each.
    pub apart: bool,
    /// The numbers of each face of [`MeshReconstruction::body`], in ascending order; none for a
    /// face that solid had not.
    pub places: Vec<Vec<u32>>,
}

/// A source mesh as it is handed to a kernel: its corners (mm), and its triangles over them.
pub type SourceMesh<'a> = (&'a [Vec3], &'a [[u32; 3]]);

/// Which mesh [`MeshFit::reconstruct_repaired_mesh`] made its solid of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConvertedMesh {
    /// The repaired mesh.
    Repaired,
    /// The mesh as it was given: the repaired one was refused for its open edges.
    Given,
}

/// What a mesh repair did, and what it could not put right ([`MeshFit::repair_mesh`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshRepairReport {
    /// Triangles of the mesh given.
    pub triangles_before: usize,
    /// Triangles of the repaired mesh.
    pub triangles_after: usize,
    /// Facets given more than once taken out.
    pub facets_doubled: usize,
    /// Open edges split at a corner of another face that lies on them.
    pub edges_split: usize,
    /// Facets taken off edges of more than two facets.
    pub facets_unhooked: usize,
    /// Holes filled.
    pub holes_filled: usize,
    /// Triangles those fills added.
    pub triangles_added: usize,
    /// Loose open pieces taken out.
    pub pieces_removed: usize,
    /// Triangles of the mesh taken out.
    pub triangles_removed: usize,
    /// Slivers taken out.
    pub slivers_removed: usize,
    /// Places where the surface folded back on itself in one plane, laid flat.
    pub folds_laid_flat: usize,
    /// Corners merged where the surface still folded over itself.
    pub corners_merged: usize,
    /// Edges that still have one triangle: 0 when the repaired mesh is closed.
    pub open_edges: usize,
    /// Edges that still have more than two triangles.
    pub crowded_edges: usize,
    /// Holes left open as the rim of a part flat to within the rounding of its coordinates, which
    /// may be a lone sheet or a solid too thin to tell.
    pub sheets_left_open: usize,
    /// The mesh can be split into closed, consistently wound shells that share edges. Only set
    /// when the repair could not close the mesh; the shells are not separated.
    pub shells_sharing_edges: bool,
    /// The mesh is one closed surface that touches itself along this many edges, each of four
    /// triangles (#33929): the repair cannot close it. Only set when the repair could not close
    /// the mesh, and the shells do not share edges.
    pub pinched_edges: usize,
    /// The ends (mm) of the first edge the surface touches itself along.
    pub first_pinched_edge: Option<[Vec3; 2]>,
}

impl MeshRepairReport {
    /// Whether the repaired mesh is closed: every edge has two triangles.
    #[must_use]
    pub fn closed(&self) -> bool {
        self.open_edges == 0 && self.crowded_edges == 0
    }
}

/// A source mesh repaired toward the closed boundary of a solid, with what was done to it
/// ([`MeshFit::repair_mesh`]).
#[derive(Clone, Debug)]
pub struct MeshRepair {
    /// The repaired mesh's corners (mm).
    pub positions: Vec<Vec3>,
    /// Its triangles over them.
    pub triangles: Vec<[u32; 3]>,
    /// What the repair did, and the edges it left open or crowded.
    pub report: MeshRepairReport,
}

/// Maximum number of input rows, before removing duplicate measurements.
pub const MAX_HEIGHT_SAMPLES: usize = 2_000_000;

/// One patch connected along triangle edges. Indices refer to the supplied samples.
pub struct HeightPatch {
    /// Number of consecutive faces in this patch.
    pub faces: usize,
    /// Oriented boundary walks. The last sample connects to the first.
    pub boundaries: Vec<Vec<u32>>,
    /// Surface area in square millimetres.
    pub area: f64,
}

/// Open patches of a single-height scan, or the two rows that contradict that assumption.
pub enum HeightMesh {
    /// Distinct heights at one projected point.
    Conflict([u32; 2]),
    /// Faces retained after checking all three edge lengths.
    Patches {
        /// Measured patches, in face order.
        patches: Vec<HeightPatch>,
        /// Candidate faces exceeding the edge limit.
        discarded: usize,
        /// Input rows unused by any triangle.
        unused: Vec<u32>,
        /// Repeated rows, included in the unused count.
        duplicates: Vec<u32>,
        /// Input row at each vertex.
        vertex_rows: Vec<u32>,
        /// Three compact vertex indices per triangle.
        indices: Vec<u32>,
        /// Upper median of shortest incident edges, in mm.
        spacing: Option<f64>,
    },
}

/// Why a kernel gave no fitted or repaired mesh ([`MeshFit`]), in the kernel's own words.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MeshFitError {
    /// The work was cancelled.
    #[error("{0}")]
    Cancelled(Cow<'static, str>),
    /// The mesh was refused, or the kernel failed while fitting or repairing it.
    #[error("{0}")]
    Failed(Cow<'static, str>),
}

/// A kernel's mesh fitting and repair ([`crate::OpKind::MeshFit`]).
pub trait MeshFit: Backend {
    /// Choose neighbours in projection and limit triangle edges in 3D, in millimetres.
    ///
    /// # Errors
    /// Invalid or oversized input, cancellation or triangulation failure.
    fn mesh_heights(&self, points: &[Vec3], direction: Vec3, max_edge: f64) -> Result<HeightMesh, MeshFitError>;

    /// The closed source mesh `triangles` over `positions` fitted within the length `tolerance`,
    /// keeping its facets where no analytic fit is certified, and its parts that run through each
    /// other as `overlaps` says. Source normals and display settings are unused.
    ///
    /// # Errors
    /// [`MeshFitError`]: a malformed or too large mesh, an invalid tolerance, a failure while
    /// building or exporting the solid, and cancellation.
    fn reconstruct_mesh(
        &self,
        positions: &[Vec3],
        triangles: &[[u32; 3]],
        tolerance: f64,
        overlaps: Overlaps,
    ) -> Result<MeshReconstruction, MeshFitError>;

    /// The mesh `repaired`, what [`MeshFit::repair_mesh`] made of the source mesh `given`, fitted as
    /// [`MeshFit::reconstruct_mesh`] fits a mesh, but refused where strips of zero-area triangles
    /// leave its sides open: closing them could keep a notch the repair cut. Refused for its open
    /// edges, and for nothing else, `given` is fitted instead. Also says which of the two the solid
    /// is made of.
    ///
    /// # Errors
    /// [`MeshFitError`]: as [`MeshFit::reconstruct_mesh`], of `repaired`; where both are refused,
    /// the refusal of `repaired`.
    fn reconstruct_repaired_mesh(
        &self,
        repaired: SourceMesh<'_>,
        given: SourceMesh<'_>,
        tolerance: f64,
        overlaps: Overlaps,
    ) -> Result<(MeshReconstruction, ConvertedMesh), MeshFitError>;

    /// The damaged source mesh `triangles` over `positions` repaired keeping its shape, under the
    /// kernel's cancellation and `stop`, the stop of the work it runs under. A mesh it cannot
    /// close comes back as far as it got; its report counts what is still open.
    ///
    /// # Errors
    /// [`MeshFitError`]: a malformed or too large mesh, and cancellation.
    fn repair_mesh(&self, positions: &[Vec3], triangles: &[[u32; 3]], stop: &dyn Fn() -> bool) -> Result<MeshRepair, MeshFitError>;

    /// Whether [`Self::repair_mesh`] would close the mesh, asked with a small part of its work
    /// limit: `None` where that is not enough to tell.
    ///
    /// # Errors
    /// [`MeshFitError`]: a malformed mesh, and cancellation.
    fn repair_closes(&self, positions: &[Vec3], triangles: &[[u32; 3]], stop: &dyn Fn() -> bool) -> Result<Option<bool>, MeshFitError>;
}
