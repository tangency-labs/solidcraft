//! Contract and reply types for `inspect.check_body` in `cmd/check_body.rs` (#39289).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::types::StringList;

/// The length below which an edge is short when `tiny_mm` is left out, in mm.
pub const DEFAULT_TINY_MM: f64 = 0.05;
/// How far an edge may lie from its faces when `tolerance_mm` is left out, in mm.
pub const DEFAULT_TOLERANCE_MM: f64 = 0.01;
/// The largest `tiny_mm` and `tolerance_mm`, in mm: far past any real part.
pub const MAX_LIMIT_MM: f64 = 1.0e6;
/// The most findings listed for one body.
pub const MAX_FINDINGS: usize = 200;
/// Only incidence, not the checks on exact geometry, applies to a mesh body.
pub const MESH_EDGES_ONLY: &str = "only triangle edge use was checked on the mesh";
/// The kernel could not supply a readable mesh.
pub const MESH_BODY: &str = "the mesh triangles could not be read";
/// Why a check was not done, when the work was cancelled.
pub const CANCELLED: &str = "the check was cancelled";

/// Check whether bodies are sound: what the kernel's own check refuses, faces that cross, open
/// edges, very short edges, very narrow faces and edges that lie off their faces. It repairs
/// nothing and changes nothing. For mesh bodies only the original triangle edges are checked.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct CheckBodyParams {
    /// The bodies to check, by name. Default (or an empty list): every body of the design, hidden
    /// ones too.
    #[serde(default)]
    pub bodies: Option<StringList>,
    /// An edge shorter than this is a `short_edge` and a face narrower than this a `narrow_face`,
    /// in mm: above 0, at most 1000000. Default: 0.05.
    #[serde(default)]
    pub tiny_mm: Option<f64>,
    /// An edge further than this from one of its faces is a `loose_edge`, in mm: above 0, at most
    /// 1000000. Default: 0.01.
    #[serde(default)]
    pub tolerance_mm: Option<f64>,
}

/// What a finding is. (No doc on the variants: they would make the schema a `oneOf` of constants
/// instead of a plain `enum`.)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FindingKind {
    Invalid,
    Crossing,
    OpenEdge,
    CrowdedEdge,
    ShortEdge,
    NarrowFace,
    LooseEdge,
}

/// How much a finding matters: an `error` makes the body unsound, a `note` is worth knowing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Error,
    Note,
}

/// The answer over every body checked: `sound` (nothing found), `usable` (notes only) or `errors`
/// (at least one error).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Sound,
    Usable,
    Errors,
}

/// A side of the stored mesh, independent of the display mesh and its split corners.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
pub struct MeshEdge {
    /// Zero-based vertex indices in the body's shared-vertex mesh.
    pub vertices: [u32; 2],
    /// Number of triangles that use this edge, in either direction.
    pub triangle_count: usize,
    /// Endpoints in the same order, in world coordinates in mm.
    pub endpoints: [[f64; 3]; 2],
}

/// Totals on the original mesh, including findings beyond the row limit.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, JsonSchema)]
pub struct MeshEdges {
    /// Edges with one triangle.
    pub open: usize,
    /// Edges with more than two triangles.
    pub crowded: usize,
}

/// One finding on a body.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Finding {
    /// What it is: `invalid` (the kernel's check refuses the body), `crossing` (an edge runs
    /// through the inside of a face), `open_edge` (a face on one side only), `crowded_edge` (used
    /// more than twice), `short_edge` (shorter than `tiny_mm`), `narrow_face` (narrower than
    /// `tiny_mm`) or `loose_edge` (further than `tolerance_mm` from one of its faces).
    pub kind: FindingKind,
    /// `error` or `note`. An open edge is an error on a body that should be closed and a note on a
    /// surface body.
    pub severity: Severity,
    /// The edge's index in the body, as `model.edges` lists it. Left out where no edge is named.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edge: Option<usize>,
    /// For a mesh body the original triangle side, in place of a model edge index.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mesh_edge: Option<MeshEdge>,
    /// The face's index in the body, as `model.faces` lists it: for a loose edge the face it lies
    /// furthest from. Left out where no face is named.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub face: Option<usize>,
    /// In mm: the exact length of an open, crowded or short edge, or how long a narrow face is, its
    /// exact area over its width.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub length_mm: Option<f64>,
    /// How wide a narrow face is, in mm: the diameter of the largest circle found that fits on it,
    /// measured straight through space. The search may miss a place up to 5 % wider.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width_mm: Option<f64>,
    /// How far a loose edge lies from the exact surface of `face`, in mm: the largest of the
    /// samples along the edge.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gap_mm: Option<f64>,
    /// Where it is, `[x, y, z]` in mm in the world: the middle of the edge, the point where the
    /// faces cross, the centre of the largest circle on a narrow face, or the point of a loose edge
    /// that lies furthest off. Left out for `invalid`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 3]>,
    /// Why it is listed, in words.
    pub why: String,
}

/// What was found on one body.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct CheckedBody {
    /// The body, by name.
    pub body: String,
    /// Whether every edge has faces on both sides.
    pub closed: bool,
    /// Present only on mesh bodies, which are checked for triangle edge use only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mesh_edges: Option<MeshEdges>,
    /// How many errors it has.
    pub errors: usize,
    /// How many notes it has.
    pub notes: usize,
    /// The findings, errors first: at most 200.
    pub findings: Vec<Finding>,
    /// How many findings there are, when `findings` leaves some out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub findings_total: Option<usize>,
}

/// A body, or a part of its check, that was not done.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct NotChecked {
    /// The body, by name.
    pub body: String,
    /// What was not checked, and why.
    pub why: String,
}

/// What `inspect.check_body` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CheckBodyResult {
    /// `sound`, `usable` or `errors`; `null` when no error was found but the check is not complete:
    /// what was not checked is never called sound.
    pub verdict: Option<Verdict>,
    /// Whether every check ran on every body asked for.
    pub complete: bool,
    /// Each body looked at, in the design's order or the order asked for.
    pub bodies: Vec<CheckedBody>,
    /// The kinds that were looked for at samples only (`loose_edge`, at points along each edge):
    /// what lies between two samples is not seen.
    pub sampled: Vec<FindingKind>,
    /// What was not checked (left out when `complete`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub not_checked: Vec<NotChecked>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
