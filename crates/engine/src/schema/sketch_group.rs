//! Contracts and result types for the commands in `cmd/sketch_group.rs`.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::config::NameList;
use super::sketch_ends::SketchTarget;

/// Whether a group keeps its size: `fixed` or `free`, with the handler's message.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScaleParam(pub solidcraft_sketch::GroupScale);

/// The handler's reading of `scale`.
pub(crate) fn scale_of(v: &Value) -> Option<solidcraft_sketch::GroupScale> {
    match v.as_str()?.to_ascii_lowercase().as_str() {
        "fixed" => Some(solidcraft_sketch::GroupScale::Fixed),
        "free" => Some(solidcraft_sketch::GroupScale::Free),
        _ => None,
    }
}

/// The message for a `scale` that is neither, after its key.
pub(crate) const SCALE_MESSAGE: &str = "must be \"fixed\" or \"free\"";

impl<'de> Deserialize<'de> for ScaleParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        scale_of(&Value::deserialize(d)?).map(ScaleParam).ok_or_else(|| D::Error::custom(SCALE_MESSAGE))
    }
}

impl JsonSchema for ScaleParam {
    fn schema_name() -> Cow<'static, str> {
        "GroupScale".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "fixed: the group keeps its size (3 degrees of freedom); free: it keeps its proportions, and one length dimension sets its size (4 degrees of freedom).",
            "type": "string",
            "enum": ["fixed", "free"]
        })
    }
}

/// Make a group of sketch curves: they keep their shape relative to each other while the group
/// moves and turns as one (and scales, with scale free). A construction line, the group's axis,
/// is added: its start is the group origin. Coincident on the origin places the group; parallel,
/// perpendicular or an angle on the axis turns it. Nothing moves. The constraints wholly inside
/// the curves are held: kept, not solved, until the group is ungrouped.
#[derive(Debug, solidcraft_derive::DeserializePath, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct GroupParams {
    /// The sketch: its feature id or name. Default: the one being edited.
    #[serde(default)]
    pub sketch: Option<SketchTarget>,
    /// The curves of the group, by id; a member spline brings its guide lines, and any curve of a
    /// text brings the whole text. Refused: curves already in a group, projected curves, text on
    /// a path without its path, offset outputs and pattern geometry.
    pub curves: NameList,
    /// fixed (default) or free.
    #[serde(default)]
    pub scale: Option<ScaleParam>,
    /// A point the group origin goes on, by id: a member point, or another point, which the
    /// origin is then made coincident with. Default: the centre of the curves' bounding box. The
    /// axis runs along sketch +X for half the box's diagonal, rounded to 1, 2 or 5 times a power
    /// of ten.
    #[serde(default)]
    pub origin: Option<String>,
    /// The group's name, at most 200 characters. Default: none (it is named by its id).
    #[serde(default)]
    pub name: Option<String>,
    /// Draw the constraints and dimensions the group holds while it is closed. Default: false
    /// (they are hidden: the group shows its curves, axis and glyph).
    #[serde(default)]
    pub show_constraints: Option<bool>,
}

/// What `sketch.group.make` and `sketch.group.properties` return.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GroupResult {
    /// The group's id.
    pub group: String,
    /// The id of the group's axis line.
    pub axis: String,
    /// The id of the group origin, the axis's start point.
    pub origin: String,
    /// The ids of the constraints the group holds (kept, not solved).
    pub held: Vec<String>,
    /// `sketch.group.properties`: the ids of the constraints it no longer holds that did not hold
    /// where the geometry is, and were removed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dropped: Vec<String>,
    /// The sketch's degrees of freedom after the command.
    pub dof: usize,
    /// The sketch's solve: `{solved, dof}`.
    pub sketch: Value,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Turn a group back into plain geometry, its axis staying as a plain construction line. Its
/// held constraints that hold where the geometry is now drive again, a free group's dimensions
/// that are plain numbers first scaled to its size; the others are removed.
#[derive(Debug, solidcraft_derive::DeserializePath, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct UngroupParams {
    /// The sketch: its feature id or name. Default: the one being edited.
    #[serde(default)]
    pub sketch: Option<SketchTarget>,
    /// The group's id.
    pub group: String,
}

/// What `sketch.group.ungroup` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct UngroupResult {
    /// The ids of the curves that were the group's members.
    pub curves: Vec<String>,
    /// The ids of the held constraints that drive again: they hold where the geometry is now.
    pub restored: Vec<String>,
    /// The ids of the held constraints that did not hold where the geometry is now (a turned
    /// group's horizontals, a resized group's dimensions driven by parameters), and were removed.
    pub dropped: Vec<String>,
    /// The sketch's solve: `{solved, dof}`.
    pub sketch: Value,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Change a group and capture its shape again from where its curves are now: its scale, its
/// name and its members. The constraints wholly inside the new members are held, except those
/// that drove while the group existed. Whether the constraints it holds are drawn can be changed
/// on its own, without capturing its shape again.
#[derive(Debug, solidcraft_derive::DeserializePath, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct GroupPropertiesParams {
    /// The sketch: its feature id or name. Default: the one being edited.
    #[serde(default)]
    pub sketch: Option<SketchTarget>,
    /// The group's id.
    pub group: String,
    /// fixed or free. Default: as it is.
    #[serde(default)]
    pub scale: Option<ScaleParam>,
    /// The group's new name; empty text removes it. Default: as it is.
    #[serde(default)]
    pub name: Option<String>,
    /// Curves to add to the group, by id.
    #[serde(default)]
    pub add: Option<NameList>,
    /// Members to take out of the group, by id.
    #[serde(default)]
    pub remove: Option<NameList>,
    /// Draw the constraints and dimensions the group holds while it is closed (true) or hide
    /// them (false). Default: as it is. Given alone, it changes nothing else, and an open group
    /// takes it too.
    #[serde(default)]
    pub show_constraints: Option<bool>,
}

/// Open a group to edit its contents in place, without ungrouping it: it stays where it is (its
/// axis, and everything outside it, is held where it is while it is open), the constraints it
/// holds drive again, and its curves can be changed with every sketch tool. Curves drawn while
/// it is open join it when it closes. Another open group is closed first.
#[derive(Debug, solidcraft_derive::DeserializePath, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct GroupOpenParams {
    /// The sketch: its feature id or name. Default: the one being edited.
    #[serde(default)]
    pub sketch: Option<SketchTarget>,
    /// The group's id.
    pub group: String,
}

/// What `sketch.group.open` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GroupOpenResult {
    /// The id of the group now open.
    pub group: String,
    /// The ids of the constraints it held that drive again.
    pub restored: Vec<String>,
    /// The ids of the constraints it held that did not hold where the geometry is (a turned
    /// group's horizontals, a resized group's dimensions driven by parameters), and were removed.
    pub dropped: Vec<String>,
    /// The id of the group that was open before and was closed first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed: Option<String>,
    /// The sketch's solve: `{solved, dof}`.
    pub sketch: Value,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Close the group open for editing its contents: its new shape is captured into the same
/// group, relative to its axis, which did not move. The curves drawn while it was open join it,
/// and the constraints wholly inside it are held again.
#[derive(Debug, solidcraft_derive::DeserializePath, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct GroupCloseParams {
    /// The sketch: its feature id or name. Default: the one being edited.
    #[serde(default)]
    pub sketch: Option<SketchTarget>,
    /// The group's id. Default: the sketch's open group.
    #[serde(default)]
    pub group: Option<String>,
}

/// What `sketch.group.close` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GroupCloseResult {
    /// The group's id.
    pub group: String,
    /// The group had no curve left, and went with its axis.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub removed: bool,
    /// The ids of the constraints the group holds now.
    pub held: Vec<String>,
    /// The ids of the curves drawn while it was open that became members.
    pub added: Vec<String>,
    /// The ids of the curves drawn while it was open that cannot be members (projected curves,
    /// offset outputs, pattern geometry, text on a path outside the group, curves of another
    /// group): they stay outside it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<String>,
    /// The sketch's degrees of freedom after the command.
    pub dof: usize,
    /// The sketch's solve: `{solved, dof}`.
    pub sketch: Value,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
