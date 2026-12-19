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

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Create {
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
    #[serde(default)]
    pub regenerate: bool,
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
    /// open Form keeps the one it has.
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
    /// meets the axis takes the next multiple of 8 for a full turn, and of two for each quarter
    /// of a partial one. The cage has at most 1875 faces.
    pub around: Option<usize>,
    /// The change of direction in degrees above which the profile has a sharp corner, and above
    /// which a profile that leaves the axis makes a pointed tip, 1..180 (30).
    pub corner_angle: Option<f64>,
    /// Close both ends of a partial turn of a closed profile (true).
    pub caps: Option<bool>,
    #[serde(default)]
    pub regenerate: bool,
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
    /// when positive. A closed path takes whole turns.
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
    pub iterations: usize,
    /// Control points unless `surface` is given.
    #[serde(default = "control_points")]
    pub points: ProjectionPoints,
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
    pub sweep: Option<Sweep>,
    pub pipe: Option<Pipe>,
    pub surface: Option<Surface>,
    pub matching: Option<Match>,
    pub topology: Option<Topology>,
    pub project: Option<Project>,
    pub smooth: Option<Smooth>,
    pub make_symmetric: Option<MakeSymmetric>,
    pub unweld: Option<Unweld>,
    pub weld: Option<Weld>,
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
    pub first_edge: [usize; 2],
    pub second_edge: [usize; 2],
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
    /// but also with a mirror about another plane, an offset one included.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symmetry: Option<usize>,
    /// The mirror plane whenever the Form is mirrored: {origin, normal} in mm in the editor's
    /// frame.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symmetry_plane: Option<serde_json::Value>,
    /// Frozen points: logical point IDs that edits leave where they are.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frozen: Option<Vec<usize>>,
    /// What Make Symmetric did: groups (mirrored pairs), fixed (points on the plane), moved,
    /// largest_move, mismatched, deviation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub make_symmetric: Option<serde_json::Value>,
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
