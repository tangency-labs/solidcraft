//! Contracts and result types for `inspect.propose_timeline`, `inspect.check_timeline` and
//! `import.rebuild_timeline` in `cmd/timeline_rebuild.rs` (#37828, #37754).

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
    /// A profile of lines, arcs and circles extruded once: two flat ends, and walls square to them
    /// all the way from one to the other.
    Straight,
}

/// An edit to try on what the body would be rebuilt as.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TimelineTrial {
    /// Values in mm to set, by dimension `id`: of those that drive only.
    pub set: BTreeMap<String, f64>,
    /// Dimensions that must stay as they are, by `id`; any that does not is named in `broken`.
    #[serde(default)]
    pub keep: Option<Vec<String>>,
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
/// design: its axis and half-section or its direction and profile, their dimensions, and every face
/// they do not explain.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProposeTimelineParams {
    /// The body, by name. Default: the selected body, or the design's only one.
    #[serde(default)]
    pub body: Option<String>,
    /// What to look for. Default: every kind.
    #[serde(default)]
    pub kinds: Option<Vec<TimelineKind>>,
    /// Points on faces of the body, in mm: on coaxial ones, the axis suggested is one they all lie
    /// about; a straight part runs square to those on flat faces and along those on round ones.
    #[serde(default)]
    pub faces: Option<Vec<Point3>>,
    /// The axis to use instead of the one suggested, or the direction a straight part runs in.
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
    /// For a straight part, the dimensions that drive before any others, by `id`: a straight side
    /// beside a rounded corner in place of the whole width or height, which then follows from it
    /// and the radius. Default: the whole sizes, and the straight sides follow.
    #[serde(default)]
    pub drive: Option<Vec<String>>,
}

/// Rebuild an imported body beside the design, as `import.rebuild_timeline` would, and compare the
/// two, without changing the design; then try edits on the result.
#[derive(Clone, Debug, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckTimelineParams {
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
    /// As for `inspect.propose_timeline`.
    #[serde(default)]
    pub drive: Option<Vec<String>>,
    /// Edits to try, each on the result as it is without the others: what every dimension comes to
    /// and which faces move. At most 32.
    #[serde(default)]
    pub trials: Option<Vec<TimelineTrial>>,
}

/// Rebuild an imported body as a dimensioned sketch and a Revolve or an Extrude, after comparing the
/// result with the body: in a new design, or with `here` in a new component of this one. The body
/// stays as it is.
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
    /// Put the sketch and the feature in a new component of this design, beside the body, in one
    /// undo step, instead of in a new design. Not with `path`. Default: false.
    #[serde(default)]
    pub here: Option<bool>,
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
    /// As for `inspect.propose_timeline`.
    #[serde(default)]
    pub drive: Option<Vec<String>>,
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
    /// The profile's whole size along its x.
    Width,
    /// The straight side along x that can drive in place of the whole width.
    WidthStraight,
    /// The profile's whole size along its y.
    Height,
    /// The straight side along y that can drive in place of the whole height.
    HeightStraight,
    /// How far apart the two ends are.
    Depth,
    /// A rounded corner's radius.
    Corner,
    /// A hole's centre from the sketch's y axis.
    HoleX,
    /// A hole's centre from the sketch's x axis.
    HoleY,
    /// A wall's distance from the sketch axis it runs along.
    Wall,
    /// A rounded corner's centre from the sketch's y axis.
    CornerX,
    /// A rounded corner's centre from the sketch's x axis.
    CornerY,
    /// A corner point's distance from the sketch's y axis.
    PointX,
    /// A corner point's distance from the sketch's x axis.
    PointY,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct ProposedDimension {
    /// Its name in `values` and `keep`, and the parameter's in the new design.
    pub id: String,
    pub kind: DimensionKind,
    /// What it is on the body, in mm.
    pub measured: f64,
    /// What it will be, in mm. For one that follows, what it comes to: given once the body has been
    /// rebuilt, by `inspect.check_timeline` and `import.rebuild_timeline`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    /// Whether it is a parameter that holds the sketch. If not, it follows from those that do, and
    /// is a reference dimension.
    pub drives: bool,
    /// The dimension that `drive` can exchange it with.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instead: Option<String>,
    /// Whether it was asked to stay as measured.
    pub kept: bool,
    /// The faces it holds.
    pub faces: Vec<usize>,
    /// Where the edge it holds runs in the section: [radius, distance from the first end face]; for
    /// a straight part, from where to where its side runs in the profile. None for the depth.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edge: Option<[[f64; 2]; 2]>,
    /// For a straight part, where to draw it in the profile.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<[[f64; 2]; 2]>,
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
    /// A plane between the two ends, such as the floor of a blind hole.
    Floor,
    /// A wall that does not run from one end to the other, such as a blind hole's.
    Short,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct UnresolvedFace {
    pub face: usize,
    pub why: UnresolvedWhy,
    /// For an interrupted one, the share of the whole ring that is there; for a short one, of the
    /// wall from end to end.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub covered: Option<f64>,
    /// A point on its edge.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<[f64; 3]>,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct MeshLand {
    /// The diameter or radius it supports, by `id`.
    pub dimension: String,
    /// How many directions from its axis have a corner of the mesh.
    pub directions: usize,
    /// The widest angle without one, in degrees.
    pub largest_gap_deg: f64,
    /// How far the corners are from the fitted cylinder, in mm.
    pub rms_mm: f64,
    pub max_mm: f64,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct MeshCut {
    /// The half-plane's angle about the axis.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub angle_deg: Option<f64>,
    /// For a straight part, how far the cutting plane is from the first end, in mm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at_mm: Option<f64>,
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
    /// The mesh cut by half-planes evenly about the axis, or by planes evenly from end to end.
    pub cuts: Vec<MeshCut>,
    /// Whether every round has corners all along it, none more than 30 degrees from the next.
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
    /// Whether it can be rebuilt: a closed section or profile that explains every face.
    pub ready: bool,
    /// Why it is not ready.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    pub tolerance: f64,
    /// The axes its cylinders suggest, or the directions it can run in, that of the most area first.
    pub axes: Vec<AxisCandidate>,
    /// The axis or direction used.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub axis: Option<AxisCandidate>,
    /// Where the section is drawn: y along the axis from the first end face, x away from it. For a
    /// straight part the first end, with the lower left corner of its profile at the origin; the
    /// part runs along x_dir × y_dir.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plane: Option<SectionPlane>,
    /// The closed section as measured, [radius, distance from the first end face], with the
    /// material on its left. Empty for a straight part.
    pub section: Vec<[f64; 2]>,
    /// A straight part's profile as measured, the outer loop first, then the holes; arcs as points
    /// 15 degrees or less apart.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub profile: Vec<Vec<[f64; 2]>>,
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
    /// Where that is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_at: Option<[f64; 3]>,
    /// At how many points of the two surfaces the distance was measured: between them it is not
    /// known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sampled_points: Option<usize>,
    /// The distance allowed: the tolerance, and for a mesh also how far its flat facets lie inside
    /// the round.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allowed_mm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_volume_mm3: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rebuilt_volume_mm3: Option<f64>,
    /// What came of each of `trials`, where the body could be rebuilt.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub trials: Vec<TriedEdit>,
    pub proposal: ProposedTimeline,
}

/// What came of an edit tried on the result.
#[derive(Clone, Debug, Default, Serialize, JsonSchema)]
pub struct TriedEdit {
    pub set: BTreeMap<String, f64>,
    /// Why it cannot be made; then nothing else is given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    pub dimensions: Vec<TriedDimension>,
    /// The parts of the body that would lie elsewhere. One that only ends elsewhere is not named.
    pub moved: Vec<MovedFaces>,
    /// Those of `keep` that would not stay, by `id`.
    pub broken: Vec<String>,
    /// The section or profile it would have, as closed loops.
    pub profile: Vec<Vec<[f64; 2]>>,
    /// A straight part's first end and the other, along its direction from where the first is now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ends: Option<[f64; 2]>,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct TriedDimension {
    /// The dimension, by `id`.
    pub id: String,
    /// What it is without the edit, in mm.
    pub before: f64,
    /// What it would be, in mm.
    pub after: f64,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct MovedFaces {
    /// Faces of the body.
    pub faces: Vec<usize>,
    /// The dimension that holds them, by `id`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dimension: Option<String>,
    /// Where they are now in the section or profile; empty for an end of a straight part.
    pub line: Vec<[f64; 2]>,
}

/// What `import.rebuild_timeline` returns.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct RebuiltTimeline {
    /// The file the new design was saved to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The rebuilt body.
    pub body: String,
    /// With `here`, the component it was put in, by id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub component: Option<u64>,
    /// The parameters added, one for each dimension that drives.
    pub parameters: Vec<String>,
    pub check: CheckedTimeline,
}
