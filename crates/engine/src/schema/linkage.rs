//! Contracts and reply types for the linkage commands in `cmd/linkage.rs` (#44939): Linkage
//! Layout, Fit Part to Link and Compare Fitted Motion. Whether a sketch, a point, a joint or an
//! occurrence exists, and whether the pins match, stay the handlers' to check.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::component::OccurrenceRef;
use super::joints::JointOriginParam;
use super::motion_trace::{TraceMotionParams, occurrence_schema, point_schema, some_occurrence, some_point};
use super::types::IdOrName;

/// The most links, pins or guides one layout has, and the most points a link groups.
pub const MAX_LINKS: usize = 64;

/// Lay a linkage out from the points of a sketch: a component for each link, a joint for each
/// pin and guide named. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayoutParams {
    /// The sketch whose points are grouped, by id or name. It stays as it is: its ground points
    /// carry the ground pins, so moving them moves the pins.
    #[schemars(schema_with = "sketch_schema")]
    pub sketch: IdOrName,
    /// The points on the ground, by sketch point id (`l1.start`, `p1`, `c1.center`).
    #[serde(default)]
    pub ground: Vec<String>,
    /// The moving links, each a group of points that keeps its shape.
    #[schemars(length(min = 1, max = MAX_LINKS))]
    pub links: Vec<LayoutLink>,
    /// The pins, each at a point two or more of the links (the ground is one) have there. Links
    /// that only touch or cross in the sketch are joined by nothing.
    #[serde(default)]
    pub pins: Vec<LayoutPin>,
    /// The straight guides, each with the point that slides along it.
    #[serde(default)]
    pub guides: Vec<LayoutGuide>,
}

/// One moving link of a layout.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayoutLink {
    /// The link's component is named so. Default: "Link" and its number.
    #[serde(default)]
    pub name: Option<String>,
    /// Two or more sketch points: the first two set the link's length, the others keep their
    /// place on it (a third pin, a point to trace).
    #[schemars(length(min = 2, max = MAX_LINKS))]
    pub points: Vec<String>,
    /// The length between the first two points, as an expression over the design's parameters.
    /// It must be what the sketch has now. Default: that length as a number.
    #[serde(default)]
    pub length: Option<String>,
}

/// A pin: a point id, or one with the links it joins and a name.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum LayoutPin {
    Point(String),
    Named(LayoutPinKeys),
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayoutPinKeys {
    pub point: String,
    /// The two links joined, by name ("ground" is the ground). Default: every link with a point
    /// there, each to the next.
    #[serde(default)]
    pub links: Option<[String; 2]>,
    #[serde(default)]
    pub name: Option<String>,
}

/// A guide: a sketch line that stays with one link, and a point of another that slides on it.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayoutGuide {
    /// The line's id in the sketch.
    pub line: String,
    /// The point that slides, on the line.
    pub point: String,
    /// The link that carries the line. Default: the ground.
    #[serde(default)]
    pub on: Option<String>,
    /// The link that slides. Default: the one with the point, if only one has it.
    #[serde(default)]
    pub link: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
}

/// How `frames` is documented: the keys of a joint origin that place a pin. joint.create's others,
/// which turn or shift the frame, are read too.
struct PinFrame;

impl JsonSchema for PinFrame {
    fn schema_name() -> Cow<'static, str> {
        "PinFrame".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let id = json!({"type": ["number", "string"]});
        let xyz = json!({"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3});
        let named = json!({"anyOf": [xyz, {"type": "string"}]});
        json_schema!({
            "description": "A joint origin, as joint.create takes a side: its name, or an object with where the pin is, in world coordinates (mm): a hole's circle, or a face, edge, point, plane or axis of the part, or a sketch with its point's id. z is the pin's axis.",
            "anyOf": [
                {"type": "string", "minLength": 1},
                {"type": "object", "properties": {
                    "occurrence": id, "path": {"type": "array", "items": {"type": "number"}},
                    "circle": named, "face": named, "edge": xyz, "on": xyz, "corner": xyz,
                    "point": named, "sketch": id, "plane": {"type": "string"}, "axis": {"type": "string"},
                    "z": xyz
                }}
            ]
        })
    }
}

/// Which part takes a link's place, and how.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct FitKeys {
    /// The link to replace, by occurrence id or name: one of a layout, or a part fitted before.
    pub link: OccurrenceRef,
    /// The part, by occurrence id or name. A component's name when it is placed once. Default:
    /// the part the frames are on.
    #[serde(default)]
    pub part: Option<OccurrenceRef>,
    /// The part's pin frames, one for each joint in `joints`' order: joint origins, as joint.create
    /// takes them (a hole's `circle`, a sketch point, a `point` with `z`).
    #[schemars(length(min = 2, max = MAX_LINKS), with = "Vec<PinFrame>")]
    pub frames: Vec<JointOriginParam>,
    /// The link's joints, in the order of `frames`, by id or name. Default: all of them, in the
    /// order they were made.
    #[serde(default)]
    pub joints: Option<Vec<IdOrName>>,
    /// The frames the other way round: the first on the last joint.
    #[serde(default)]
    pub swap: bool,
    /// For each frame, whether its axis is taken the other way. Both: the part is turned over.
    #[serde(default)]
    pub reverse: Vec<bool>,
    /// Fit a part whose pins are another distance apart. Without it such a part is refused.
    #[serde(default)]
    pub accept_length: bool,
    /// Place another instance of the part and fit that one.
    #[serde(default)]
    pub copy: bool,
}

/// Put a part in a link's place: its joints, limits, drive, studies and traces stay and run on the
/// part. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct FitParams {
    #[serde(flatten)]
    pub fit: FitKeys,
    /// Keep the replaced link in the design, joined to nothing. Default: it is deleted.
    #[serde(default)]
    pub keep_link: bool,
}

/// Run one motion with the link and with the part in its place, on copies, and compare the path of
/// a point. The design is not changed.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct CompareParams {
    #[serde(flatten)]
    pub fit: FitKeys,
    /// A kept motion trace, by its sketch's id or name: its point and its motion are compared.
    /// Give this, or `occurrence`, `point` and a motion.
    #[serde(default)]
    pub trace: Option<IdOrName>,
    #[serde(default, deserialize_with = "some_occurrence", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "occurrence_schema")]
    pub occurrence: Option<Value>,
    #[serde(default, deserialize_with = "some_point", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "point_schema")]
    pub point: Option<Value>,
    #[serde(flatten)]
    pub motion: TraceMotionParams,
}

fn sketch_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"description": "The sketch, by id (a number) or name.", "type": ["number", "string"]})
}

/// What `linkage.layout` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LayoutResult {
    pub links: Vec<LaidLink>,
    /// The pins and guides made, in the order given, pins first.
    pub joints: Vec<LaidJoint>,
    /// Points several links have where no pin was asked for: the links move apart there.
    pub not_joined: Vec<NotJoined>,
    /// The linkage's independent inputs where it stands.
    pub inputs: usize,
    /// Joints that take up those inputs one after the other: driving them drives the linkage.
    pub drive: Vec<DriveInput>,
    /// What the layout cannot tell.
    pub note: String,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct LaidLink {
    pub name: String,
    pub component: u64,
    pub occurrence: u64,
    /// The link's own sketch.
    pub sketch: u64,
    /// The parameter of the length between its first two points, and that length in mm.
    pub length_parameter: String,
    pub length_mm: f64,
    /// Its points: the id in the layout sketch, and the one in the link's own.
    pub points: Vec<[String; 2]>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct LaidJoint {
    pub joint: u64,
    pub name: String,
    /// "pin" or "guide".
    pub kind: String,
    /// The links it joins, by name ("ground" for the ground).
    pub links: [String; 2],
    /// The point in the layout sketch.
    pub point: String,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct NotJoined {
    pub point: String,
    pub links: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DriveInput {
    pub joint: u64,
    pub name: String,
    /// Which of the joint's values, as `joint.drive` counts them.
    pub index: usize,
}

/// How a part's pins stand against the link's.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct FitReport {
    /// The link and the part, by name.
    pub link: String,
    pub part: String,
    pub part_occurrence: u64,
    /// The distance between the first two pin axes, on the link and on the part, in mm.
    pub link_spacing_mm: f64,
    pub part_spacing_mm: f64,
    /// The part's spacing less the link's.
    pub difference_mm: f64,
    pub pins: Vec<FittedPin>,
    /// Whether the part fits without `accept_length`.
    pub fits: bool,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct FittedPin {
    pub joint: u64,
    pub name: String,
    /// Where the part's pin comes to and which way its axis points there, in the world.
    pub at: [f64; 3],
    pub axis: [f64; 3],
    /// How far that is from the link's pin, in mm.
    pub off_mm: f64,
    /// The frame's axis is taken the other way (`reverse`).
    pub reversed: bool,
    /// The joint follows the part's hole or point as the part changes; false: it keeps a fixed
    /// place on the part.
    pub follows: bool,
}

/// What `linkage.fit_part` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FitResult {
    #[serde(flatten)]
    pub fit: FitReport,
    /// The link was deleted.
    pub removed_link: bool,
    /// The part was grounded and is now held by the joints alone.
    pub released: bool,
    /// The kept motion traces that follow the part now, by sketch.
    pub traces: Vec<u64>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `linkage.compare` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CompareResult {
    #[serde(flatten)]
    pub fit: FitReport,
    /// The driven value at each sample, "deg" or "mm".
    pub input: DrivenInput,
    /// The point's path with the link, and with the part.
    pub before: ComparedPath,
    pub after: ComparedPath,
    /// The largest distance between the two at the same input, over the samples both reach.
    pub max_displacement_mm: Option<f64>,
    /// The sample it is at.
    pub max_at: Option<usize>,
    /// What neither path tells.
    pub note: String,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct DrivenInput {
    pub joint: u64,
    pub name: String,
    pub index: usize,
    pub unit: String,
    pub values: Vec<f64>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ComparedPath {
    /// The point's world positions, one per sample reached, in mm.
    pub points: Vec<[f64; 3]>,
    /// Where the motion ends early, or `null`.
    pub stop: Option<MotionStop>,
    /// Where the links first come in line on the way, or `null`: the motion can go on in more than
    /// one way from there, and the points past it are one of them.
    pub dead_point: Option<DeadPoint>,
    /// Whether dead points were looked for. False when the motion takes more than pins and guides
    /// in one plane, or a linkage with a condition too many.
    pub dead_points_checked: bool,
}

/// A place where a linkage can go on in more than one way.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DeadPoint {
    /// The first sample at or past it, and the driven value there, as near as it was looked for.
    pub sample: usize,
    pub input: f64,
}

/// The first place a motion cannot go on.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MotionStop {
    /// The first sample not reached, and the driven value asked for there.
    pub sample: usize,
    pub input: f64,
    /// "limit": a joint is at its limit; "loop": a closed loop opens; "contact": two parts touch.
    pub why: String,
    /// The joint at its limit, or the one whose loop opens first.
    pub joint: Option<String>,
    /// The two parts that touch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parts: Option<[String; 2]>,
    /// Every joint's value where the motion stands.
    pub pose: Vec<PoseValue>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PoseValue {
    pub joint: u64,
    pub name: String,
    pub index: usize,
    pub value: f64,
    pub unit: String,
}
