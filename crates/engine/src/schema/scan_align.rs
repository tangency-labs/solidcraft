//! Typed parameter contract and result schema for `scan.align` (#14353).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::types::IdOrName;

/// Align a point cloud or mesh occurrence(s) by defining a 3-2-1 source datum frame (primary
/// plane, in-plane secondary direction, and projected origin) and mapping it rigidly (`det = +1`)
/// onto the model origin frame or an explicit target frame.
///
/// Or give `pairs` instead of `plane`, `direction` and `origin`: points of the scan and the points
/// of a fixed reference they belong on. The scan then moves rigidly (scale one, never mirrored) so
/// that the sum of the squared distances over all pairs is least (#14354).
///
/// Or give `refine`, once the scan lies near its place: its points are then paired with the nearest
/// ones of a fixed mesh or cloud, again and again, and the scan moves rigidly until they fit no
/// better (#14355).
///
/// Pass `preview: true` to compute the fit residuals, source/target frames, and rigid transform
/// without modifying the document.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ScanAlignParams {
    /// Point cloud to align, by id or name. Give `cloud` or occurrence target keys, not both.
    #[serde(default)]
    pub cloud: Option<IdOrName>,
    /// Single occurrence to align, by id or name.
    #[serde(default)]
    pub occurrence: Option<IdOrName>,
    /// One or more occurrences to align, by id or name (1..64).
    #[serde(default)]
    pub occurrences: Option<Value>,
    /// Single occurrence path `[parent_id, ..., occurrence_id]` (1..64 ids).
    #[serde(default)]
    pub path: Option<Vec<u64>>,
    /// One or more occurrence paths `[[ids...], ...]` (1..64 paths).
    #[serde(default)]
    pub paths: Option<Vec<Vec<u64>>>,
    /// Matching points, instead of `plane`, `direction` and `origin`: three to 1,000 pairs that are
    /// not on one line. Every pair counts the same and none is left out. A small distance shows
    /// that the pairs agree with each other, not that they are the right places.
    #[serde(default)]
    pub pairs: Option<Vec<ScanPairParam>>,
    /// Fit a scan that already lies near its place closer to a fixed mesh or cloud, instead of
    /// `pairs` or `plane`, `direction` and `origin`.
    #[serde(default)]
    pub refine: Option<ScanRefineParam>,
    /// Primary plane on the scan (needed without `pairs` or `refine`):
    /// - `{"points": [[x,y,z], ...]}` (at least 3 noncollinear sample points for least-squares fit),
    /// - a plane name (`"XY"`, `"XZ"`, `"YZ"`, or a construction plane name),
    /// - `{"origin": [x,y,z], "normal": [x,y,z]}`, or
    /// - `{"face": [x,y,z]}` (a point on a planar face).
    #[serde(default)]
    pub plane: Option<Value>,
    /// Secondary direction (projected into the primary plane; needed without `pairs` or `refine`):
    /// - `{"from": [x,y,z], "to": [x,y,z]}` (two distinct points),
    /// - `{"vector": [x,y,z]}` (explicit non-zero vector),
    /// - `{"edge": [x,y,z]}` (a point on a straight model edge; curved edges are rejected), or
    /// - an axis name (`"X"`, `"Y"`, `"Z"`, `"-X"`, `"-Y"`, `"-Z"`, or a construction axis name).
    #[serde(default)]
    pub direction: Option<Value>,
    /// Explicit source frame origin `[x, y, z]` (or `"origin"` for `[0, 0, 0]`), or
    /// `{"points": [[x,y,z], ...]}` for the average of several points (points spread evenly
    /// round a hole or a ring give its middle), projected orthogonally onto the primary plane.
    /// Needed without `pairs` or `refine`.
    #[serde(default)]
    pub origin: Option<Value>,
    /// Target frame to align onto. Default: world origin frame (`XY` plane, `+X` direction,
    /// `[0, 0, 0]` origin). Accepts `"world"`, `"XY"|"XZ"|"YZ"`, a construction plane name, or
    /// `{"origin": [x,y,z], "x_axis": [x,y,z], "z_axis": [x,y,z]}`.
    #[serde(default)]
    pub target: Option<Value>,
    /// Reverse the primary plane normal (`Z`) while keeping a right-handed frame (`det = +1`).
    #[serde(default)]
    pub flip_normal: Option<bool>,
    /// Reverse the projected in-plane direction (`X`) while keeping a right-handed frame (`det = +1`).
    #[serde(default)]
    pub flip_direction: Option<bool>,
    /// Planarity and degeneracy tolerance in mm. Default: `1e-6`. With `pairs`: how far a pair may
    /// stay apart before `within_tolerance` is false. Default then: `0.1`.
    #[serde(default)]
    pub tolerance: Option<f64>,
    /// `true` computes fit statistics and placement without changing the document. Default: `false`.
    #[serde(default)]
    pub preview: Option<bool>,
    /// For occurrence targets: `true` (default) captures the new placement in one undo step;
    /// `false` stores it as a pending move (like `occurrence.align`).
    #[serde(default)]
    pub capture: Option<bool>,
    /// For occurrence targets: allow aligning grounded occurrences. Default: `false`.
    #[serde(default)]
    pub move_grounded: Option<bool>,
}

/// How to fit a scan closer to a fixed reference from where it is now.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ScanRefineParam {
    /// The mesh body to fit to, by name. It stays where it is. Give `mesh` or `cloud`. A solid is
    /// refused: fitting to its display mesh would pass an approximation off as its exact faces.
    #[serde(default)]
    pub mesh: Option<String>,
    /// The point cloud to fit to, by id or name. It stays where it is.
    #[serde(default)]
    pub cloud: Option<IdOrName>,
    /// A sample is paired only with a reference point at most this far away, in mm. Default: 5% of
    /// the diagonal of the samples' bounding box.
    #[serde(default)]
    pub max_distance: Option<f64>,
    /// The share of the samples, 0 to 0.9, that each step leaves out: those farthest from the
    /// reference. Default: 0.1.
    #[serde(default)]
    pub leave_out: Option<f64>,
    /// The most samples taken from the scan, 100 to 200,000: every n-th point of a cloud, or points
    /// spread evenly over a mesh. The same input gives the same samples. Default: 5,000.
    #[serde(default)]
    pub samples: Option<u64>,
    /// The most steps, 1 to 1,000. Default: 100.
    #[serde(default)]
    pub max_steps: Option<u64>,
    /// Go only by the scan within `radius` of these places `[x, y, z]`, where it is now. At most 1,000.
    #[serde(default)]
    pub near: Option<Vec<[f64; 3]>>,
    /// Leave out the scan within `radius` of these places, such as a fixture. At most 1,000. Wins
    /// over `near`.
    #[serde(default)]
    pub not_near: Option<Vec<[f64; 3]>>,
    /// How far `near` and `not_near` reach, in mm. Needed with them.
    #[serde(default)]
    pub radius: Option<f64>,
}

/// Why the search of `refine` ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScanRefineStop {
    /// Another step would move the scan by next to nothing.
    Settled,
    /// It was still moving after the last step allowed.
    StepLimit,
    /// Fewer than 10% of the samples have the reference within `max_distance`. Nothing is moved.
    LittleOverlap,
    /// The scan can slide or turn along the reference and fit as well. Nothing is moved.
    Undetermined,
}

/// How far the scan lies from the reference, over all its samples.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
pub struct ScanRefineApart {
    /// The samples with the reference within `max_distance`.
    pub matched: usize,
    /// Root-mean-square distance over all the samples, in mm. One without a match counts as
    /// `max_distance`, so losing matches never looks like a better fit.
    pub rms_mm: f64,
    /// Half of all the samples lie within this distance, in mm.
    pub median_mm: f64,
}

/// What `refine` did, and what it went by.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ScanRefineInfo {
    /// The reference's name.
    pub reference: String,
    /// Why the search ended.
    pub stopped: ScanRefineStop,
    /// The steps made.
    pub steps: usize,
    /// The samples taken from the scan: what `matched` and `used` are out of.
    pub samples: usize,
    /// The samples the last step went by: those matched, without the ones `leave_out` leaves out.
    pub used: usize,
    /// Before the first step.
    pub before: ScanRefineApart,
    /// After the last step, over the same samples.
    pub after: ScanRefineApart,
    /// The largest distance at which samples were paired, in mm.
    pub max_distance_mm: f64,
    /// The share of the samples left out as farthest away.
    pub leave_out: f64,
    /// The most steps allowed.
    pub max_steps: usize,
    /// For a cloud with more than 2,000,000 points as the reference: every how many-th point of it
    /// was used.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference_step: Option<usize>,
}

/// A point of the scan and the point of the fixed reference it belongs on.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ScanPairParam {
    /// The point on the scan, where it is now: `[x, y, z]` in mm.
    pub scan: [f64; 3],
    /// The same place on the reference, which stays where it is: `[x, y, z]` in mm.
    pub fixed: [f64; 3],
}

/// How well one pair of points fits after an alignment by `pairs`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ScanPairInfo {
    /// Distance between its two points after the alignment, in mm.
    pub distance_mm: f64,
    /// Root-mean-square distance of the other pairs when they are aligned without this one, in mm.
    /// A value far below `rms_mm` points at this pair. Absent when the others can't be aligned
    /// alone, as with three pairs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rms_without_mm: Option<f64>,
    /// Distance between this pair's own points in that alignment, in mm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub distance_without_mm: Option<f64>,
}

/// Primary plane fit and unsigned residual statistics (in mm).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ScanPlaneFitInfo {
    /// Point on the plane (centroid of samples for fitted planes), in mm.
    pub origin: [f64; 3],
    /// Unit plane normal (before optional `flip_normal`).
    pub normal: [f64; 3],
    /// Number of sample points (`0` for an existing explicit plane).
    pub sample_count: usize,
    /// Root-mean-square of unsigned point-to-plane distances, in mm.
    pub rms_residual_mm: f64,
    /// Maximum absolute point-to-plane distance, in mm.
    pub max_abs_residual_mm: f64,
    /// Whether `max_abs_residual_mm <= tolerance`.
    pub is_planar: bool,
}

/// Explicit source origin and its orthogonal projection onto the primary plane (in mm).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ScanOriginInfo {
    /// Original picked/supplied origin point, in mm.
    pub raw_origin: [f64; 3],
    /// Orthogonal projection onto the primary plane, in mm.
    pub projected_origin: [f64; 3],
    /// Unsigned distance from `raw_origin` to the primary plane, in mm.
    pub off_plane_distance_mm: f64,
}

/// Right-handed orthonormal 3D frame (`x × y = z`, `det = +1`).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ScanFrameInfo {
    /// Frame origin, in mm.
    pub origin: [f64; 3],
    /// Unit X axis.
    pub x_axis: [f64; 3],
    /// Unit Y axis (`z_axis × x_axis`).
    pub y_axis: [f64; 3],
    /// Unit Z axis (plane normal).
    pub z_axis: [f64; 3],
}

/// What `scan.align` returns (for both `preview: true` and applied alignment).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ScanAlignResult {
    /// Whether this call only previewed without modifying the document.
    pub preview: bool,
    /// Target kind: `"cloud"` or `"occurrences"`.
    pub target_kind: String,
    /// Aligned point cloud id, when `target_kind == "cloud"`.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<u64>")]
    pub cloud: Option<solidcraft_doc::ids::ObjectId>,
    /// Aligned occurrence ids, when `target_kind == "occurrences"`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub occurrences: Vec<u64>,
    /// Aligned occurrence paths, when `target_kind == "occurrences"`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<Vec<u64>>,
    /// Human-readable names of everything that moved (or will move in preview).
    pub moved_names: Vec<String>,
    /// Shared child occurrence paths that also move in other instances of their parent component.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shared: Vec<Vec<u64>>,
    /// For occurrence targets: whether the move was left pending (`capture: false`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending: Option<bool>,
    /// Primary plane fit and unsigned residuals in mm. Absent with `pairs` and `refine`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plane: Option<ScanPlaneFitInfo>,
    /// Raw and projected source origin in mm. Absent with `pairs` and `refine`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<ScanOriginInfo>,
    /// Resolved right-handed source frame. Absent with `pairs` and `refine`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_frame: Option<ScanFrameInfo>,
    /// Resolved right-handed target frame. Absent with `pairs` and `refine`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_frame: Option<ScanFrameInfo>,
    /// With `pairs`: each pair's distances, in the order given.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pairs: Vec<ScanPairInfo>,
    /// With `pairs`: root-mean-square of the pairs' distances, in mm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rms_mm: Option<f64>,
    /// With `pairs`: the largest of the pairs' distances, in mm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_mm: Option<f64>,
    /// With `pairs`: the tolerance `max_mm` was held against, in mm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tolerance_mm: Option<f64>,
    /// With `pairs` or `refine`: how far the scan turns, in degrees (its shift is in `world_transform`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_deg: Option<f64>,
    /// With `pairs`: whether `max_mm` is within the tolerance.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub within_tolerance: Option<bool>,
    /// With `pairs`: the numbers of the pairs worth checking, counted from 1. Without such a pair
    /// the others fit at least twice as well. They are still part of the alignment.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check: Option<Vec<usize>>,
    /// With `refine`: how the search went.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refine: Option<ScanRefineInfo>,
    /// With `pairs` or `refine`: what the distances can't tell.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// World-space proper rigid delta (column-major 4×4 `m[col][row]`, matching `solidcraft_doc::Mat`).
    pub world_transform: [[f64; 4]; 4],
    /// World-space proper rigid delta as 16 row-major numbers.
    pub world_matrix: Vec<f64>,
    /// For point clouds: the final composed placement (column-major 4×4 `m[col][row]`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub composed_transform: Option<[[f64; 4]; 4]>,
    /// For point clouds: the final composed placement matrix (16 row-major numbers).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub composed_matrix: Option<Vec<f64>>,
    /// Determinant of the 3×3 rotation matrix (guaranteed `+1.0` within tolerance).
    pub determinant: f64,
    /// Maximum absolute entry of `RᵀR − I`.
    pub orthogonality_error: f64,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
