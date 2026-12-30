//! Contract and reply types for `inspect.hole_access` in `cmd/hole_access.rs` (#44143).

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::types::{Direction3, IdOrName, Point3, StringList};
use crate::params;

/// Largest length and diameter taken, in mm.
pub const MAX_SIZE: f64 = 10_000.0;
/// Most sections a holder has.
pub const MAX_HOLDER_SECTIONS: usize = 32;
/// Most steps `sequence` has.
pub const MAX_STEPS: usize = 200;
/// How far from the axis the free space is measured without `max_radius`, in mm.
pub const DEFAULT_MAX_RADIUS: f64 = 50.0;

fn positive(v: &Value) -> Option<f64> {
    v.as_f64().and_then(params::finite).filter(|x| *x > 0.0 && *x <= MAX_SIZE)
}

/// A length in mm above 0 and at most [`MAX_SIZE`]; the second form takes it as optional.
macro_rules! positive_mm {
    ($read:ident, $key:literal) => {
        fn $read<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
            positive(&Value::deserialize(d)?)
                .ok_or_else(|| D::Error::custom(format!("`{}` must be a length in mm above 0 and at most {}", $key, MAX_SIZE)))
        }
    };
    ($read:ident, $key:literal, optional) => {
        fn $read<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
            match Value::deserialize(d)? {
                Value::Null => Ok(None),
                v => positive(&v)
                    .map(Some)
                    .ok_or_else(|| D::Error::custom(format!("`{}` must be a length in mm above 0 and at most {}", $key, MAX_SIZE))),
            }
        }
    };
}

positive_mm!(diameter, "diameter");
positive_mm!(length, "length");
positive_mm!(stickout, "stickout");
positive_mm!(cutter_diameter, "diameter", optional);
positive_mm!(shank_diameter, "shank_diameter", optional);
positive_mm!(approach, "approach", optional);
positive_mm!(depth, "depth", optional);
positive_mm!(max_radius, "max_radius", optional);

fn mm_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": "number", "exclusiveMinimum": 0, "maximum": MAX_SIZE})
}

fn optional_mm_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["number", "null"], "exclusiveMinimum": 0, "maximum": MAX_SIZE})
}

fn point_angle<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        v => v
            .as_f64()
            .filter(|x| *x >= 10.0 && *x < 180.0)
            .map(Some)
            .ok_or_else(|| D::Error::custom("`point_angle_deg` must be an angle in degrees from 10 to below 180")),
    }
}

fn point_angle_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["number", "null"], "minimum": 10, "exclusiveMaximum": 180})
}

fn holder<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<HolderSection>, D::Error> {
    let sections = Option::<Vec<HolderSection>>::deserialize(d)?.unwrap_or_default();
    if sections.len() > MAX_HOLDER_SECTIONS {
        return Err(D::Error::custom(format!("`holder` must have at most {MAX_HOLDER_SECTIONS} sections")));
    }
    Ok(sections)
}

fn holder_schema(g: &mut SchemaGenerator) -> Schema {
    let section = g.subschema_for::<HolderSection>();
    json_schema!({"type": ["array", "null"], "items": section, "maxItems": MAX_HOLDER_SECTIONS})
}

fn sequence<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<StringList>, D::Error> {
    let steps = Option::<Vec<StringList>>::deserialize(d)?.unwrap_or_default();
    if steps.len() > MAX_STEPS {
        return Err(D::Error::custom(format!("`sequence` must have at most {MAX_STEPS} steps")));
    }
    Ok(steps)
}

fn sequence_schema(g: &mut SchemaGenerator) -> Schema {
    let step = g.subschema_for::<StringList>();
    json_schema!({"type": ["array", "null"], "items": step, "maxItems": MAX_STEPS})
}

/// `inspect.hole_access`: whether a hole can be drilled with the parts about it in place.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct HoleAccessParams {
    /// The feature that makes the hole. Give this, `at` or both.
    #[serde(default)]
    pub feature: Option<IdOrName>,
    /// A point on the hole (its rim, its wall or its axis): says which hole of a feature that
    /// makes several, or names a hole of a linked or imported part, whose features are not in
    /// this design.
    #[serde(default)]
    pub at: Option<Point3>,
    /// The way out of the work towards the spindle in this setup, in world coordinates. It must
    /// run along the hole's axis. Default: out of the hole's entry.
    #[serde(default)]
    pub setup: Option<Direction3>,
    /// The bodies (or occurrences) to drill. Default: every body the feature drills on this axis.
    /// A body the feature drills but this leaves out stands in the tool's way undrilled.
    #[serde(default)]
    pub targets: Option<StringList>,
    /// The bodies and occurrences in place at this step, besides the targets. Default: all of
    /// the design's, hidden ones too. Not with `not_installed`.
    #[serde(default)]
    pub installed: Option<StringList>,
    /// The bodies and occurrences not in place yet at this step: they are left out, which hiding
    /// one does not do.
    #[serde(default)]
    pub not_installed: Option<StringList>,
    /// The order parts are installed in: each step a body, an occurrence or a list of them. The
    /// reply says for each step whether the hole can still be drilled after it. What no step
    /// names is in place from the start.
    #[serde(default, deserialize_with = "sequence")]
    #[schemars(schema_with = "sequence_schema")]
    pub sequence: Vec<StringList>,
    /// The tool, by its sizes. Without a tool the reply gives the free space about the axis.
    #[serde(default)]
    pub tool: Option<ToolParam>,
    /// The tool, as bodies of this design standing where it is at its deepest. Not with `tool`.
    #[serde(default)]
    pub tool_bodies: Option<ToolBodiesParam>,
    /// How deep the tool's tip goes from where the hole starts, in mm. Default: the floor of a
    /// blind hole; through a through hole, until the full diameter is out. Not with `tool_bodies`.
    #[serde(default, deserialize_with = "depth")]
    #[schemars(schema_with = "optional_mm_schema")]
    pub depth: Option<f64>,
    /// How far above where the hole starts the tip comes from, in mm, and how far up the free
    /// space is measured. Default: from above everything in place.
    #[serde(default, deserialize_with = "approach")]
    #[schemars(schema_with = "optional_mm_schema")]
    pub approach: Option<f64>,
    /// How far from the axis the free space is measured without a tool, in mm (default 50).
    #[serde(default, deserialize_with = "max_radius")]
    #[schemars(schema_with = "optional_mm_schema")]
    pub max_radius: Option<f64>,
    /// The `basis` of an earlier reply: `basis_current` then says whether that reply still holds.
    #[serde(default)]
    pub basis: Option<String>,
}

/// A tool by its sizes: a cutter, the shank above it up to the holder, and the holder.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ToolParam {
    /// The part that cuts.
    pub cutter: CutterParam,
    /// The shank's diameter between the cutter and the holder, in mm. Default: the cutter's.
    #[serde(default, deserialize_with = "shank_diameter")]
    #[schemars(schema_with = "optional_mm_schema")]
    pub shank_diameter: Option<f64>,
    /// How far the tool stands out of its holder, from the tip to the holder's nose, in mm.
    #[serde(deserialize_with = "stickout")]
    #[schemars(schema_with = "mm_schema")]
    pub stickout: f64,
    /// The holder's sections from its nose up. What is above the last one is not checked.
    #[serde(default, deserialize_with = "holder")]
    #[schemars(schema_with = "holder_schema")]
    pub holder: Vec<HolderSection>,
}

/// The part of a tool that cuts.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct CutterParam {
    /// Its diameter, in mm. Default: the hole's.
    #[serde(default, deserialize_with = "cutter_diameter")]
    #[schemars(schema_with = "optional_mm_schema")]
    pub diameter: Option<f64>,
    /// Its length from the tip, the point included, in mm.
    #[serde(deserialize_with = "length")]
    #[schemars(schema_with = "mm_schema")]
    pub length: f64,
    /// The angle of a drill's point, in degrees from 10 to below 180. Default: the point the
    /// floor of a blind hole has. A flat floor and a through hole take a flat end.
    #[serde(default, deserialize_with = "point_angle")]
    #[schemars(schema_with = "point_angle_schema")]
    pub point_angle_deg: Option<f64>,
}

/// One round section of a holder.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct HolderSection {
    /// Its diameter, in mm.
    #[serde(deserialize_with = "diameter")]
    #[schemars(schema_with = "mm_schema")]
    pub diameter: f64,
    /// Its length along the axis, in mm.
    #[serde(deserialize_with = "length")]
    #[schemars(schema_with = "mm_schema")]
    pub length: f64,
}

/// A tool as bodies or occurrences of the design, standing where they are at its deepest.
#[derive(Clone, Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ToolBodiesParam {
    /// What cuts.
    pub cutter: StringList,
    /// The shank.
    #[serde(default)]
    pub shank: Option<StringList>,
    /// The holder.
    #[serde(default)]
    pub holder: Option<StringList>,
}

/// `inspect.hole_access`'s reply.
#[derive(Debug, Serialize, JsonSchema)]
pub struct HoleAccess {
    /// The hole checked.
    pub hole: AccessHole,
    /// With a tool: whether nothing in place is in its way and nothing near it went unchecked.
    /// Absent without a tool: the free space alone does not say that a real tool fits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clear: Option<bool>,
    /// How deep the tool's tip goes from where the hole starts, in mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tip_depth_mm: Option<f64>,
    /// How far above where the hole starts the check begins, in mm.
    pub approach_mm: f64,
    /// With `tool`: its parts from the tip up as they were checked, the sizes left out filled in.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool: Vec<ToolPart>,
    /// What the tool hits, in the order it meets it on its way in: the first one limits it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collisions: Option<Vec<Collision>>,
    /// Without a tool: the free space about the axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub free: Option<FreeSpace>,
    /// With `sequence`: before any step, then after each.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sequence: Vec<StepResult>,
    /// The bodies in place that are hidden: they were checked all the same.
    pub hidden: Vec<String>,
    /// The bodies left out as not in place yet.
    pub not_installed: Vec<String>,
    /// What could not be checked: a body the tool may reach with the part of the tool that may
    /// reach it, and why. The rest of the reply stands.
    pub unchecked: Vec<Unchecked>,
    /// What the answer rests on: the hole, the tool, how far it goes and every body in place
    /// where it stands. Any of them changed gives another one.
    pub basis: String,
    /// With `basis`: whether the answer that came with it still holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub basis_current: Option<bool>,
}

/// The hole `inspect.hole_access` checked.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AccessHole {
    /// The feature that makes it, when it is one of this design's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feature: Option<super::holes::SourceFeature>,
    /// Where it starts on the tool's side: the point on its axis depths are measured from.
    pub start: [f64; 3],
    /// The unit direction from there towards the spindle.
    pub towards_spindle: [f64; 3],
    /// Its diameter, in mm.
    pub diameter_mm: f64,
    /// Its depth, in mm, a drill point's cone included.
    pub depth_mm: f64,
    /// Whether it goes through.
    pub through: bool,
    /// The bodies drilled.
    pub targets: Vec<String>,
}

/// A round part of the tool checked.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToolPart {
    /// What it is.
    pub section: ToolSection,
    /// Which of the holder's sections, from its nose (0) up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section_index: Option<usize>,
    /// Its lower end, in mm up from the tip.
    pub from_mm: f64,
    /// Its upper end.
    pub to_mm: f64,
    /// Its diameter, in mm.
    pub diameter_mm: f64,
    /// How long the drill point at its lower end is, in mm. Absent for a flat end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub point_mm: Option<f64>,
}

/// Something in the tool's way.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Collision {
    /// The body's name.
    pub body: String,
    /// The occurrence it belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurrence: Option<String>,
    /// Whether it is a body being drilled.
    pub target: bool,
    /// Whether it is hidden.
    pub hidden: bool,
    /// The part of the tool that hits it.
    pub section: ToolSection,
    /// Which of the holder's sections, from its nose (0) up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section_index: Option<usize>,
    /// With `tool_bodies`: the tool's body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_body: Option<String>,
    /// Where on its way the tool first hits it.
    pub phase: AccessPhase,
    /// Every part of the way it is hit on.
    pub phases: Vec<AccessPhase>,
    /// How deep the tip is then, in mm from where the hole starts; negative above it.
    pub depth_mm: f64,
    /// Whether they are in each other with the tool at its deepest.
    pub at_full_depth: bool,
    /// The volume the tool's way takes from it, in mm³. From a body being drilled, that
    /// of a tool 0.001 mm shorter and slimmer, which does not graze the walls it has cut.
    pub volume_mm3: f64,
    /// Only touched, by a part of the tool that does not cut.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub touching: bool,
    /// The material hit is the hole's own, which this cutter leaves standing (a counterbore wider
    /// than it, met by the shank).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub uncut: bool,
}

/// A part of a tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ToolSection {
    /// What cuts.
    Cutter,
    /// Between the cutter and the holder.
    Shank,
    /// What holds it.
    Holder,
}

/// A part of the tool's way.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AccessPhase {
    /// Down to where the hole starts.
    Approach,
    /// From there to its depth.
    Feed,
    /// Back out.
    Retract,
}

/// The free space about a hole's axis: a measure of the design, not of a tool.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FreeSpace {
    /// How far up from where the hole starts a cylinder of its diameter is free, in mm.
    pub clear_length_mm: f64,
    /// The body that ends it. Absent when it is free all the way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_by: Option<String>,
    /// How far from the axis the bands were measured, in mm: nothing nearer reads as this.
    pub max_radius_mm: f64,
    /// The free radius along the axis, from the hole's floor up.
    pub bands: Vec<FreeBand>,
}

/// The free radius between two depths.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FreeBand {
    /// The band's deeper end, in mm from where the hole starts; negative above it.
    pub from_mm: f64,
    /// Its upper end.
    pub to_mm: f64,
    /// The least distance from the axis to a body anywhere in the band, in mm.
    pub radius_mm: f64,
    /// The body that is nearest. Absent when none is within `max_radius_mm`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
}

/// The answer at one point of the installation order.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StepResult {
    /// 0 before any step, then the step's number.
    pub step: usize,
    /// The bodies the step installs.
    pub installs: Vec<String>,
    /// With a tool: whether the hole can be drilled after the step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clear: Option<bool>,
    /// Without a tool: how far up a cylinder of the hole's diameter is free after the step, in mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clear_length_mm: Option<f64>,
    /// The bodies in the way after the step.
    pub blocked_by: Vec<String>,
}

/// A body that could not be checked.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Unchecked {
    /// The body's name.
    pub body: String,
    /// The part of the tool it could not be checked against. Absent without a tool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<ToolSection>,
    /// Which of the holder's sections, from its nose (0) up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section_index: Option<usize>,
    /// With `tool_bodies`: the tool's body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_body: Option<String>,
    /// Why.
    pub reason: String,
}
