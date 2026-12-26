//! Contract and reply types for `model.face_outlines` (`cmd/model_queries.rs`): exact analytic
//! boundaries of planar faces in model-space millimetres.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Maximum number of face selectors accepted in one `model.face_outlines` call.
pub const MAX_FACE_SELECTORS: usize = 256;

/// Maximum number of faces returned per page by `model.face_outlines`.
pub const MAX_OUTLINE_PAGE_LIMIT: usize = 64;

/// Read exact analytic outlines (lines, arcs and circles) of planar faces of a body in
/// model-space millimetres.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct FaceOutlinesParams {
    /// The body's name (1–512 UTF-8 bytes), including a placed copy's name for an occurrence.
    #[schemars(length(min = 1, max = 512))]
    pub body: String,
    /// Current face indices from `model.faces`; omitted selects all analytic planar faces of the
    /// body. Indices must be refreshed after a model edit; they are not persistent references.
    /// At most 256 selectors.
    #[serde(default)]
    #[schemars(length(max = 256))]
    pub faces: Option<Vec<FaceIndex>>,
    /// Zero-based position in the selected face list, not a kernel face index. Default: 0.
    #[serde(default)]
    pub offset: usize,
    /// Maximum faces per page, 1..=64. Default: 64. The 900 KiB reply budget may shorten a page.
    #[serde(default = "default_page_limit")]
    #[schemars(range(min = 1, max = 64))]
    pub limit: usize,
}

fn default_page_limit() -> usize {
    MAX_OUTLINE_PAGE_LIMIT
}

/// One face selector by its current zero-based `model.faces` index.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct FaceIndex {
    /// Zero-based face index from `model.faces`.
    pub index: usize,
}

/// What `model.face_outlines` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FaceOutlines {
    /// The queried body's name.
    pub body: String,
    /// Planar face outlines included in this page.
    pub faces: Vec<FaceOutline>,
    /// Planar faces in this page whose exact outline was refused when reading all planar faces
    /// (for example, a flat face with an elliptical or free-form boundary edge).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub refused: Vec<RefusedFaceOutline>,
    /// Next zero-based position in the same face selection; `null` when this page reaches the end.
    pub next: Option<usize>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// One planar face whose exact outline could not be read when reading all planar faces.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RefusedFaceOutline {
    /// Zero-based face index, as in `model.faces`.
    pub index: usize,
    /// Persistent face name from `model.faces`, when available.
    pub name: Option<String>,
    /// Whether the persistent face name is exact, as in `model.faces`.
    pub exact: bool,
    /// Why the face's exact outline was refused.
    pub reason: String,
}

/// Exact analytic outline of one planar face.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FaceOutline {
    /// Zero-based face index, as in `model.faces`.
    pub index: usize,
    /// Persistent face name from `model.faces`, when available.
    pub name: Option<String>,
    /// Whether the persistent face name is exact, as in `model.faces`.
    pub exact: bool,
    /// The face's plane and outward unit normal in model-space millimetres.
    pub plane: OutlinePlane,
    /// Connected planar regions on the face, each with its outer loop and inner holes.
    pub loops: Vec<OutlineRegion>,
}

/// A face's plane in model-space millimetres.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OutlinePlane {
    /// A point on the face's plane (mm).
    pub origin: [f64; 3],
    /// The face's outward unit normal.
    pub normal: [f64; 3],
}

/// One connected region of a planar face: outer loop counter-clockwise when viewed against
/// `plane.normal`, inner hole loops clockwise.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OutlineRegion {
    /// Closed outer boundary loop as ordered analytic segments.
    pub outer: Vec<OutlineSegment>,
    /// Closed inner hole loops as ordered analytic segments.
    pub holes: Vec<Vec<OutlineSegment>>,
}

/// One analytic B-rep boundary segment in model-space millimetres.
/// Arc and circle sweeps are right-handed about `axis` from `start`.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum OutlineSegment {
    /// Straight segment from `a` to `b`.
    Line { a: [f64; 3], b: [f64; 3] },
    /// Circular arc sweeping `sweep_rad` radians right-handed about `axis` from `start`.
    Arc { center: [f64; 3], radius: f64, axis: [f64; 3], start: [f64; 3], sweep_rad: f64 },
    /// Full circle sweeping `sweep_rad` (±2π) radians right-handed about `axis` from `start`.
    Circle { center: [f64; 3], radius: f64, axis: [f64; 3], start: [f64; 3], sweep_rad: f64 },
}
