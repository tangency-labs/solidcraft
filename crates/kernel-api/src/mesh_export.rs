//! The export mesh's values: how a body is meshed for a mesh file or an analysis mesher
//! ([`MeshSpec`], [`PlanarFaces`]) and what the mesher reports about its faces and edges
//! ([`PlanStats`]). Plain data, so a build with no kernel names them too; a kernel's adapter
//! converts its own mesher's spec and report field for field.

use cad_values::Vec3;

/// The smallest angle the export mesh aims for unless asked otherwise (degrees).
pub const MESH_MIN_ANGLE: f64 = 25.0;

/// How the export mesh meshes a body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshSpec {
    /// The farthest a facet or an edge segment may stand off the surface or curve it stands for
    /// (mm): never finer than a millionth of the body.
    pub chord: f64,
    /// The longest triangle side asked (mm). `None`: a fifth of the body's extent, the longest
    /// side the display allows. A curved face takes less where its curvature asks for less.
    pub size: Option<f64>,
    /// The smallest angle the shaping aims for (degrees, more than 0 and at most the kernel's
    /// bound). A corner of the boundary sharper than it keeps its angle.
    pub min_angle: f64,
}

impl MeshSpec {
    /// `chord`, no size asked and [`MESH_MIN_ANGLE`].
    #[must_use]
    pub const fn chord(chord: f64) -> Self {
        MeshSpec { chord, size: None, min_angle: MESH_MIN_ANGLE }
    }
}

/// How the export mesh meshes a face that lies on a plane.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlanarFaces {
    /// As every face: seeds a side apart, refinement and shaping to the smallest angle.
    #[default]
    Shaped,
    /// As few triangles as the boundary allows (#24520): a flat face takes no size, no interior
    /// points and no shaping (a box is 12 triangles). For print exports, where the count matters
    /// more than the triangles' shape.
    Compact,
}

/// How the export mesh meshes a face that does not lie on a plane (#25950).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CurvedFaces {
    /// Refined to the chord and the size asked, then shaped to the smallest angle.
    #[default]
    Shaped,
    /// Refined to the chord and the size asked alone, with no shaping to an angle: every facet
    /// stays within the chord asked of the surface, in far fewer triangles on a narrow or long
    /// face. For print exports, where the count matters more than the triangles' shape.
    Chord,
}

/// How the export mesh meshes each kind of face: those on a plane ([`PlanarFaces`]) and the
/// curved ones ([`CurvedFaces`]). A [`PlanarFaces`] alone leaves the curved faces shaped.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FaceModes {
    /// How a face on a plane is meshed.
    pub planar: PlanarFaces,
    /// How a curved face is meshed.
    pub curved: CurvedFaces,
}

impl From<PlanarFaces> for FaceModes {
    fn from(planar: PlanarFaces) -> Self {
        FaceModes { planar, curved: CurvedFaces::Shaped }
    }
}

/// How the faces of a mesh were meshed, and what was refused, limited or left out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlanStats {
    /// Planar faces meshed whole as a box or four-cornered layout, or by Delaunay.
    pub planar: usize,
    /// Faces meshed on a structured layout: a box or four-cornered grid, patches or a cut grid.
    pub structured: usize,
    /// Curved faces meshed by constrained Delaunay triangulation.
    pub delaunay: usize,
    /// Faces every method refused, filled leniently so the display has no hole.
    pub lenient: Vec<RefusedFace>,
    /// Faces left out of the mesh whole, each with why it could not be meshed.
    pub unmeshed: Vec<RefusedFace>,
    /// Edges that bound no face and could not be sampled, each with why.
    pub unsampled_edges: Vec<RefusedEdge>,
    /// Faces limited by a memory bound, or measured outside the chord tolerance with a displaced
    /// shared boundary.
    pub over_tolerance: Vec<OverTolerance>,
    /// Edges whose coarser sampling failed and kept their nodes at the rules' own level.
    pub kept_strict: Vec<RefusedEdge>,
    /// Edges of a narrow band whose finer sampling failed and kept their nodes at the rules' own
    /// level, so their chords may cross the band.
    pub kept_coarse: Vec<RefusedEdge>,
    /// Edges whose sampling stopped at a bound.
    pub edges_capped: Vec<CappedEdge>,
    /// Poles whose limit normal the kernel refused, meshed with an averaged display normal.
    pub averaged_poles: Vec<AveragedPole>,
    /// The export mesh's faces left short of its shape.
    pub unshaped: Vec<Unshaped>,
}

/// A face the export mesh left short of its shape (see [`PlanStats::unshaped`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Unshaped {
    /// The face's index in the record.
    pub face: usize,
    /// Its triangles' smallest angle in 3D (degrees).
    pub smallest_angle: f64,
    /// What limited it, each once, in the order met; empty where nothing did and a triangle is
    /// still sharper than the spec's angle.
    pub limits: Vec<ShapeLimit>,
}

/// What stopped the export mesh's shaping of a face ([`Unshaped::limits`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeLimit {
    /// It added all the points a face may have.
    Points,
    /// Its lattice had more seeds than a face may have: it was refined from its boundary alone.
    Seeds,
    /// The rounds of putting encroaching points on the edges ran out: a side was kept whole.
    Rounds,
    /// A point would encroach on a boundary side on no edge, which no node can be put on.
    SidesOnNoEdge,
    /// An extra shaping point would exceed the edge node budget.
    EdgeNodes,
    /// The point it would add lies too near a node: not added, as it would make a sliver.
    Crowded,
    /// A triangle smaller than refinement splits is still too sharp.
    Floor,
    /// A triangle's sharpest corner is a corner of the boundary sharper than the spec's angle.
    Corner,
    /// The face is narrower than the chord there, which splitting sides cannot widen.
    Narrow,
}

/// An edge a bound of its sampling stopped (see [`PlanStats::edges_capped`]).
#[derive(Clone, Debug, PartialEq)]
pub struct CappedEdge {
    /// The edge's index in the record.
    pub edge: usize,
    /// The bound: [`EdgeCap::Nodes`] where both were met.
    pub cap: EdgeCap,
    /// The farthest any of the edge's chords lies from its curve (mm), sampled.
    pub sag: f64,
    /// The most any of its chords exceeds its rules (past 1 for a rule broken).
    pub excess: f64,
    /// The chord tolerance the edge was sampled to (mm).
    pub tol: f64,
    /// Whether `sag` is within `tol`.
    pub within: bool,
}

/// A bound of an edge's sampling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeCap {
    /// The edge has the most nodes an edge may have.
    Nodes,
    /// A segment was halved as often as one may be.
    Depth,
}

/// A face with a limit or residual of sag refinement (see [`PlanStats::over_tolerance`]).
#[derive(Clone, Debug, PartialEq)]
pub struct OverTolerance {
    /// The face's index in the record.
    pub face: usize,
    /// The farthest its actual triangles lie from its surface (mm).
    pub sag: f64,
    /// The measurements `sag` could not make: the surface has no point there.
    pub unmeasured: usize,
    /// The chord tolerance the face was meshed to (mm).
    pub tol: f64,
    /// Whether every middle was measured and `sag` is within `tol` after all.
    pub within: bool,
    /// The bounds that limited it. Empty for an uncapped residual with a displaced boundary.
    pub caps: Vec<Cap>,
}

/// A memory bound of the mesher.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cap {
    /// The face's grid was thinned: the lines along u and v its division gave, and those kept.
    GridThinned {
        /// The lines along u and v the division gave.
        asked: [usize; 2],
        /// The lines kept.
        kept: [usize; 2],
    },
    /// The sag refinement added all the points it may with triangles still off the surface.
    Refine,
}

/// An edge the mesher could not sample: its index in the record and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefusedEdge {
    /// The edge's index in the record.
    pub edge: usize,
    /// Why it was refused, in the kernel's words.
    pub reason: String,
}

/// A face the mesher refused: its index in the record and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RefusedFace {
    /// The face's index in the record.
    pub face: usize,
    /// Why it was refused, in the kernel's words.
    pub reason: String,
}

/// A pole with no limit normal the kernel could give, meshed with an averaged display normal.
#[derive(Clone, Debug, PartialEq)]
pub struct AveragedPole {
    /// The face's index in the record.
    pub face: usize,
    /// The parameters of the face's nodes at the pole point.
    pub uv: Vec<[f64; 2]>,
    /// The pole point.
    pub point: Vec3,
    /// Why the kernel has no limit normal there.
    pub reason: String,
}
