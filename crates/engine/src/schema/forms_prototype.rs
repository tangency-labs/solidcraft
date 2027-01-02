use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use std::borrow::Cow;

/// A Form continuity level, as Match's `order` and Surface's `continuity` take it: the word every
/// other continuity takes, `g0`, `g1` or `g2` (any case), or the number the design keeps, 0, 1 or
/// 2. The design keeps the number, so a design saved either way opens in any version.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Level(pub usize);

impl<'de> Deserialize<'de> for Level {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let level = match Value::deserialize(d)? {
            Value::Number(n) => n.as_u64().and_then(|n| usize::try_from(n).ok()),
            Value::String(word) => solidcraft_kernel::Continuity::parse(&word).map(|g| g.order()),
            _ => None,
        };
        level.map(Level).ok_or_else(|| D::Error::custom("must be a continuity: g0, g1 or g2 (or its number, 0, 1 or 2)"))
    }
}

impl JsonSchema for Level {
    fn schema_name() -> Cow<'static, str> {
        "FormContinuity".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A continuity: `g0`, `g1` or `g2`, or its number (0, 1 or 2).",
            "anyOf": [{"type": "string", "pattern": "^\\s*[gG][0-4]\\s*$"}, {"type": "integer", "minimum": 0}]
        })
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BlendImport {
    pub path: String,
    #[serde(default)]
    pub objects: Vec<String>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BlendExport {
    pub path: String,
    #[serde(default)]
    pub features: Vec<u64>,
    pub name: Option<String>,
    #[serde(default)]
    pub surface: bool,
    pub tolerance: Option<f64>,
    pub operation: Option<String>,
    pub targets: Option<Vec<String>>,
}
#[derive(Serialize, JsonSchema)]
pub struct BlendObject {
    pub name: String,
    pub points: usize,
    pub faces: usize,
    pub levels: usize,
}
#[derive(Serialize, JsonSchema)]
pub struct BlendReply {
    pub path: String,
    pub objects: Vec<BlendObject>,
    pub rejected: Vec<String>,
    pub active: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub surface: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<usize>,
}

/// What a Form makes when it is finished: a solid (its cage must be closed) or a surface body.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ResultKind {
    Solid,
    Surface,
}
impl From<ResultKind> for crate::doc::forms::FormResult {
    fn from(kind: ResultKind) -> Self {
        match kind {
            ResultKind::Solid => Self::Solid,
            ResultKind::Surface => Self::Surface,
        }
    }
}
impl From<crate::doc::forms::FormResult> for ResultKind {
    fn from(result: crate::doc::forms::FormResult) -> Self {
        match result {
            crate::doc::forms::FormResult::Solid => Self::Solid,
            crate::doc::forms::FormResult::Surface => Self::Surface,
        }
    }
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Create {
    /// What Finish makes; omitted, a closed cage makes a solid and an open one a surface.
    pub result: Option<ResultKind>,
    pub dimensions: Option<[f64; 3]>,
    pub segments: Option<[usize; 3]>,
    pub radii: Option<[f64; 2]>,
    pub path: Option<Vec<[f64; 3]>>,
    #[serde(default = "box_kind")]
    pub primitive: String,
    #[serde(default = "size")]
    pub size: f64,
    #[serde(default = "spans")]
    pub spans: usize,
    #[serde(default = "levels")]
    pub levels: usize,
}
fn box_kind() -> String {
    "box".into()
}
fn size() -> f64 {
    40.0
}
fn spans() -> usize {
    2
}
fn levels() -> usize {
    3
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Parameters {
    /// CAD fitting and dimension qualification tolerance, in mm. Defaults to Finish's tolerance.
    pub tolerance: Option<f64>,
    pub dimensions: Option<[f64; 3]>,
    pub segments: Option<[usize; 3]>,
    pub radii: Option<[f64; 2]>,
    pub path: Option<Vec<[f64; 3]>>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Pipe {
    pub sketch: Option<u64>,
    pub curves: Option<Vec<String>>,
    pub body: Option<String>,
    pub edges: Option<Vec<usize>>,
    pub diameter: Option<f64>,
    pub section_density: Option<usize>,
    pub path_samples: Option<usize>,
    pub overrides: Option<Vec<PipeOverride>>,
    /// How the free ends where a path segment starts are finished (soft). Closed loops have no
    /// ends, and an end at a junction joins the other segments.
    pub start: Option<PipeEnd>,
    /// How the free ends where a path segment ends are finished (soft).
    pub end: Option<PipeEnd>,
    #[serde(default)]
    pub regenerate: bool,
}
/// How a free end of a Form Pipe is finished: `soft`, a flat grid whose rim the surface rounds
/// off; `flat`, flat behind a sharp rim; `round`, a half sphere; `point`, a cone one radius long
/// to a creased tip; `open`, no cap, so the Form finishes to a surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PipeEnd {
    Soft,
    Flat,
    Round,
    Point,
    Open,
}
impl From<PipeEnd> for solidcraft_feature_forms::pipe_network::EndShape {
    fn from(end: PipeEnd) -> Self {
        match end {
            PipeEnd::Soft => Self::Soft,
            PipeEnd::Flat => Self::Flat,
            PipeEnd::Round => Self::Round,
            PipeEnd::Point => Self::Point,
            PipeEnd::Open => Self::Open,
        }
    }
}
/// One closed, flat profile of sketch curves or CAD edges, extruded along the normal of its plane.
/// At most 128 curves or edges, which do not cross or touch one another: curved parts that pass
/// within 0.0011 mm of each other may count as touching, a thin tip such as a trailing edge does
/// not. A 3D sketch curve known only as points (as from a mesh body) is refused.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Extrude {
    pub sketch: Option<u64>,
    pub curves: Option<Vec<String>>,
    pub body: Option<String>,
    pub edges: Option<Vec<usize>>,
    /// Distance in mm along the normal of the profile's plane, 0.001..10000 either way (20).
    pub distance: Option<f64>,
    /// Half of the distance to each side of the profile (false).
    pub symmetric: Option<bool>,
    /// Segments around the profile, 3..256 (16). Closed ends raise an odd number by one.
    pub segments: Option<usize>,
    /// Segments along the distance, 1..64 (2). The cage has at most 1875 faces, those of closed
    /// ends included: with open ends, `segments` times `layers`.
    pub layers: Option<usize>,
    /// The change of direction in degrees above which the profile has a sharp corner, 1..180 (30).
    pub corner_angle: Option<f64>,
    /// Close both ends (true).
    pub caps: Option<bool>,
    #[serde(default)]
    pub regenerate: bool,
}
/// One profile of sketch curves or CAD edges, open or closed, turned about an axis in its plane.
/// At most 128 curves or edges in one half-plane beside the axis. The profile may meet the axis
/// at its ends, or along one whole side when it is closed; a curve that lies on the axis is the
/// axis drawn beside the profile and is left out.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Revolve {
    pub sketch: Option<u64>,
    pub curves: Option<Vec<String>>,
    pub body: Option<String>,
    pub edges: Option<Vec<usize>>,
    /// The axis to turn about, as `solid.revolve` takes its own, a construction line of the
    /// sketch included. A profile drawn in a sketch takes an axis in the sketch's plane. A
    /// profile of CAD edges or 3D sketch curves has no such plane: it takes an edge or face, a
    /// construction axis, X, Y, Z, `{sketch, curve}` or `{origin, dir}`. Without an axis, the
    /// open Form keeps the one it has. `{origin, dir}` and the point of `{edge|face}` are read in
    /// the world, as a new feature's geometry is, and kept in the Form's component. The reply's
    /// `pipe` gives the picks of edges and faces in the world, and a stated line in that
    /// component, as the design saves it: in a component placed elsewhere, send no axis to keep
    /// the Form's rather than sending that line back.
    pub axis: Option<super::types::RevolveAxis>,
    /// Degrees, 0.001..360 either way (360). A positive angle turns a profile drawn in a sketch
    /// out of the sketch plane towards the side the sketch's normal points, whichever way the
    /// axis points, as `solid.revolve` does; a profile of CAD edges or 3D sketch curves turns
    /// right-handed about the axis. 360 closes on itself.
    pub angle: Option<f64>,
    /// Half of the angle to each side of the profile (false).
    pub symmetric: Option<bool>,
    /// Segments along the profile, 1..256 (16), and at least 3 for a closed profile and for one
    /// that meets the axis at both ends. Closed ends raise an odd number by one.
    pub segments: Option<usize>,
    /// Segments around the axis, 1..256 (16), and at least 3 for a full turn. A profile that
    /// meets the axis takes the next multiple of 8 for a full turn, and of two for each started
    /// quarter of a partial one. Each segment spans less than a half turn, so a profile off the
    /// axis takes at least 2 from a half turn up. The cage has at most 1875 faces.
    pub around: Option<usize>,
    /// The change of direction in degrees above which the profile has a sharp corner, and above
    /// which a profile that leaves the axis makes a pointed tip, 1..180 (30).
    pub corner_angle: Option<f64>,
    /// Close both ends of a partial turn of a closed profile (true).
    pub caps: Option<bool>,
    #[serde(default)]
    pub regenerate: bool,
}
/// Two to 32 closed, flat sections of sketch curves or CAD edges, one after another, lofted into
/// a Form that passes through each of them. Every section has as many sharp corners as the
/// first, and corners pair with corners; a section without corners starts where it lies nearest
/// to the one before it.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Loft {
    /// The sections in loft order, 2..32. Without them, the open Form keeps the ones it has.
    pub sections: Option<Vec<LoftSection>>,
    /// Segments around every section, 3..256 (16). Closed ends raise an odd number by one.
    pub segments: Option<usize>,
    /// Segments along the loft, 1..64 (16) and at least one between two sections, shared out by
    /// how far apart the sections lie. The cage has at most 1875 faces, those of closed ends
    /// included: with open ends, `segments` times `layers`.
    pub layers: Option<usize>,
    /// The change of direction in degrees above which a section has a sharp corner, 1..180 (30).
    pub corner_angle: Option<f64>,
    /// Close the first and the last section (true).
    pub caps: Option<bool>,
    #[serde(default)]
    pub regenerate: bool,
}
/// One section of a loft: a sketch with optional curves, or a body with optional edges.
#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LoftSection {
    pub sketch: Option<u64>,
    pub curves: Option<Vec<String>>,
    pub body: Option<String>,
    pub edges: Option<Vec<usize>>,
}
/// One profile of sketch curves or CAD edges, open or closed, carried along one path of sketch
/// curves or CAD edges, open or closed, without branches. The profile stays where it is drawn:
/// the path is the motion it makes from the path's start, the end of an open path nearer the
/// profile or the point of a closed path nearest it. Each source takes at most 128 curves or
/// edges.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Sweep {
    pub sketch: Option<u64>,
    pub curves: Option<Vec<String>>,
    pub body: Option<String>,
    pub edges: Option<Vec<usize>>,
    /// The sketch of the path (a 3D sketch too): all its curves, or `path_curves`. Without a
    /// path, the open Form keeps the one it has.
    pub path_sketch: Option<u64>,
    /// The ids of the path's curves, in the profile's sketch when `path_sketch` is left out.
    pub path_curves: Option<Vec<String>>,
    /// The body whose edges are the path: all of them, or `path_edges`.
    pub path_body: Option<String>,
    /// The path's edges by index, of the profile's body when `path_body` is left out.
    pub path_edges: Option<Vec<usize>>,
    /// Segments around the profile, 1..256 (16), and at least 3 for a closed profile. Closed
    /// ends raise an odd number by one.
    pub segments: Option<usize>,
    /// Segments along the path, 1..256 (16), and at least 3 for a closed path. The cage has at
    /// most 1875 faces.
    pub along: Option<usize>,
    /// The change of direction in degrees above which the profile or the path has a sharp
    /// corner, 1..180 (30). A sharp corner of the path is a mitre.
    pub corner_angle: Option<f64>,
    /// Degrees the profile turns about the path from its start to its end, in proportion to the
    /// length travelled, at most 1440 either way (0): right-handed about the direction of travel
    /// when positive. A closed path takes whole turns. Each segment along the path twists the
    /// profile by less than a half turn, so four turns take at least 9 segments along a straight
    /// path; out of one plane the path turns the profile of itself too, which counts with the
    /// twist one way or the other.
    pub twist: Option<f64>,
    /// The size of the profile at the end of the path relative to its start, across the path
    /// and in proportion to the length travelled, 0.01..100 (1). A closed path takes 1.
    pub scale: Option<f64>,
    /// Close both ends of a closed profile on an open path (true).
    pub caps: Option<bool>,
    #[serde(default)]
    pub regenerate: bool,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PipeOverride {
    pub segment: String,
    pub diameter: Option<f64>,
    pub samples: Option<usize>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetVertices {
    pub vertices: Vec<usize>,
    pub positions: Vec<[f64; 3]>,
    #[serde(default = "yes")]
    pub checkpoint: bool,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Transform {
    pub matrix: [[f64; 4]; 4],
    #[serde(default = "yes")]
    pub checkpoint: bool,
}
fn yes() -> bool {
    true
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Quality {
    pub levels: usize,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Isolate {
    pub isolated: bool,
}
#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProjectionTool {
    Flatten,
    Straighten,
}
#[derive(Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProjectionPoints {
    Control,
    #[default]
    Surface,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub tool: ProjectionTool,
    pub vertices: Vec<usize>,
    #[serde(default)]
    pub points: ProjectionPoints,
    pub direction: Option<[f64; 3]>,
    pub origin: Option<[f64; 3]>,
}
/// A line a pulled point moves along: the Form's own normal there, or a fixed world vector.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum PullDirection {
    /// A world direction; the point moves along it either way.
    Vector([f64; 3]),
    /// The Form's normal at the point, averaged over the cage faces around it.
    Along(PullAlong),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PullAlong {
    Normal,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Pull {
    /// The target body, by name.
    pub body: String,
    /// The target's faces (record indices), at least one; all of its faces when omitted.
    pub faces: Option<Vec<usize>>,
    /// Form points to pull, at least one; every point of the Form when omitted.
    pub vertices: Option<Vec<usize>>,
    /// `surface` (the evaluated Form lands on the target) or `control` (cage points do).
    #[serde(default)]
    pub points: ProjectionPoints,
    /// Distance in mm from the target's material; negative goes into it.
    #[serde(default)]
    pub offset: f64,
    /// Move along this line instead of to the nearest point of the target.
    pub direction: Option<PullDirection>,
    /// Points that would land farther than this (mm) from where they are stay put. A raise for
    /// the clearance comes on top of it.
    pub max_distance: Option<f64>,
    /// Keep the offset over the evaluated Form between the pulled points too, not only at them:
    /// pulled points move further out where the surface between them would come nearer.
    #[serde(default = "yes")]
    pub clearance: bool,
}
/// What a Weld within a distance joined: `weld` in the reply of `form.prototype.topology` and
/// `form.prototype.weld`, and of their previews. `points` points became `into` points.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
pub struct WeldReply {
    pub points: usize,
    pub into: usize,
}
/// What a Pull did: `pull` in the reply of `form.prototype.pull` and of its preview.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct PullReply {
    /// The pulled Form points, by id.
    pub vertices: Vec<usize>,
    /// Where each of them is now (mm), in the order of `vertices`.
    pub points: Vec<[f64; 3]>,
    /// How many points were pulled.
    pub pulled: usize,
    /// How many selected points stay where they were.
    pub skipped: usize,
    /// Each point that stays, with the reason.
    pub skipped_points: Vec<PullSkipped>,
    /// The farthest a pulled point went (mm).
    pub largest_move: f64,
    /// The offset asked for (mm).
    pub offset: f64,
    /// The smallest and the largest signed distance of the pulled points from the target's
    /// material now (mm); null where one of them could not be measured.
    pub distance: Option<[f64; 2]>,
    /// How the evaluated Form stands against the target.
    pub clearance: PullClearance,
}
/// A selected point a Pull left where it was.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct PullSkipped {
    pub vertex: usize,
    pub reason: PullSkip,
    /// With `offset_unreachable`: the signed distance from the target's material (mm) where the
    /// point came nearest the offset; left out where its way passes through the target before
    /// it comes to the offset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub distance: Option<f64>,
}
/// Why a selected point was not pulled. `unmeasured`: the target could not be measured there.
/// `no_direction`: the Form has no normal there to pull along. `no_crossing`: the line meets no
/// face of the target. `occluded`: another face of the target lies in front of the picked ones
/// along the line. `out_of_reach`: it would land farther away than `max_distance`.
/// `unclassified`: the kernel could not tell the target's inside from its outside there.
/// `touching`: the line only touches the target. `no_normal`: the target has no normal at the
/// point lying on it. `offset_unreachable`: no place at the offset was found (a gap too narrow,
/// a line along a face, or a way that passes through the target before it comes to the
/// offset: the place found lies behind a thin part of it). `across_sheet`: the place at the offset lies across a surface body, so the point
/// would change sides. `mirror_plane`: the point lies on the Form's mirror plane and stays on
/// it, and its place at the offset is straight off the plane, so the plane lets it go nowhere
/// (a point the plane lets go part of its way is pulled that far, and `distance` tells how far
/// from the target the pulled points are). `locked`: a point of a Form Surface's
/// fixed rim. `frozen`: a frozen point, which edits leave where it is; unfreeze it to pull it.
// (the reasons are told here and not at each one: with them there the schema gives every reason
// as a `const` of its own in a `oneOf`, which the schema tests' `conforms` does not check; a
// plain `enum` it does)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PullSkip {
    Unmeasured,
    NoDirection,
    NoCrossing,
    Occluded,
    OutOfReach,
    Unclassified,
    Touching,
    NoNormal,
    OffsetUnreachable,
    AcrossSheet,
    MirrorPlane,
    Locked,
    Frozen,
}
/// How the evaluated Form stands against the target after a Pull.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum PullClearance {
    Measured(Box<PullMeasured>),
    NotMeasured(PullNotMeasured),
}
/// The part of the Form the pull moves, judged over its whole evaluated surface.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct PullMeasured {
    #[serde(flatten)]
    pub standing: PullStanding,
    /// The offset asked for (mm).
    pub offset: f64,
    /// How much of the offset (mm) may be missing for `kept`.
    pub tolerance: f64,
    /// How often the raise search looked at the whole part.
    pub rounds: usize,
    /// How many pulled points were raised beyond their offset.
    pub raised: usize,
    /// The largest of those raises (mm); 0 with none.
    pub largest_raise: f64,
    /// The work spent, of the kernel's limit for one pull.
    pub looks: usize,
    /// The rest of the Form, judged the same way; null where the pull moves all of it.
    pub rest: Option<PullStanding>,
    /// Raises that were tried and not kept: with them the offset was still measured to be
    /// missed, or one of them would have passed through a surface body (then `minimum` is null).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tried: Option<PullTried>,
}
/// A Form whose surface between the points is not measured: one with refinement, Match or a
/// Form Surface.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct PullNotMeasured {
    pub verdict: PullVerdict,
    pub reached: bool,
    pub reason: PullReason,
    /// The offset asked for (mm).
    pub offset: f64,
}
/// How a part of the Form stands against the target.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct PullStanding {
    pub verdict: PullVerdict,
    /// True only where the offset is proved for every point of the part (`kept`).
    pub reached: bool,
    /// The smallest signed distance from the target's material measured on the part (mm).
    pub minimum: Option<f64>,
    /// Where that was measured (mm).
    pub at: Option<[f64; 3]>,
    /// Why the verdict is `unproven` or `not_measured`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<PullReason>,
}
/// `kept` is proved for the whole part, `broken` is measured at `at`; `unproven` is neither;
/// `not_measured` where there is nothing to prove against.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PullVerdict {
    Kept,
    Broken,
    Unproven,
    NotMeasured,
}
/// Why a verdict is `unproven` or `not_measured`. `work_limit`: the kernel's work limit for one
/// pull was reached. `target_surface`: a face of the target has a surface the proof does not
/// bound, or no boundary (a whole sphere or torus without a loop). `target_tolerance`: the target's own tolerance is too coarse for the offset's
/// tolerance. `side`: the side of the target's material could not be decided at a place.
/// `sheet`: a surface body without an offset, which has no side to keep to. `failed`: the kernel
/// failed on the Form or the target. `form_kind`: the Form has refinement, Match or is a Form
/// Surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PullReason {
    WorkLimit,
    TargetSurface,
    TargetTolerance,
    Side,
    Sheet,
    Failed,
    FormKind,
}
/// Raises a Pull tried and did not keep.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct PullTried {
    /// The smallest distance measured with them (mm); null where they were not made, because
    /// one of them would have passed through a surface body.
    pub minimum: Option<f64>,
    /// The largest of them (mm).
    pub largest_raise: f64,
}
#[derive(Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SmoothMode {
    /// Toward the average of the neighbours along the cage edges.
    #[default]
    Smooth,
    /// Only the part of that step along the cage.
    EvenOut,
}
fn one() -> usize {
    1
}
fn control_points() -> ProjectionPoints {
    ProjectionPoints::Control
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Smooth {
    /// The points to move; every point when empty.
    #[serde(default)]
    pub vertices: Vec<usize>,
    /// One weight from 0 to 1 for each of `vertices`, which scales `strength` for that point.
    pub weights: Option<Vec<f64>>,
    #[serde(default)]
    pub mode: SmoothMode,
    /// The part of each step a point takes, above 0 and at most 1.
    #[serde(default = "half")]
    pub strength: f64,
    /// 1 to 100.
    #[serde(default = "one")]
    #[schemars(range(min = 1, max = 100))]
    pub iterations: usize,
    /// Control points unless `surface` is given.
    #[serde(default = "control_points")]
    pub points: ProjectionPoints,
}
#[derive(Clone, Copy, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SlidePath {
    /// Along the curve through the point, the next point and the point on the other side.
    #[default]
    Curved,
    /// Along the straight edge to the next point.
    Straight,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SlideEdge {
    /// The edges to slide: one path or one closed loop of cage edges.
    pub edges: Vec<[usize; 2]>,
    /// The share of each point's way to the next point, above -1 and below 1 and not 0. Positive
    /// slides toward the face that has the first edge in the direction it is given, negative
    /// toward the face on the other side. Give this or `distance`.
    pub fraction: Option<f64>,
    /// How far each point moves, in mm in a straight line, with the sign of `fraction`: at most
    /// 0.999999 of the shortest edge the points slide along.
    pub distance: Option<f64>,
    /// `curved` (each point follows the curve through the point behind it, itself and the next
    /// point; the default) or `straight` (each point follows its cage edge).
    #[serde(default)]
    pub path: SlidePath,
    /// `surface` (the points on the evaluated Form slide, and their control points are solved
    /// for) or `control` (the cage points slide).
    #[serde(default)]
    pub points: ProjectionPoints,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Interpolate {
    /// The points the surface is to pass through, where they are now; every point when empty.
    #[serde(default)]
    pub vertices: Vec<usize>,
}
/// What an Interpolate did: `interpolate` in the reply of `form.prototype.interpolate` and of its
/// preview.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct InterpolateReply {
    /// How many points the surface now passes through: the given ones and their symmetry
    /// partners, without the frozen ones.
    pub points: usize,
    /// How many of the given points and their partners are frozen: they stay where they were, and
    /// the surface is not solved for them.
    pub held: usize,
    /// How many control points moved.
    pub moved: usize,
    /// The farthest a control point went (mm).
    pub largest_move: f64,
    /// How far the surface was from the worst of the points before (mm).
    pub before: f64,
    /// The largest distance left between the surface and one of the points (mm), at most 1e-6.
    pub deviation: f64,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditCurve {
    /// The chain: edges of the Form as [a, b] point IDs that join end to end, in any order. An
    /// open chain or a closed one (a ring).
    pub edges: Vec<[usize; 2]>,
    /// How many handles the curve has: 2 to 16 on an open chain, 3 to 16 on a closed one, and at
    /// most as many as the chain has points. Omitted: the count of `positions`, else 5 on an
    /// open chain and 6 on a closed one, or the chain's points when it has fewer. On a chain
    /// that is its own image under the Form's symmetry: an even count where no point stays in
    /// place, a multiple of the sectors on a ring around the axis; omitted, the nearest count
    /// that has such places.
    pub handles: Option<usize>,
    /// Where the handles are (mm), one for each, in the chain's order as the reply's
    /// `edit_curve.handles` gives them. Omitted: the handles that bring the curve nearest the
    /// chain as it is.
    pub positions: Option<Vec<[f64; 3]>>,
    /// `surface` (the curve carries points of the evaluated Form) or `control` (cage points).
    #[serde(default)]
    pub points: ProjectionPoints,
    /// Put the points onto the curve, each at its place along the chain, which evens the chain
    /// out. Omitted or false: each point keeps its offset from the curve and moves by as much
    /// as the curve has moved at its place since it was fitted, so the fitted curve moves
    /// nothing.
    #[serde(default)]
    pub on_curve: bool,
}
/// The curve of Edit by Curve: `edit_curve` in the reply of `form.prototype.edit_curve` and of
/// its preview.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct EditCurveReply {
    /// The chain's points in order, by ID.
    pub vertices: Vec<usize>,
    /// The chain goes on from its last point to its first.
    pub closed: bool,
    /// The handles the curve passes through (mm), in the chain's order.
    pub handles: Vec<[f64; 3]>,
    /// For each handle, the index in `vertices` of the point whose place along the chain it has.
    pub stations: Vec<usize>,
    /// The curve as a polyline (mm), from the first handle; a closed curve ends where it begins.
    pub curve: Vec<[f64; 3]>,
    /// Points of the chain that the curve does not move: frozen points and the fixed rim of a
    /// Form Surface. A frozen point keeps its control point, as in every edit; the surface there
    /// still follows the points moved beside it, with `points: surface` too.
    pub held: Vec<usize>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Symmetry {
    pub axis: Option<usize>,
}
/// Points to freeze or unfreeze: given points, both ends of the given edges and the corners of
/// the given logical faces, or with `all` every point.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Freeze {
    #[serde(default)]
    pub vertices: Vec<usize>,
    #[serde(default)]
    pub edges: Vec<[usize; 2]>,
    #[serde(default)]
    pub faces: Vec<usize>,
    /// True freezes the points, false unfreezes them.
    #[serde(default = "yes")]
    pub freeze: bool,
    /// Every point instead of the given ones; with `freeze: false` this unfreezes all.
    #[serde(default)]
    pub all: bool,
}
/// Which side of the mirror plane keeps its shape.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MirrorKeep {
    /// The side the plane normal points to.
    #[default]
    Positive,
    /// The side opposite the plane normal.
    Negative,
    /// Both sides meet halfway.
    Average,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MakeSymmetric {
    /// One of the Form's own mirror planes: 0 (YZ), 1 (XZ), 2 (XY). Give this or `plane`.
    pub axis: Option<usize>,
    /// Any other plane: an origin plane, a construction plane, {origin?, normal} or a picked
    /// planar face {face, body?, index?}.
    pub plane: Option<super::types::PlaneOrFace>,
    #[serde(default)]
    pub keep: MirrorKeep,
    /// In mm (0.01): the report counts differences larger than this. It changes nothing else.
    pub tolerance: Option<f64>,
}
/// What Make Circular keeps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CircularKeep {
    /// Each group of turned copies meets at its mean.
    #[default]
    Average,
    /// The sector centred on `sector_point` keeps its shape and is copied around.
    Sector,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MakeCircular {
    /// One of the Form's own axes through its origin: 0 (X), 1 (Y), 2 (Z). Give this or `line`.
    pub axis: Option<usize>,
    /// Any other axis: X, Y or Z of the active component, a construction axis by name,
    /// {origin?, dir} in design coordinates, or a straight or circular edge or round face picked
    /// on a body.
    pub line: Option<super::types::AxisLine>,
    /// Number of equal sectors around the axis, 2..64.
    #[schemars(range(min = 2, max = 64))]
    pub sectors: usize,
    #[serde(default)]
    pub keep: CircularKeep,
    /// A Form point (control id) off the axis whose sector is kept; required with keep `sector`.
    pub sector_point: Option<usize>,
    /// In mm (0.01): the report counts differences larger than this. It changes nothing else.
    pub tolerance: Option<f64>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Empty {}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Commit {
    pub name: Option<String>,
    pub operation: Option<String>,
    /// `true` makes the Form in its own component; `false` takes an edited Form out of the
    /// component it started.
    pub new_component: Option<bool>,
    /// The name of the component `new_component` makes.
    pub component_name: Option<String>,
    #[serde(default)]
    pub targets: Vec<String>,
    pub tolerance: Option<f64>,
}
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FinishOptions {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tolerance: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation: Option<String>,
    /// What Finish makes. Kept on the Form itself, not among the staged options.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<ResultKind>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Edit {
    pub feature: u64,
}
#[derive(Serialize, JsonSchema)]
pub struct RepairReply {
    pub feature: u64,
    pub error: String,
    pub form: serde_json::Value,
}
/// An explicit logical chart correspondence, never inferred during repair.
#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SurfaceMapping {
    pub swap: bool,
    pub reverse_u: bool,
    pub reverse_v: bool,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Topology {
    pub tool: String,
    #[serde(default)]
    pub faces: Vec<usize>,
    #[serde(default)]
    pub vertices: Vec<usize>,
    #[serde(default)]
    pub edges: Vec<[usize; 2]>,
    #[serde(default)]
    pub displacement: [f64; 3],
    #[serde(default)]
    pub distance: f64,
    #[serde(default = "yes")]
    pub sharp: bool,
    #[serde(default)]
    pub fill_mode: FillMode,
    /// CAD fit tolerance in millimetres for refined Fill, Erase and Fill or cap removal.
    pub tolerance: Option<f64>,
    /// Bridge: rows of faces across the gap, 1 to 64. Each row after the first adds a ring of
    /// points between the two openings.
    #[serde(default = "one")]
    pub segments: usize,
    /// Bridge: turns the pairing of the two openings' points by this many points, negative the
    /// other way. 0 pairs the nearest points.
    #[serde(default)]
    pub offset: i64,
    /// Bridge with several segments: how far the rings follow the direction of the faces at both
    /// openings, from 0 (straight lines between the openings) to 1 (the default).
    #[serde(default = "full_blend")]
    pub blend: f64,
    /// Bridge: join only the picked rim `edges`, two separate runs on one opening or on two,
    /// instead of the two whole openings they lie on.
    #[serde(default)]
    pub picked: bool,
    /// Weld within a distance, in mm: every two points on open rims at most this far apart join
    /// (only the picked `vertices` when there are any), instead of the picked points into one.
    pub within: Option<f64>,
    /// Inset faces: the width of the border, as a share of the cage edges it goes along, above 0.
    /// Give this or `distance` in mm.
    pub fraction: Option<f64>,
    /// Inset faces: a border for each face on its own, instead of one around neighbouring faces.
    #[serde(default)]
    pub each: bool,
}
fn full_blend() -> f64 {
    1.0
}
#[derive(Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FillMode {
    #[default]
    Automatic,
    Single,
    Minimal,
    ReducedStar,
    NewCap,
}
#[derive(Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum InsertLoop {
    Edge(InsertLoopEdge),
    Face(InsertLoopFace),
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InsertLoopEdge {
    pub edge: [usize; 2],
    #[serde(default = "half")]
    pub fraction: f64,
    pub tolerance: Option<f64>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InsertLoopFace {
    pub face: usize,
    pub axis: usize,
    pub tolerance: Option<f64>,
}
fn half() -> f64 {
    0.5
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToolPreview {
    pub extrude: Option<Extrude>,
    pub revolve: Option<Revolve>,
    pub loft: Option<Loft>,
    pub sweep: Option<Sweep>,
    pub pipe: Option<Pipe>,
    pub surface: Option<Surface>,
    pub matching: Option<Match>,
    pub topology: Option<Topology>,
    pub project: Option<Project>,
    pub pull: Option<Pull>,
    pub smooth: Option<Smooth>,
    pub slide_edge: Option<SlideEdge>,
    pub interpolate: Option<Interpolate>,
    pub edit_curve: Option<EditCurve>,
    pub make_symmetric: Option<MakeSymmetric>,
    pub make_circular: Option<MakeCircular>,
    pub unweld: Option<Unweld>,
    pub weld: Option<Weld>,
    pub merge_edge: Option<MergeEdge>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Surface {
    /// Required only for retained-source repair; preserves the existing guide counts and sculpt offsets.
    pub reattach: Option<SurfaceMapping>,
    pub partition: Option<bool>,
    pub body: String,
    pub face: usize,
    #[serde(default = "two")]
    pub segments: [usize; 2],
    #[serde(default)]
    pub continuity: Level,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Match {
    #[serde(default)]
    pub adjacent_faces: bool,
    #[serde(default)]
    pub wire_from_face: bool,
    pub body: String,
    pub face: Option<usize>,
    pub edges: Option<Vec<usize>>,
    pub edge: [usize; 2],
    #[serde(default)]
    pub order: Level,
    pub position_mm: Option<f64>,
    pub tangent_deg: Option<f64>,
    pub curvature_relative: Option<f64>,
    pub tolerance: Option<f64>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Unweld {
    pub edges: Vec<[usize; 2]>,
    #[serde(default = "yes")]
    pub separate: bool,
    pub name: Option<String>,
}
#[derive(Clone, Copy, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum FormObject {
    Draft { part: u64 },
    Feature { feature: u64 },
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Weld {
    pub other: FormObject,
    /// A free edge of the opening on this Form and one on the other: the two equal openings join.
    pub first_edge: Option<[usize; 2]>,
    pub second_edge: Option<[usize; 2]>,
    /// Instead of the openings, a distance in mm: every rim point of the other Form at most this
    /// far from a rim point of this one joins it.
    pub within: Option<f64>,
}
/// Where the points of two merged rims go.
#[derive(Clone, Copy, Default, PartialEq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MergeKeep {
    /// Halfway between the two rims.
    #[default]
    Middle,
    /// Onto the first rim.
    First,
    /// Onto the second rim.
    Second,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MergeEdge {
    /// The open edges of the first rim, each by its two points: a whole opening or a stretch of one.
    pub first: Vec<[usize; 2]>,
    /// The open edges of the second rim, as many as `first` has. With `other` they are edges of
    /// that Form, and without them the nearest stretch of its openings is taken.
    pub second: Option<Vec<[usize; 2]>>,
    /// Another Form whose rim is merged; all of it becomes part of this Form.
    pub other: Option<FormObject>,
    #[serde(default)]
    pub keep: MergeKeep,
}
/// What a Merge Edge did: `merge_edge` in the reply of `form.prototype.merge_edge` and of its preview.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
pub struct MergeEdgeReply {
    /// How many pairs of points became one point, those of the symmetry copies included.
    pub merged: usize,
    /// The largest distance between the two points of a pair before (mm).
    pub gap: f64,
    /// Whether the piece of the second rim was turned over to face the same way as the first.
    pub flipped: bool,
    /// The second rim as it was merged, given or found; with `other`, in that Form's point numbers.
    pub second: Vec<[usize; 2]>,
    /// How many times the pair of rims was merged: 1, or once per distinct copy of the pair of rims with symmetry on.
    pub copies: usize,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RefinedWeld {
    pub features: [u64; 2],
    pub edges: Option<[[usize; 2]; 2]>,
    pub name: Option<String>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveRefinedWeld {
    pub feature: u64,
}
#[derive(Serialize, JsonSchema)]
pub struct RemovedRefinedWeld {
    pub feature: u64,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Refine {
    pub faces: Vec<usize>,
    #[serde(default = "two")]
    pub counts: [usize; 2],
}
fn two() -> [usize; 2] {
    [2, 2]
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InsertEdge {
    pub face: usize,
    #[serde(default)]
    pub axis: usize,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EdgePoint {
    pub edge: [usize; 2],
    pub fraction: f64,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InsertPoints {
    pub points: Vec<EdgePoint>,
    /// Fitted CAD tolerance in mm; omitted uses the active/saved Finish setting.
    #[serde(default)]
    pub tolerance: Option<f64>,
}
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExtrudeDrag {
    #[serde(default)]
    pub faces: Vec<usize>,
    #[serde(default)]
    pub edges: Vec<[usize; 2]>,
    pub displacement: [f64; 3],
    /// Target the original evaluated surface plus displacement instead of raw cap controls.
    #[serde(default)]
    pub surface: bool,
    #[serde(default = "yes")]
    pub checkpoint: bool,
}
#[derive(Serialize, JsonSchema)]
pub struct Reply {
    /// Only the active Form is shown while sculpting.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub isolated: Option<bool>,
    /// Retained authoring data whose external support needs explicit reattachment (null when
    /// there is none).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repair: Option<String>,
    /// Logical seam edges created by base cage Insert Loop.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loop_seams: Option<Vec<[usize; 2]>>,
    /// Where the edges turned by Spin Edge went, in the order they were given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spun_edges: Option<Vec<[usize; 2]>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finish_options: Option<FinishOptions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub imported: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pipe_segments: Option<Vec<serde_json::Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pipe: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matching: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub match_report: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parts: Option<Vec<serde_json::Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub consumed_features: Option<Vec<u64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub placement: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_preview: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hierarchy: Option<serde_json::Value>,
    /// The Form's own mirror plane through its origin (0 YZ, 1 XZ, 2 XY); null with symmetry off,
    /// but also with circular symmetry and a mirror about another plane, an offset one included.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symmetry: Option<usize>,
    /// The mirror plane whenever the Form is mirrored (not with circular symmetry): {origin,
    /// normal} in mm in the editor's frame.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symmetry_plane: Option<serde_json::Value>,
    /// true when this Weld or Unweld, or its preview, turned symmetry off because the result can't
    /// keep it; absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symmetry_off: Option<bool>,
    /// Frozen points: logical point IDs that edits leave where they are.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frozen: Option<Vec<usize>>,
    /// What Finish makes, solid or surface; null for a Form saved before the choice (a closed
    /// cage makes a solid, an open one a surface).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Option<ResultKind>>,
    /// What Make Symmetric did: groups (mirrored pairs), fixed (points on the plane), moved,
    /// largest_move, mismatched, deviation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub make_symmetric: Option<serde_json::Value>,
    /// The axis of circular symmetry: {origin, dir, sectors}, origin and dir in the editor's frame
    /// (mm); absent with a mirror or symmetry off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symmetry_axis: Option<serde_json::Value>,
    /// What Make Circular did: groups (of one point per sector), fixed (points on the axis), moved,
    /// largest_move, mismatched, deviation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub make_circular: Option<serde_json::Value>,
    /// What Merge Edge did, in its own reply and in its preview's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub merge_edge: Option<MergeEdgeReply>,
    /// What Pull did, in its own reply and in its preview's: the points it moved and left, and
    /// whether the evaluated Form keeps the offset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pull: Option<PullReply>,
    /// What a Weld within a distance joined, in its own reply and in its preview's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weld: Option<WeldReply>,
    /// What Interpolate did, in its own reply and in its preview's: how many points the surface
    /// now passes through, how far they moved and what is left.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interpolate: Option<InterpolateReply>,
    /// The curve of Edit by Curve, in its own reply and in its preview's: its handles, the
    /// chain's points in order and the curve to draw.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edit_curve: Option<EditCurveReply>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edge_creases: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vertex_creases: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parameters: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub editing_feature: Option<u64>,
    pub active: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub points: Option<Vec<[f64; 3]>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub faces: Option<Vec<Vec<usize>>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub levels: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub triangles: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub undo: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub redo: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Validate {
    pub tolerance: Option<f64>,
}
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Passed,
    Failed,
    NotSupported,
    NotRun,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct CheckResult {
    pub status: CheckStatus,
    pub message: Option<String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FitBasis {
    SubdivisionSamples,
    BoundaryAndGuideSamples,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct SampledFit {
    pub sampled_deviation_mm: f64,
    pub basis: FitBasis,
    pub patches: usize,
    pub subdivision_level: Option<usize>,
}
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckedShape {
    Solid,
    Surface,
}
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckStage {
    Source,
    Fitting,
    Complete,
}
/// Which kind of seam between two fitted patches. A star point is a cage point where other than
/// four edges meet (more than three on an open boundary).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SeamKind {
    /// Neither patch touches a star point.
    Regular,
    /// A patch of it touches a star point, but the seam does not end at one.
    BesideStarPoint,
    /// The seam ends at a star point.
    EndingAtStarPoint,
    /// Between two cage faces whose shared edges are all creased: sharp by design, never flagged.
    Crease,
}
/// One kind of seam: how many there are and how smoothly the patches meet across them.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct SeamRow {
    pub kind: SeamKind,
    /// Seams of this kind that measured.
    pub seams: usize,
    /// G1: the largest angle between the two patches' normals across these seams, degrees.
    pub max_normal_angle_deg: f64,
    /// G2: the largest jump of the curvature across them, 1/mm.
    pub max_curvature_jump_per_mm: f64,
    /// Seams past either threshold of [`SeamContinuity`].
    pub over_threshold: usize,
    /// Seams of this kind of which no station measured.
    pub unmeasured: usize,
}
/// How smoothly the fitted patches meet, measured by the kernel along every seam between two of
/// them at `stations` even steps, the ends included.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct SeamContinuity {
    pub stations: usize,
    /// A seam whose normal angle passes this is flagged, degrees.
    pub angle_threshold_deg: f64,
    /// A seam whose curvature jump passes this is flagged, 1/mm.
    pub curvature_threshold_per_mm: f64,
    /// One row per kind of seam the Form has.
    pub kinds: Vec<SeamRow>,
    /// Why the seams were not measured; then `kinds` is empty.
    pub message: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct ValidationReply {
    pub tolerance_mm: f64,
    /// The active Form before any Finish boolean; staged Forms are outside this report.
    pub staged_forms_not_checked: usize,
    pub stage: CheckStage,
    pub shape: Option<CheckedShape>,
    pub fit: Option<SampledFit>,
    pub conversion: CheckResult,
    pub record: CheckResult,
    pub smlib: CheckResult,
    /// The fitted patches' seams; `None` until the fit converted.
    #[serde(default)]
    pub seams: Option<SeamContinuity>,
}
/// A star point of the cage check: a Form point where, in the cage the subdivision runs on, other
/// than four edges meet, or more than three on an open rim.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct CageStarPoint {
    /// The logical point ID.
    pub vertex: usize,
    /// How many cage edges meet there.
    pub valence: usize,
    /// Whether it lies on an open rim.
    pub rim: bool,
}
/// A cage face with other than four sides.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct CageNGon {
    /// The logical face ID.
    pub face: usize,
    pub sides: usize,
}
/// Where the active Form's cage is irregular, each list sorted by ID, for the whole Form (both
/// sides of a mirror). Read-only.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct CageCheckReply {
    pub star_points: Vec<CageStarPoint>,
    /// Cage faces with other than four sides; a refined Form has none.
    pub n_gons: Vec<CageNGon>,
    /// Logical points on the side of a face where an edge of a finer neighbour ends; only
    /// refined Forms have them.
    pub t_points: Vec<usize>,
    /// Logical edges of one face, each as its two points, the smaller first.
    pub free_edges: Vec<[usize; 2]>,
    /// How many separate open rims the free edges make.
    pub open_rims: usize,
}
