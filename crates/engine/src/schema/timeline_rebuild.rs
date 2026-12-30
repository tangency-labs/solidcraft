//! Contracts and result types for `inspect.propose_timeline`, `inspect.check_timeline` and
//! `import.rebuild_timeline` in `cmd/timeline_rebuild.rs` (#37828).

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::types::{Direction3, Point3};

/// What an imported body can be rebuilt as.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TimelineKind {
    /// A half-section turned once round one axis: straight cylinders and square shoulders.
    Turned,
}

/// The axis to read the section about: X, Y, Z or a construction axis's name; a line; or a
/// straight edge or round face of the model, by a point on it.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum TimelineAxis {
    Name(String),
    Line(AxisLine),
    Edge(AxisEdge),
    Face(AxisFace),
}

#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AxisLine {
    pub origin: Point3,
    pub dir: Direction3,
}

#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AxisEdge {
    pub edge: Point3,
}

#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AxisFace {
    pub face: Point3,
}

/// Propose the features an imported body, exact or mesh, can be rebuilt from, without changing the
/// design: its axis, half-section and dimensions, and every face they do not explain.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProposeTimelineParams {
    /// The body, by name. Default: the selected body, or the design's only one.
    #[serde(default)]
    pub body: Option<String>,
    /// What to look for. Default: every kind.
    #[serde(default)]
    pub kinds: Option<Vec<TimelineKind>>,
    /// Points on coaxial faces of the body, in mm: the axis suggested is one they all lie about.
    #[serde(default)]
    pub faces: Option<Vec<Point3>>,
    /// The axis to use instead of the one suggested.
    #[serde(default)]
    pub axis: Option<TimelineAxis>,
    /// How far a value or surface may be from the body's, in mm: 0.0001 to 1. Default: 0.01 for
    /// exact faces, 0.05 for a mesh, which is also what its surfaces are fitted within.
    #[serde(default)]
    #[schemars(range(min = 0.0001, max = 1.0))]
    pub tolerance: Option<f64>,
    /// Values in mm to use for dimensions, by their `id` in the proposal. Default: the roundest
    /// value within the tolerance of the measured one.
    #[serde(default)]
    pub values: Option<BTreeMap<String, f64>>,
    /// Dimensions to keep exactly as measured, by `id`.
    #[serde(default)]
    pub keep: Option<Vec<String>>,
}

/// Rebuild an imported body as a dimensioned sketch and a Revolve in a new design, after comparing
/// the result with the body. The design it is in stays as it is.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RebuildTimelineParams {
    /// Where to save the new design. Required without a window; with one, left out, the new design
    /// opens in a tab of its own.
    #[serde(default)]
    pub path: Option<String>,
    /// Replace a file already at `path`. Default: false.
    #[serde(default)]
    pub overwrite: Option<bool>,
    /// The body, by name. Default: the selected body, or the design's only one.
    #[serde(default)]
    pub body: Option<String>,
    /// As for `inspect.propose_timeline`.
    #[serde(default)]
    pub kinds: Option<Vec<TimelineKind>>,
    /// As for `inspect.propose_timeline`.
    #[serde(default)]
    pub faces: Option<Vec<Point3>>,
    /// As for `inspect.propose_timeline`.
    #[serde(default)]
    pub axis: Option<TimelineAxis>,
    /// As for `inspect.propose_timeline`.
    #[serde(default)]
    #[schemars(range(min = 0.0001, max = 1.0))]
    pub tolerance: Option<f64>,
    /// As for `inspect.propose_timeline`.
    #[serde(default)]
    pub values: Option<BTreeMap<String, f64>>,
    /// As for `inspect.propose_timeline`.
    #[serde(default)]
    pub keep: Option<Vec<String>>,
}

/// What the body's faces are.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TimelineSource {
    /// The body's own exact surfaces.
    Exact,
    /// Surfaces fitted to a mesh's triangles.
    Mesh,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct AxisCandidate {
    pub origin: [f64; 3],
    pub dir: [f64; 3],
    /// The share of the body's area on faces about it, 0 to 1.
    pub share: f64,
    /// Where those faces begin and end along it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ends: Option<[[f64; 3]; 2]>,
    /// The faces that show it: its cylinders and square planes.
    pub faces: Vec<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DimensionKind {
    /// An outer diameter.
    Diameter,
    /// A bore's diameter.
    Bore,
    /// A shoulder's distance from the first end face.
    Position,
    /// The other end face's distance from the first.
    Length,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct ProposedDimension {
    /// Its name in `values` and `keep`, and the parameter's in the new design.
    pub id: String,
    pub kind: DimensionKind,
    /// What it is on the body, in mm.
    pub measured: f64,
    /// What it will be, in mm.
    pub value: f64,
    /// Whether it was asked to stay as measured.
    pub kept: bool,
    /// The faces it holds.
    pub faces: Vec<usize>,
    /// Where the edge it holds runs in the section: [radius, distance from the first end face].
    pub edge: [[f64; 2]; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UnresolvedWhy {
    /// A cylinder about another axis, such as a cross hole.
    OffAxis,
    /// A plane not square to the axis, such as a keyway's side.
    Oblique,
    /// Neither a cylinder nor a plane.
    OtherSurface,
    /// Its cylinder or shoulder does not go all the way round.
    Interrupted,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct UnresolvedFace {
    pub face: usize,
    pub why: UnresolvedWhy,
    /// For an interrupted one, the share of the whole ring that is there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub covered: Option<f64>,
    /// A point on its edge.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 3]>,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct MeshLand {
    /// The diameter it supports, by `id`.
    pub dimension: String,
    /// How many directions from the axis have a corner of the mesh.
    pub directions: usize,
    /// The widest angle without one, in degrees.
    pub largest_gap_deg: f64,
    /// How far the corners are from the fitted cylinder, in mm.
    pub rms_mm: f64,
    pub max_mm: f64,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct MeshCut {
    pub angle_deg: f64,
    /// How far the mesh's cut runs from the section, in mm; none where there is no mesh.
    pub max_off_mm: Option<f64>,
    /// The cut's length as a share of the section's.
    pub covered: f64,
}

/// How well a mesh shows the section.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct MeshSupport {
    pub triangle_count: usize,
    pub lands: Vec<MeshLand>,
    /// The mesh cut by half-planes evenly about the axis.
    pub cuts: Vec<MeshCut>,
    /// Whether every land has corners all round it, none more than 30 degrees from the next.
    pub enough: bool,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct SectionPlane {
    pub origin: [f64; 3],
    pub x_dir: [f64; 3],
    pub y_dir: [f64; 3],
}

/// What `inspect.propose_timeline` returns.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct ProposedTimeline {
    pub body: String,
    pub kind: TimelineKind,
    pub source: TimelineSource,
    /// Whether it can be rebuilt: a closed section that explains every face.
    pub ready: bool,
    /// Why it is not ready.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    pub tolerance: f64,
    /// The axes its cylinders suggest, that of the most area first.
    pub axes: Vec<AxisCandidate>,
    /// The axis used.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub axis: Option<AxisCandidate>,
    /// Where the section is drawn: y along the axis from the first end face, x away from it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plane: Option<SectionPlane>,
    /// The closed section as measured, [radius, distance from the first end face], with the
    /// material on its left.
    pub section: Vec<[f64; 2]>,
    pub dimensions: Vec<ProposedDimension>,
    pub unresolved: Vec<UnresolvedFace>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mesh: Option<MeshSupport>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TimelineMatch {
    /// Every face has its counterpart and the surfaces lie on each other within the tolerance.
    Matches,
    Differs,
    /// Nothing was compared; `why` says what stood in the way.
    NotChecked,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct FaceDiffers {
    /// Faces of the body, or of the rebuilt one.
    pub of: ComparedBody,
    pub faces: Vec<usize>,
    /// The dimension that holds them, by `id`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dimension: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ComparedBody {
    Source,
    Rebuilt,
}

/// What `inspect.check_timeline` returns.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct CheckedTimeline {
    pub status: TimelineMatch,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// How many of the body's faces were compared, one by one.
    pub faces_checked: usize,
    /// Faces without a counterpart of the same kind, place, axis and radius.
    pub differs: Vec<FaceDiffers>,
    /// How far the two surfaces are from each other at most, in mm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_mm: Option<f64>,
    /// The distance allowed: the tolerance, and for a mesh also how far its flat facets lie inside
    /// the round.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allowed_mm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_volume_mm3: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rebuilt_volume_mm3: Option<f64>,
    pub proposal: ProposedTimeline,
}

/// What `import.rebuild_timeline` returns.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct RebuiltTimeline {
    /// The file the new design was saved to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The new design's body.
    pub body: String,
    /// The parameters of the new design, one for each dimension.
    pub parameters: Vec<String>,
    pub check: CheckedTimeline,
}
