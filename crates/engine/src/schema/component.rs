//! Contracts and result types for the commands in `cmd/component.rs`.

use std::borrow::Cow;
use std::collections::BTreeSet;

use cad_values::Vec3;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use solidcraft_doc::Occurrence;

use super::check::{located, whole};
use super::component_link::{ComponentList, ComponentRef, component_key, require};
use super::edit::FailingFeature;
use super::types::{
    AngleExpr, Direction3, IdOrName, LengthExpr, Move3, PatternAxis, Point3, PointExpr3, StringList, not_blank_pattern, picked_at, present,
};
use crate::cmd::{AboutForm, MirrorAs, about_form, mirror_as_form, mirror_symmetry_form};
use crate::params;

/// Edit a linked component's design in place. In the app window: open the design it links in a
/// tab of its own, with the rest of the assembly drawn faded around it as the placement `path`
/// puts it; `component.finish_edit` goes back. It fails when the component is not linked, the
/// assembly has no file yet, something is open or running in it, or the linked file is missing,
/// on a network location not allowed yet or open in another SolidCraft. Asked while the
/// assembly's agent is in its turn, the part opens once the turn ends (`queued`). Outside the
/// window it only checks the component and the placement.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct EditInPlaceParams {
    /// The linked component, by id or name.
    pub component: IdOrName,
    /// The placement to edit it at, as occurrence ids from the top of the assembly down
    /// (`component.list`). Default: the component's first placement.
    #[serde(default, deserialize_with = "present")]
    pub path: Option<Vec<u64>>,
}

/// What `component.edit_in_place` returns.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct EditInPlaceResult {
    /// In the app window, asked while the design's agent is in its turn: the part opens once the
    /// turn ends (Stop cancels it).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub queued: bool,
    /// The component, by id.
    pub component: u64,
    /// The placement it is edited at.
    pub path: Vec<u64>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Finish editing a linked component's design in place. In the app window: go back to the
/// assembly around it, which reads the link again, and close the part's tab when the edit opened
/// it. It fails while the part has unsaved changes (save it first) or something is open in it;
/// asked while the part's agent is in its turn, it finishes once the turn ends (`queued`). Outside the window
/// nothing is edited in place, so nothing changes.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct FinishEditParams {}

/// What `component.finish_edit` returns.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct FinishEditResult {
    /// In the app window, asked while the part's agent is in its turn: the edit finishes once the
    /// turn ends (Stop cancels it).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub queued: bool,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// One exact occurrence placement path (`1..=64` occurrence ids, root-first).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OccurrencePath(pub Vec<u64>);

impl<'de> Deserialize<'de> for OccurrencePath {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        v.as_array()
            .filter(|a| !a.is_empty() && a.len() <= 64)
            .and_then(|a| a.iter().map(Value::as_u64).collect::<Option<Vec<_>>>())
            .map(OccurrencePath)
            .ok_or_else(|| D::Error::custom("must list 1..64 occurrence ids"))
    }
}

impl JsonSchema for OccurrencePath {
    fn schema_name() -> Cow<'static, str> {
        "OccurrencePath".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "An exact placement path: 1 to 64 occurrence ids from the root down.",
            "type": "array",
            "items": {"type": "integer", "minimum": 0, "maximum": u64::MAX},
            "minItems": 1,
            "maxItems": 64
        })
    }
}

/// A list of `1..=64` exact occurrence placement paths.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OccurrencePaths(pub Vec<Vec<u64>>);

impl<'de> Deserialize<'de> for OccurrencePaths {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        let items = v.as_array().filter(|a| !a.is_empty() && a.len() <= 64).ok_or_else(|| D::Error::custom("must list 1..64 occurrence paths"))?;
        items
            .iter()
            .map(|item| OccurrencePath::deserialize(item).map(|p| p.0).map_err(D::Error::custom))
            .collect::<Result<Vec<_>, _>>()
            .map(OccurrencePaths)
    }
}

impl JsonSchema for OccurrencePaths {
    fn schema_name() -> Cow<'static, str> {
        "OccurrencePaths".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let path = generator.subschema_for::<OccurrencePath>();
        json_schema!({
            "description": "1 to 64 exact occurrence placement paths.",
            "type": "array",
            "items": path,
            "minItems": 1,
            "maxItems": 64
        })
    }
}

/// One occurrence or a list of `1..=64` occurrences, each by id or name.
#[derive(Clone, Debug, PartialEq)]
pub struct OccurrenceList(pub Vec<String>);

impl<'de> Deserialize<'de> for OccurrenceList {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let fail = || D::Error::custom("must be an occurrence id/name or a list of 1..64 ids/names");
        match Value::deserialize(d)? {
            v @ (Value::Number(_) | Value::String(_)) => IdOrName::deserialize(v).map(|x| OccurrenceList(vec![x.0])).map_err(|_| fail()),
            Value::Array(a) if !a.is_empty() && a.len() <= 64 => {
                a.into_iter().map(|v| IdOrName::deserialize(v).ok().map(|x| x.0)).collect::<Option<Vec<_>>>().map(OccurrenceList).ok_or_else(fail)
            }
            _ => Err(fail()),
        }
    }
}

impl JsonSchema for OccurrenceList {
    fn schema_name() -> Cow<'static, str> {
        "OccurrenceList".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let item = generator.subschema_for::<IdOrName>();
        json_schema!({
            "description": "An occurrence id/name, or 1 to 64 occurrence ids/names.",
            "anyOf": [
                item.clone(),
                {"type": "array", "items": item, "minItems": 1, "maxItems": 64}
            ]
        })
    }
}

const SNAPS: [&str; 4] = ["vertex", "edge_mid", "face_center", "circle_center"];

/// An alignment point: `[x, y, z]`, `"origin"`, or `{snap?: vertex|edge_mid|face_center|circle_center, at: [x, y, z]}`.
#[derive(Clone, Debug, PartialEq)]
pub struct AlignPickParam(pub Value);

impl<'de> Deserialize<'de> for AlignPickParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        if v.as_str().is_some_and(|s| s.eq_ignore_ascii_case("origin")) {
            return Ok(AlignPickParam(v));
        }
        if let Some(o) = v.as_object()
            && (o.contains_key("at") || o.contains_key("snap"))
        {
            if o.get("at").and_then(params::vec3).is_none() {
                return Err(D::Error::custom("`.at` must be [x, y, z]"));
            }
            if let Some(snap) = o.get("snap") {
                let Some(s) = snap.as_str() else {
                    return Err(D::Error::custom("`.snap` must be vertex, edge_mid, face_center or circle_center"));
                };
                if !SNAPS.contains(&s) {
                    return Err(D::Error::custom("`.snap` must be vertex, edge_mid, face_center or circle_center"));
                }
            }
            return Ok(AlignPickParam(v));
        }
        if params::vec3(&v).is_some() {
            return Ok(AlignPickParam(v));
        }
        Err(D::Error::custom("must be [x, y, z], \"origin\", or {snap, at: [x, y, z]}"))
    }
}

impl JsonSchema for AlignPickParam {
    fn schema_name() -> Cow<'static, str> {
        "AlignPick".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<Point3>();
        json_schema!({
            "description": "A world point [x, y, z], \"origin\", or a snap point {\"snap\": \"vertex\"|\"edge_mid\"|\"face_center\"|\"circle_center\", \"at\": [x, y, z]}.",
            "anyOf": [
                point.clone(),
                {"type": "string", "pattern": "^[Oo][Rr][Ii][Gg][Ii][Nn]$"},
                {
                    "type": "object",
                    "properties": {
                        "snap": {"type": "string", "enum": SNAPS},
                        "at": point
                    },
                    "required": ["at"]
                }
            ]
        })
    }
}

/// A plane parameter as `features::plane_param` reads it: `"XY" | "XZ" | "YZ"`, a construction
/// plane name or feature id, or `{origin?, normal}` / `{origin?, x_dir, y_dir}`.
#[derive(Clone, Debug, PartialEq)]
pub struct AlignPlaneParam(pub Value);

impl<'de> Deserialize<'de> for AlignPlaneParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        match &v {
            Value::String(s) if !s.trim().is_empty() && s.len() <= 4096 => Ok(AlignPlaneParam(v)),
            Value::Number(n) if n.as_u64().is_some() => Ok(AlignPlaneParam(v)),
            Value::Object(o) => {
                if let Some(origin) = o.get("origin") {
                    PointExpr3::deserialize(origin).map_err(|_| D::Error::custom("plane `origin` must be [x, y, z]"))?;
                }
                let has_xy = o.get("x_dir").and_then(params::direction3).is_some() && o.get("y_dir").and_then(params::direction3).is_some();
                let has_n = o.get("normal").and_then(params::direction3).is_some();
                if has_xy || has_n { Ok(AlignPlaneParam(v)) } else { Err(D::Error::custom("plane needs x_dir and y_dir, or normal")) }
            }
            _ => Err(D::Error::custom("must be XY, XZ, YZ, a construction plane name or id, or {origin, normal}")),
        }
    }
}

impl JsonSchema for AlignPlaneParam {
    fn schema_name() -> Cow<'static, str> {
        "AlignPlane".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let direction = generator.subschema_for::<Direction3>();
        let expr_point = generator.subschema_for::<PointExpr3>();
        json_schema!({
            "description": "XY, XZ, YZ, a construction plane name or feature id, or an explicit plane {origin?, normal} / {origin?, x_dir, y_dir}.",
            "anyOf": [
                {"type": "string", "minLength": 1, "maxLength": 4096, "pattern": not_blank_pattern()},
                {"type": "integer", "minimum": 0, "maximum": u64::MAX},
                json!({
                    "type": "object",
                    "properties": {"origin": expr_point.clone(), "normal": direction.clone()},
                    "required": ["normal"]
                }),
                json!({
                    "type": "object",
                    "properties": {"origin": expr_point, "x_dir": direction.clone(), "y_dir": direction},
                    "required": ["x_dir", "y_dir"]
                })
            ]
        })
    }
}

/// Align one or more component occurrence placements in world coordinates without modifying
/// shared component geometry.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct OccurrenceAlignParams {
    /// A single occurrence to align, by id or name (optionally disambiguated by `path`).
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "IdOrName")]
    pub occurrence: Option<IdOrName>,
    /// One or more occurrences to align together, by id or name.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "OccurrenceList")]
    pub occurrences: Option<OccurrenceList>,
    /// Exact placement path `[occ_id, ...]` of a single occurrence.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "OccurrencePath")]
    pub path: Option<OccurrencePath>,
    /// Exact placement paths `[[occ_id, ...], ...]` of one or more occurrences to align together.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "OccurrencePaths")]
    pub paths: Option<OccurrencePaths>,
    /// Source point (`[x, y, z]`, `"origin"`, or `{snap, at}`).
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "AlignPickParam")]
    pub from: Option<AlignPickParam>,
    /// Point on a planar source face in world coordinates (turns to meet `to_face` or `to_plane`).
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "Point3")]
    pub from_face: Option<Point3>,
    /// Source plane (`XY`, `XZ`, `YZ`, a construction plane, or `{origin, normal}`).
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "AlignPlaneParam")]
    pub from_plane: Option<AlignPlaneParam>,
    /// Destination point (`[x, y, z]`, `"origin"`, or `{snap, at}`).
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "AlignPickParam")]
    pub to: Option<AlignPickParam>,
    /// Point on a planar destination face in world coordinates.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "Point3")]
    pub to_face: Option<Point3>,
    /// Destination plane (`XY`, `XZ`, `YZ`, a construction plane, or `{origin, normal}`).
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "AlignPlaneParam")]
    pub to_plane: Option<AlignPlaneParam>,
    /// Match a pair of joint origins in world coordinates with `match_axes`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "super::joints::JointOriginArg")]
    pub from_frame: Option<super::joints::JointOriginArg>,
    /// Destination joint origin when matching frames.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "super::joints::JointOriginArg")]
    pub to_frame: Option<super::joints::JointOriginArg>,
    /// Local movements in source X/Y/Z order, translation then rotation.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "[bool;6]")]
    pub match_axes: Option<[bool; 6]>,
    /// Extra turn about the target frame's Z direction in degrees or as an expression.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "AngleExpr")]
    pub angle: Option<AngleExpr>,
    /// Flip face/plane normal alignment so normals point the same way instead of meeting opposite.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub flip: Option<bool>,
    /// Line up two round sides (circle_center snaps) on the target's axis only, keeping the place
    /// along it (default: `false`, the picked rims meet).
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub coaxial: Option<bool>,
    /// Capture the aligned position immediately (default: `true`); `false` leaves it pending.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub capture: Option<bool>,
    /// Allow aligning a grounded occurrence while keeping it grounded (default: `false`).
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub move_grounded: Option<bool>,
}

/// Result of `occurrence.align`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OccurrenceAlignResult {
    /// Occurrence ids whose placements were updated, in order.
    pub occurrences: Vec<u64>,
    /// Exact placement paths aligned, in order.
    pub paths: Vec<Vec<u64>>,
    /// World-space rigid transform asked for (column-major 4×4 matrix). With `reverted`, joints
    /// put some placement back, so not all of it happened.
    pub world_transform: [[f64; 4]; 4],
    /// True when `capture: false` kept the aligned positions as pending moves.
    pub pending: bool,
    /// Present, and `true`, when joints hold a placement to something fixed and put it back.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reverted: bool,
    /// With `reverted`: the joint that holds it and what to change instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// Aligned paths that sit inside a component placed more than once: they moved in every
    /// placement of it. Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shared: Vec<Vec<u64>>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Move timeline features (sketches too) into a component. Their ids, names and timeline order
/// stay, the geometry stays where it is in the world, and the bodies they made move with them.
/// Nothing changes when the move would break a feature, while the timeline is rolled back, or
/// for a component placed more than once.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MoveFeaturesParams {
    /// The features to move, by id or name.
    pub features: Vec<IdOrName>,
    /// The component they go to, by id or name. Default: the active component.
    #[serde(default, deserialize_with = "present")]
    pub component: Option<IdOrName>,
}

/// Move sketches to the part whose face they are drawn on (`component.move_sketches.to_parts`),
/// in one undo step. A sketch whose plane is an exactly attached face of a part's body goes to
/// that part, staying where it is on the face; the others stay where they are.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MoveSketchesToPartsParams {
    /// The sketches to look at, by id or name. Default: every sketch in the design.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "Vec<IdOrName>")]
    pub sketches: Option<Vec<IdOrName>>,
}

/// A sketch `component.move_sketches.to_parts` moved.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct SketchMovedToPart {
    pub sketch: u64,
    pub name: String,
    /// The part it went to: its component id and name.
    pub component: u64,
    pub part: String,
}

/// A sketch `component.move_sketches.to_parts` left where it was, and why.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct SketchKeptInPlace {
    pub sketch: u64,
    pub name: String,
    /// Why, as a code: `not_on_face`, `no_exact_attachment`, `design_body`, `part_missing` or
    /// `already_in_part`; and in words.
    pub code: String,
    pub reason: String,
}

/// What `component.move_sketches.to_parts` returns.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct MoveSketchesToPartsResult {
    /// How many sketches moved, and how many stayed.
    pub moved: usize,
    pub stayed: usize,
    /// The sketches that moved, each with the part it went to.
    pub sketches: Vec<SketchMovedToPart>,
    /// The sketches that stayed, each with the reason.
    pub kept: Vec<SketchKeptInPlace>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `component.move_features` returns.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct MoveFeaturesResult {
    /// The names of the features that moved.
    pub moved: Vec<String>,
    /// The component they went to.
    pub component: u64,
    /// The bodies that moved with them.
    pub bodies: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A placement: an occurrence id, or its path of occurrence ids from the top of the design.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum PlacementRef {
    Id(u64),
    Path(Vec<u64>),
}

/// Move placements, timeline features and bodies into a component in one undo step, all or
/// nothing. Placements move first and take what they hold, then features, which take the bodies
/// they made, then the bodies still elsewhere (a body transfer, which leaves its features
/// behind). Anything already in the component is left alone.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ReparentItemsParams {
    /// The placements to move.
    #[serde(default, deserialize_with = "present")]
    pub occurrences: Option<Vec<PlacementRef>>,
    /// The features to move, by id or name.
    #[serde(default, deserialize_with = "present")]
    pub features: Option<Vec<IdOrName>>,
    /// The bodies to move, by name.
    #[serde(default, deserialize_with = "present")]
    pub bodies: Option<Vec<String>>,
    /// The component they go to, by id or name. Default: the active component.
    #[serde(default, deserialize_with = "present")]
    pub component: Option<IdOrName>,
    /// The placement of that component to place them by, as occurrence ids from the top.
    #[serde(default, deserialize_with = "present")]
    pub component_path: Option<Vec<u64>>,
}

/// What `browser.reparent` returns.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct ReparentItemsResult {
    /// The component they went to.
    pub component: u64,
    /// The occurrence ids that moved.
    pub occurrences: Vec<u64>,
    /// The names of the features that moved.
    pub features: Vec<String>,
    /// The bodies that were transferred on their own.
    pub bodies: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

// ---------------------------------------------------------------------------------------------
// component.create, from_bodies, activate, list, properties, rename, delete and unlock (#12504).
//
// The handlers read their parameters from the raw JSON, so each key here reads as its handler
// reads it and fails with the handler's message. Whether a component, an occurrence or a body
// exists stays the handler's to check. A key the handler refuses when it is left out is optional
// in the type and required in the schema, so that the handler's message, not the check's "is
// required", is what a caller sees.
// ---------------------------------------------------------------------------------------------

/// `message`, the handler's, for a value that is not a boolean (`null` included).
fn flag<'de, D: Deserializer<'de>>(d: D, message: &str) -> Result<Option<bool>, D::Error> {
    match Value::deserialize(d)? {
        Value::Bool(b) => Ok(Some(b)),
        _ => Err(D::Error::custom(whole(message))),
    }
}

fn grounded_flag<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    flag(d, "grounded must be true or false")
}

fn descendants_flag<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    flag(d, "`descendants` must be a boolean")
}

/// A placement path as `component.create` reads `parent_path`: up to 63 occurrence ids (none
/// is the design itself).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParentPath(pub Vec<u64>);

impl<'de> Deserialize<'de> for ParentPath {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d)?
            .as_array()
            .filter(|a| a.len() < 64)
            .and_then(|a| a.iter().map(Value::as_u64).collect::<Option<Vec<_>>>())
            .map(ParentPath)
            .ok_or_else(|| D::Error::custom(whole("parent_path must list up to 63 occurrence ids")))
    }
}

impl JsonSchema for ParentPath {
    fn schema_name() -> Cow<'static, str> {
        "ParentPath".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "An exact placement path: up to 63 occurrence ids from the root down; empty for the design itself.",
            "type": "array",
            "items": {"type": "integer", "minimum": 0, "maximum": u64::MAX},
            "maxItems": 63
        })
    }
}

fn parent<'de, D: Deserializer<'de>>(d: D) -> Result<Option<ComponentRef>, D::Error> {
    component_key(d, "parent")
}

fn component<'de, D: Deserializer<'de>>(d: D) -> Result<Option<ComponentRef>, D::Error> {
    component_key(d, "component")
}

fn component_required(schema: &mut Schema) {
    require(schema, "component");
}

/// `component` or `components`, not both.
fn component_or_components(schema: &mut Schema) {
    schema.insert("anyOf".into(), json!([{"required": ["component"]}, {"required": ["components"]}]));
    schema.insert("not".into(), json!({"required": ["component", "components"]}));
}

/// Make a new component, in the active component unless `parent` says another, and make it the
/// active one unless `activate` is false. The design's first part is grounded; the others are
/// not. Bodies are not moved here (`component.move_bodies`, `component.from_bodies`).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct CreateParams {
    /// The new component's name. Default: a name made from the design's naming.
    #[serde(default)]
    pub name: Option<String>,
    /// The component to put it in, by id or name. Default: the active one.
    #[serde(default, deserialize_with = "parent", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentRef")]
    pub parent: Option<ComponentRef>,
    /// The exact placement of the parent to place it by, as occurrence ids from the top of the
    /// design (up to 63; none is the design itself). It must belong to the parent. Default: the
    /// active placement when the parent is the active component, else the parent's first.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ParentPath")]
    pub parent_path: Option<ParentPath>,
    /// Make it the active component. Default: `true`.
    #[serde(default)]
    pub activate: Option<bool>,
    /// Ground its placement. Default: `true` for the design's first part, `false` otherwise.
    #[serde(default, deserialize_with = "grounded_flag", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub grounded: Option<bool>,
    /// What one placement means in a bill of materials, as an expression (`component.metadata.set`'s
    /// `bom_quantity`). Default: one.
    #[serde(default)]
    pub bom_quantity: Option<String>,
    /// A component with no geometry (grease, paint, a label): listed in bills of materials with
    /// its quantity, never active, and nothing can be put in it. Only `true`. Default: not virtual.
    #[serde(default, rename = "virtual")]
    pub r#virtual: Option<bool>,
}

/// What `component.create` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CreateResult {
    /// The new component, by id.
    pub component: u64,
    /// Its name.
    pub name: String,
    /// The component it is in, by id (0 is the design).
    pub parent: u64,
    /// Its placement, by id.
    pub occurrence: Option<u64>,
    /// Whether its placement is grounded.
    pub grounded: bool,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// `component.from_bodies`' `bodies`: a list of body names, each once, as `body_names` reads
/// it. The handler also looks each name up in the design.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefinitionBodies(pub Vec<String>);

impl<'de> Deserialize<'de> for DefinitionBodies {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let names = Value::deserialize(d)?
            .as_array()
            .and_then(|a| a.iter().map(|v| v.as_str().map(str::to_string)).collect::<Option<Vec<_>>>())
            .ok_or_else(|| D::Error::custom(whole("bodies must be an array of body names")))?;
        if names.is_empty() || names.len() > 1000 || names.iter().collect::<BTreeSet<_>>().len() != names.len() {
            return Err(D::Error::custom(whole("bodies must list 1..1000 distinct existing definition bodies")));
        }
        Ok(DefinitionBodies(names))
    }
}

impl JsonSchema for DefinitionBodies {
    fn schema_name() -> Cow<'static, str> {
        "DefinitionBodies".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "1 to 1000 different body names.",
            "type": "array",
            "items": {"type": "string"},
            "minItems": 1,
            "maxItems": 1000,
            "uniqueItems": true
        })
    }
}

fn bodies_required(schema: &mut Schema) {
    require(schema, "bodies");
}

/// Make one new component per body, in the active component and named after the body, and move
/// each body into its component, keeping it where it is in the world. All or nothing, one undo
/// step; refused while the timeline is rolled back.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = bodies_required)]
pub struct FromBodiesParams {
    /// Take each body's history along: the features that built it, and the sketches and
    /// construction geometry only they use, move into its component. A body whose history
    /// something else depends on moves without it, and `notices` says why. Default: `false`.
    #[serde(default)]
    pub history: Option<bool>,
    // Optional in the type and required in the schema (`bodies_required`).
    /// The bodies, by name.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "DefinitionBodies")]
    pub bodies: Option<DefinitionBodies>,
}

/// One component `component.from_bodies` made.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BodyComponent {
    /// The new component, by id.
    pub component: u64,
    /// The body it holds, by name.
    pub body: String,
    /// The Body Transfer feature that moved the body, by id. Left out when its history moved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feature: Option<u64>,
    /// With `history`: the features and sketches that moved along, by name in timeline order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<String>,
}

/// What `component.from_bodies` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FromBodiesResult {
    /// The new components, in the order of `bodies`.
    pub components: Vec<BodyComponent>,
    /// With `history`: each body that moved without its history, and why; and the sketches,
    /// construction geometry and suppressed features that stay while the rest moves.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notices: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// An occurrence by its id (a number) or its name, as `occurrence` reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct OccurrenceRef(pub String);

impl<'de> Deserialize<'de> for OccurrenceRef {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::Number(n) => Ok(OccurrenceRef(n.to_string())),
            Value::String(s) => Ok(OccurrenceRef(s)),
            _ => Err(D::Error::custom(whole("`occurrence` must be an id or name"))),
        }
    }
}

impl JsonSchema for OccurrenceRef {
    fn schema_name() -> Cow<'static, str> {
        "OccurrenceRef".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "An occurrence's id (a number) or its name.", "type": ["number", "string"]})
    }
}

fn activate_schema(schema: &mut Schema) {
    require(schema, "component");
    schema.insert("dependentRequired".into(), json!({"path": ["occurrence"]}));
}

/// Make a component the active one: new sketches and features go into it, authored in its
/// frame. With `occurrence` (and `path`), the placement that shared geometry is authored
/// through. A change of what is active, not an undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = activate_schema)]
pub struct ActivateKeys {
    // Optional in the type and required in the schema (`activate_schema`).
    /// The component to make active, by id or name (0 or `"root"` for the design).
    #[serde(default, deserialize_with = "component", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentRef")]
    pub component: Option<ComponentRef>,
    /// The placement the component is authored in, by id or name, for a component placed more
    /// than once. Needed when `path` is given.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OccurrenceRef")]
    pub occurrence: Option<OccurrenceRef>,
    /// The occurrence's exact placement, as occurrence ids from the top of the design (1 to 64),
    /// ending in `occurrence`, and a placement of the component. Default: the occurrence's
    /// first placement.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OccurrencePath")]
    pub path: Option<OccurrencePath>,
}

/// `component.activate`'s parameters: [`ActivateKeys`], with `path` asked to come with
/// `occurrence`, as the handler asks.
#[derive(Debug)]
pub struct ActivateParams(pub ActivateKeys);

impl<'de> Deserialize<'de> for ActivateParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(d)?;
        let keys: ActivateKeys = super::path_de::deserialize_value(&value).map_err(|e| D::Error::custom(located(&e)))?;
        if keys.path.is_some() && keys.occurrence.is_none() {
            return Err(D::Error::custom(whole("`occurrence` must be an id or name")));
        }
        Ok(ActivateParams(keys))
    }
}

impl JsonSchema for ActivateParams {
    fn schema_name() -> Cow<'static, str> {
        "ActivateParams".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        ActivateKeys::json_schema(generator)
    }
}

/// Make the parent of the active component the active one, at the placement the active one sits
/// in: one level up a call, the design at the top. Refused while the design itself is active. A
/// change of what is active, not an undo step. Replies as `component.activate` does.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ActivateParentParams {}

/// What `component.activate` and `component.activate.parent` return.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ActivateResult {
    /// The active component now, by id.
    pub active: u64,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Read the active copies of components in the design, in placement order. No temporary
/// moves, exploded views or motion previews are included.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PlacementPageParams {
    /// At most this many rows (default 1024). Pages can be smaller under memory pressure.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "std::num::NonZeroUsize")]
    pub limit: Option<std::num::NonZeroUsize>,
    /// The previous reply's next cursor, unchanged. Omit for the first page.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "PlacementCursor")]
    pub cursor: Option<PlacementCursor>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlacementCursor {
    pub design: craft_plugin::DesignToken,
    /// Zero-based child positions leading to the next placement.
    #[serde(deserialize_with = "cursor_slots")]
    #[schemars(length(min = 1, max = 64))]
    pub slots: Vec<usize>,
}

// Reject an oversized cursor while reading it, before allocating an arbitrary number of slots.
fn cursor_slots<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<usize>, D::Error> {
    struct Slots;
    impl<'de> serde::de::Visitor<'de> for Slots {
        type Value = Vec<usize>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("one to 64 child positions")
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
            let mut slots = Vec::new();
            while let Some(i) = seq.next_element()? {
                if slots.len() >= solidcraft_doc::MAX_PLACEMENT_DEPTH {
                    return Err(A::Error::custom("placement cursor too deep"));
                }
                slots.push(i);
            }
            if slots.is_empty() {
                return Err(A::Error::custom("empty placement cursor"));
            }
            Ok(slots)
        }
    }
    d.deserialize_seq(Slots)
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PlacedComponent {
    pub component: u64,
    /// Occurrence IDs from the root to this copy, inclusive.
    pub path: Vec<u64>,
    /// Column-major 4 by 4 transform from the component's frame to the design's.
    pub world: [[f64; 4]; 4],
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct PlacementPage {
    pub placements: Vec<PlacedComponent>,
    /// Null at the end. Continue with this even when the page held fewer rows than requested.
    pub next: Option<PlacementCursor>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// List the components as a tree: each with its bodies, features, sketches, construction planes,
/// placements and children, the active component and the pending moves. The design is not
/// changed.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ListKeys {
    /// Counts of bodies, features, sketches and construction planes instead of their names;
    /// placements leave out identity transforms; children as occurrence ids. Default: `false`.
    #[serde(default)]
    pub compact: Option<bool>,
    /// With `compact`: body names, not their count. Read only with `compact: true`. Default:
    /// `false`.
    #[serde(default)]
    pub bodies: Option<bool>,
}

/// `component.list`'s parameters: [`ListKeys`], with `bodies` read only when `compact` is true,
/// as the handler reads it.
#[derive(Debug)]
pub struct ListParams(pub ListKeys);

impl<'de> Deserialize<'de> for ListParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let mut value = Value::deserialize(d)?;
        if let Some(keys) = value.as_object_mut()
            && keys.get("compact").and_then(Value::as_bool) != Some(true)
        {
            keys.remove("bodies");
        }
        super::path_de::deserialize_value(&value).map(ListParams).map_err(|e| D::Error::custom(located(&e)))
    }
}

impl JsonSchema for ListParams {
    fn schema_name() -> Cow<'static, str> {
        "ListParams".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        ListKeys::json_schema(generator)
    }
}

/// A placement as `component.list` shows it, in full.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PlacementInfo {
    /// The occurrence, by id.
    pub id: u64,
    /// The component it places, by id.
    pub component: u64,
    /// The component it sits in, by id (0 is the design).
    pub parent: u64,
    pub name: String,
    /// Its placement in its parent, as a 4×4 matrix.
    pub transform: [[f64; 4]; 4],
    /// Whether it is grounded.
    pub grounded: bool,
    /// How this occurrence counts in the bill of materials, in place of its component's type;
    /// left out when it counts as its component.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub bom_type: Option<solidcraft_doc::BomType>,
}

impl From<&Occurrence> for PlacementInfo {
    fn from(o: &Occurrence) -> Self {
        PlacementInfo {
            id: o.id,
            component: o.component,
            parent: o.parent,
            name: o.name.clone(),
            transform: o.transform,
            grounded: o.grounded,
            bom_type: o.bom_type,
        }
    }
}

/// A placement as `compact` `component.list` shows it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CompactPlacement {
    /// The occurrence, by id.
    pub id: u64,
    pub name: String,
    /// The component it sits in, by id (0 is the design).
    pub parent: u64,
    /// Whether it is grounded.
    pub grounded: bool,
    /// Its placement in its parent, as a 4×4 matrix; left out when it is the identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transform: Option<[[f64; 4]; 4]>,
    /// How this occurrence counts in the bill of materials, in place of its component's type;
    /// left out when it counts as its component.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub bom_type: Option<solidcraft_doc::BomType>,
}

/// A placement in a component's `occurrences`: in full, or compact.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum PlacementEntry {
    Full(PlacementInfo),
    Compact(CompactPlacement),
}

/// A placement in a component's `children`: in full, or with `compact` its id.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum ChildEntry {
    Full(PlacementInfo),
    Id(u64),
}

/// Names, or with `compact` how many there are.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum NamesOrCount {
    Names(Vec<String>),
    Count(usize),
}

/// One component of `component.list`; the design itself is the first, with id 0.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ComponentNode {
    /// The component, by id (0 is the design).
    pub id: u64,
    pub name: String,
    /// The component it is in; null for the design.
    pub parent: Option<u64>,
    /// Its bodies by name; with `compact` their count unless `bodies` is true.
    pub bodies: NamesOrCount,
    /// Its features other than sketches and construction planes, by name; with `compact` their count.
    pub features: NamesOrCount,
    /// Its sketches, by name; with `compact` their count.
    pub sketches: NamesOrCount,
    /// Its construction planes, by name; with `compact` their count.
    pub construction: NamesOrCount,
    /// Where it is placed.
    pub occurrences: Vec<PlacementEntry>,
    /// The placements it holds.
    pub children: Vec<ChildEntry>,
    /// The linked component that keeps this one for a component of its linked design (see
    /// `component.links`): it is changed in that design, not here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<u64>,
}

/// What `component.list` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ListResult {
    /// The active component, by id.
    pub active: u64,
    /// The exact occurrence path selected for authoring, from the root to the active component.
    /// Empty for component-only activation, including the design root; no placement is inferred.
    /// To restore a nonempty path, call `component.activate` with `component: active`,
    /// `occurrence` set to the path's last id, and `path: active_path`.
    /// For an empty path, pass only `component: active`; omit `occurrence` and `path`.
    pub active_path: Vec<u64>,
    /// The design and its components.
    pub components: Vec<ComponentNode>,
    /// The occurrences with a move not captured yet, by id.
    pub pending_moves: Vec<u64>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// `about` as `cmd::component::inertia_about` reads it, with its message for anything else.
fn about<'de, D: Deserializer<'de>>(d: D) -> Result<Option<About>, D::Error> {
    About::deserialize(d).map(|about| Some(about).filter(|about| !about.0.is_null()))
}

/// What the properties commands take the moment of inertia about: a point, `{point: …}` or
/// `{axis: …}`. Kept as given, for the handler: whether a pick finds an edge, face or vertex, or
/// a name a construction axis or point, needs the design.
#[derive(Clone, Debug, PartialEq)]
pub struct About(pub Value);

impl<'de> Deserialize<'de> for About {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        if let Some(AboutForm::Axis(axis)) = about_form(&v).map_err(|why| D::Error::custom(whole(why)))? {
            PatternAxis::deserialize(axis).map_err(D::Error::custom)?;
        }
        Ok(About(v))
    }
}

impl JsonSchema for About {
    fn schema_name() -> Cow<'static, str> {
        "InertiaAboutParam".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<Point3>();
        let axis = generator.subschema_for::<PatternAxis>();
        json_schema!({
            "description": "A point in mm, {\"point\": …} or {\"axis\": …}. A picked vertex, edge or face is a point on it in world mm; `body` beside it, the body's name as the view shows it (\"Block (Block:2)\"), says which placement of a part is meant. `path`, the placement's occurrence ids from the top of the design, says it also after a placement was deleted, which can pass its bodies' names on to another.",
            "anyOf": [
                point,
                {"type": "object", "properties": {"axis": axis}, "required": ["axis"], "additionalProperties": false},
                {
                    "type": "object",
                    "properties": {
                        "point": {
                            "description": "A vertex ({\"vertex\": [x, y, z]}, or as saved), a construction point ({\"construct_point\": name}, its name, or as saved), a component origin's point, or a point in mm.",
                            "anyOf": [
                                point,
                                {"type": "string"},
                                picked_at("vertex", &point),
                                picked_at("point", &point),
                                {"type": "object", "properties": {"construct_point": {"type": "string"}}, "required": ["construct_point"], "not": {"required": ["type"]}},
                                {
                                    "type": "object",
                                    "properties": {"type": {"enum": ["point", "origin", "vertex", "construct_point", "datum"]}},
                                    "required": ["type"]
                                }
                            ]
                        }
                    },
                    "required": ["point"],
                    "additionalProperties": false
                }
            ]
        })
    }
}

/// Measure a component where its first placement puts it (every placement for the design):
/// material-aware mass and centre of mass in world coordinates, volume, density, and inertia
/// for closed, consistently oriented bodies, with totals and principal moments. Pending moves
/// are included. The design is not changed.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PropertiesParams {
    /// The component, by id or name. Default: the active component.
    #[serde(default, deserialize_with = "component", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentRef")]
    pub component: Option<ComponentRef>,
    /// Include the components and placements inside it. Default: `true`.
    #[serde(default, deserialize_with = "descendants_flag", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub descendants: Option<bool>,
    /// A point or an axis to give the total moment of inertia about too (`total.inertia_about`).
    #[serde(default, deserialize_with = "about", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<About>")]
    pub about: Option<About>,
}

/// A body's box, in world coordinates (mm).
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoundingBox {
    #[schemars(with = "[f64; 3]")]
    pub min: Vec3,
    #[schemars(with = "[f64; 3]")]
    pub max: Vec3,
}

/// One body's measurements at one placement. Volume, density, mass, centre of mass and inertia
/// are null for a body that is not closed.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BodyProperties {
    pub name: String,
    /// The component it belongs to, by id.
    pub component: u64,
    /// The placement it is measured at, as occurrence ids from the top.
    pub path: Vec<u64>,
    /// Its material's name.
    pub material: String,
    /// Whether it is closed and consistently oriented.
    pub closed: bool,
    pub density_g_cm3: Option<f64>,
    pub mass_g: Option<f64>,
    pub volume_mm3: Option<f64>,
    pub area_mm2: f64,
    /// Its centre of mass, in world coordinates (mm).
    #[schemars(with = "Option<[f64; 3]>")]
    pub center_of_mass: Option<Vec3>,
    /// The inertia tensor about its centre of mass, in world axes (g·mm²).
    pub inertia_g_mm2: Option<[[f64; 3]; 3]>,
    pub bbox: BoundingBox,
}

/// The line `about` named, in world coordinates.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AboutAxis {
    /// A point on it, in mm.
    #[schemars(with = "[f64; 3]")]
    pub origin: Vec3,
    /// A unit vector along it.
    #[schemars(with = "[f64; 3]")]
    pub direction: Vec3,
}

/// The inertia about the point or the axis `about` asked for.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum InertiaAbout {
    Point {
        /// The point, in mm.
        #[schemars(with = "[f64; 3]")]
        point: Vec3,
        /// The total inertia tensor about it, in world axes (g·mm²); null when it is not known.
        inertia_g_mm2: Option<[[f64; 3]; 3]>,
    },
    Axis {
        axis: AboutAxis,
        /// The total moment of inertia about it (g·mm²), the same whichever way it points; null
        /// when it is not known.
        moment_g_mm2: Option<f64>,
        /// How far from it the whole mass would sit for the same moment: √(moment / mass), in mm.
        radius_of_gyration_mm: Option<f64>,
    },
}

/// The totals of a physical-properties measurement, over the closed bodies unless said.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TotalProperties {
    /// How many open bodies are left out of the volume and mass totals.
    pub open_bodies_skipped: usize,
    pub volume_mm3: f64,
    /// The area of all bodies, closed or not.
    pub area_mm2: f64,
    pub mass_g: f64,
    /// The centre of mass (mm); null when the mass is zero.
    #[schemars(with = "Option<[f64; 3]>")]
    pub center_of_mass: Option<Vec3>,
    /// Mass times centre of mass (g·mm).
    #[schemars(with = "[f64; 3]")]
    pub first_moment_g_mm: Vec3,
    /// The inertia tensor about the centre of mass, in world axes (g·mm²); null when it is not known.
    pub inertia_g_mm2: Option<[[f64; 3]; 3]>,
    /// Present only when `inertia_g_mm2` is null because some closed bodies' meshes do not close
    /// (`inertia_omitted_bodies` names them): the tensor of the closed bodies whose inertia is
    /// known, in world axes (g·mm²), about the same point as `inertia_g_mm2` would be (the centre
    /// of mass of ALL the closed bodies, the omitted ones included). The full tensor is this one
    /// plus the omitted bodies' own terms about that point. Never a substitute for the inertia.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partial_inertia_g_mm2: Option<[[f64; 3]; 3]>,
    /// The closed bodies whose inertia is unknown; omitted when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inertia_omitted_bodies: Vec<String>,
    /// The principal moments, smallest first (g·mm²).
    pub principal_moments_g_mm2: Option<[f64; 3]>,
    /// The principal axes: unit vectors, right-handed.
    #[schemars(with = "Option<[[f64; 3]; 3]>")]
    pub principal_axes: Option<[Vec3; 3]>,
    /// The box around all bodies; null when there are none.
    pub bbox: Option<BoundingBox>,
    pub faces: usize,
    pub edges: usize,
    pub vertices: usize,
    /// With `about`: the inertia about that point or axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inertia_about: Option<InertiaAbout>,
}

/// Physical properties of a placement and what it holds, in world coordinates.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PhysicalProperties {
    /// The placement measured, as occurrence ids from the top; empty for the design.
    pub path: Vec<u64>,
    /// Always `world`.
    pub coordinate_frame: String,
    /// Whether what is inside the placement is included.
    pub descendants: bool,
    pub placement_count: usize,
    pub body_count: usize,
    /// The bodies measured. A body that could not be measured (a degenerate or zero-volume
    /// body: "nonpositive mass or volume") is not listed: `unmeasured_bodies` and `warnings`
    /// name it.
    pub bodies: Vec<BodyProperties>,
    pub total: TotalProperties,
    /// What was left out and why, one line per body that could not be measured. Omitted when
    /// every body measured.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// The bodies left out of every figure because the kernel could not measure them (not
    /// counted in `total.open_bodies_skipped`). Omitted when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unmeasured_bodies: Vec<String>,
}

/// What `component.properties` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PropertiesResult {
    /// The component, by id.
    pub component: u64,
    pub name: String,
    #[serde(flatten)]
    pub properties: PhysicalProperties,
    /// What robot exports use instead of the measured values (`component.physical_override`),
    /// when one is saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub physical_override: Option<PhysicalOverrideSaved>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A component's saved physical override (`component.physical_override`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, JsonSchema)]
pub struct PhysicalOverrideSaved {
    /// The mass, in kg.
    pub mass: f64,
    /// The centre of mass in the component's frame, in mm; left out for the measured one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub com: Option<[f64; 3]>,
    /// The inertia [xx, yy, zz, xy, xz, yz] about the centre of mass along the component's axes,
    /// in kg m²; left out for the measured one scaled to the mass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inertia: Option<[f64; 6]>,
}

/// The new name `component.rename` reads: text of 1 to 128 characters once trimmed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComponentName(pub String);

impl<'de> Deserialize<'de> for ComponentName {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::String(s) if !s.trim().is_empty() && s.trim().chars().count() <= 128 => Ok(ComponentName(s)),
            _ => Err(D::Error::custom(whole("`name` must be 1…128 characters"))),
        }
    }
}

impl JsonSchema for ComponentName {
    fn schema_name() -> Cow<'static, str> {
        "ComponentName".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Text with something in it; once surrounding blanks are cut, at most 128 characters.",
            "type": "string",
            "pattern": not_blank_pattern()
        })
    }
}

fn rename_schema(schema: &mut Schema) {
    require(schema, "component");
    require(schema, "name");
}

/// Rename a component, or the design itself (id 0). Placements still named after it follow.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = rename_schema)]
pub struct RenameParams {
    // Optional in the type and required in the schema (`rename_schema`).
    /// The component, by id or name (0 or `"root"` for the design).
    #[serde(default, deserialize_with = "component", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentRef")]
    pub component: Option<ComponentRef>,
    /// The new name.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentName")]
    pub name: Option<ComponentName>,
}

/// What `component.rename` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RenameResult {
    /// The component, by id.
    pub component: u64,
    /// Its name now, trimmed.
    pub name: String,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Delete a component, or several together, with their subcomponents, placements and features, as
/// one undo step. Refused for the design itself, and for a tree that supplies a body transfer
/// recorded outside it. Features outside them that fail without them stay and are named in
/// `failing`.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = component_or_components)]
pub struct DeleteParams {
    // Both optional in the type, one required in the schema (`component_or_components`).
    /// One component, by id or name. Not with `components`.
    #[serde(default, deserialize_with = "component", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentRef")]
    pub component: Option<ComponentRef>,
    /// Several components, by id or name, deleted together: the design is computed once after the
    /// last, where a call for each computes it every time. Not with `component`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentList")]
    pub components: Option<ComponentList>,
}

/// What `component.delete` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DeleteResult {
    /// The components removed, by id: those asked for and everything inside them.
    pub deleted: Vec<u64>,
    /// The features that were inside them, by id.
    pub features: Vec<u64>,
    /// Features outside them that worked before and fail now (a plane made on the component's
    /// origin, a sketch on that plane, an extrude of the sketch). Absent when there are none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failing: Option<Vec<FailingFeature>>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Remove the rigid joints that hold a component's contents together (an imported assembly's
/// rigid group), so its parts move and take joints one by one. Refused for the design and when
/// nothing holds the contents together.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = component_required)]
pub struct UnlockParams {
    // Optional in the type and required in the schema (`component_required`).
    /// The component, by id or name.
    #[serde(default, deserialize_with = "component", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentRef")]
    pub component: Option<ComponentRef>,
}

/// What `component.unlock` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct UnlockResult {
    /// The component, by id.
    pub component: u64,
    /// The rigid joints removed, by id (an import saved before rigid groups held its contents
    /// with these).
    pub joints: Vec<u64>,
    /// The rigid group removed, by id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rigid_group: Option<u64>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Keep a component's features in the design but out of the History bar (`component.hide_history`),
/// or put them back (`component.show_history`). A component inside one that is hidden is left out of
/// the bar too; the design itself never is, and its features always show.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = component_required)]
pub struct HistoryVisibilityParams {
    // Optional in the type and required in the schema (`component_required`).
    /// The component, by id or name.
    #[serde(default, deserialize_with = "component", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentRef")]
    pub component: Option<ComponentRef>,
}

/// Give a component the next colour of the Component Colors palette (`component.cycle_color`). The
/// colour is shared by every instance of the component and is separate from its appearances.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = component_required)]
pub struct CycleColorParams {
    // Optional in the type and required in the schema (`component_required`).
    /// The component, by id or name.
    #[serde(default, deserialize_with = "component", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentRef")]
    pub component: Option<ComponentRef>,
}

/// Give a component a colour of its own, or put it back to the automatic one
/// (`component.set_color`). The colour is shared by every instance of the component and is
/// separate from its appearances. Unlike `component.cycle_color` this leaves the Component Colors
/// switch as the user set it: the Browser marks a component that has a colour of its own whether
/// or not the 3D view tints its bodies (#16677).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = component_required)]
pub struct SetColorParams {
    // Optional in the type and required in the schema (`component_required`).
    /// The component, by id or name.
    #[serde(default, deserialize_with = "component", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentRef")]
    pub component: Option<ComponentRef>,
    /// The colour of its own, `"#rrggbb"` or `[r, g, b]` (0–255). `null`, or left out, puts the
    /// component back to the automatic colour of its place in the palette.
    #[serde(default)]
    pub color: Option<crate::schema::appearance::ColorParam>,
}

/// What both commands return: the component they changed and how its history sits now.
#[derive(Debug, Serialize, JsonSchema)]
pub struct HistoryVisibilityResult {
    /// The component, by id.
    pub component: u64,
    /// Whether its features are left out of the History bar now.
    pub history_hidden: bool,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `component.cycle_color` returns: the component it changed and the colour it has now.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CycleColorResult {
    /// The component, by id.
    pub component: u64,
    /// Its identification colour now, as red, green and blue.
    pub color: [u8; 3],
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `component.set_color` returns: the component it changed, the identification colour it
/// shows now, and whether that colour is its own.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SetColorResult {
    /// The component, by id.
    pub component: u64,
    /// Its identification colour now, as red, green and blue.
    pub color: [u8; 3],
    /// Whether the colour is the component's own. False: the automatic colour of its place in
    /// the palette.
    pub own: bool,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

// ---------------------------------------------------------------------------------------------
// The occurrence commands, Capture and Revert Position, Move Bodies and Sketches to Component and
// Paste New (#13186).
//
// As above, each key reads as its handler reads it and fails with the handler's message; a key
// the handler refuses when it is left out is optional in the type and required in the schema.
// Some handlers read a key only in some cases (`occurrence.copy` reads `component` only without
// `occurrence`, `occurrence.move` reads `tolerance` only with `matrix`, and so on): those
// parameters types are read stage by stage in the handler's order, from only the keys the handler
// reads in that case, so a call that works today gets no warning and a call that fails gets the
// handler's message.
// ---------------------------------------------------------------------------------------------

/// The message of a handler's refusal, to give whole.
pub(crate) fn refusal(e: crate::EngineError) -> String {
    match e {
        crate::EngineError::BadParams { msg, .. } => msg,
        e => e.to_string(),
    }
}

/// The keys of `value` that are in `keys`, as an object.
fn only(value: &Value, keys: &[&str]) -> Value {
    Value::Object(value.as_object().into_iter().flatten().filter(|(k, _)| keys.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect())
}

/// `K` read from `value`: first from just the keys of each of `stages` in turn (the order the
/// handler reads them in, so the first refusal is the handler's), then from all of it.
fn staged<K: serde::de::DeserializeOwned, E: serde::de::Error>(value: &Value, stages: &[&[&str]]) -> Result<K, E> {
    read_stages::<K, E>(value, stages)?;
    super::path_de::deserialize_value(value).map_err(|e| E::custom(located(&e)))
}

/// What [`staged`] reads first: just the keys of each of `stages` in turn, for the first refusal.
fn read_stages<K: serde::de::DeserializeOwned, E: serde::de::Error>(value: &Value, stages: &[&[&str]]) -> Result<(), E> {
    for stage in stages {
        super::path_de::deserialize_value::<K>(&only(value, stage)).map_err(|e| E::custom(located(&e)))?;
    }
    Ok(())
}

/// The keys of `value` without `keys`.
fn without(mut value: Value, keys: &[&str]) -> Value {
    if let Some(object) = value.as_object_mut() {
        for key in keys {
            object.remove(*key);
        }
    }
    value
}

/// `key`'s value as `cmd::move_vector` reads it: `[x, y, z]` or `{x, y, z}` of numbers below 1e9
/// in size, with its message `key must contain three finite numbers` for anything else, `null`
/// included.
fn move_point_key<'de, D: Deserializer<'de>>(d: D, key: &str, coordinate: bool) -> Result<Option<Point3>, D::Error> {
    move_point_value::<D::Error>(Value::deserialize(d)?, key, coordinate)
}

fn move_point_value<E: serde::de::Error>(value: Value, key: &str, coordinate: bool) -> Result<Option<Point3>, E> {
    let mut one = serde_json::Map::new();
    one.insert(key.to_string(), value);
    crate::cmd::move_vector(&Value::Object(one), key, Vec3::ZERO, coordinate, "").map(|v| Some(Point3(v))).map_err(|e| E::custom(whole(refusal(e))))
}

macro_rules! move_point {
    ($name:ident, $key:literal, $coordinate:literal, $ty:ident) => {
        fn $name<'de, D: Deserializer<'de>>(d: D) -> Result<Option<$ty>, D::Error> {
            move_point_key(d, $key, $coordinate).map(|p| p.map(|p| $ty(p.0)))
        }
    };
}

move_point!(translate_key, "translate", true, Move3);

/// `occurrence.move`'s `translate`: three numbers, or three entries of which some are length
/// expressions (#8192). Whether the expressions work out is the handler's to say.
#[derive(Clone, Debug, PartialEq)]
pub enum MoveTranslate {
    Point(Point3),
    Exprs(PointExpr3),
}

fn move_translate_key<'de, D: Deserializer<'de>>(d: D) -> Result<Option<MoveTranslate>, D::Error> {
    let v = Value::deserialize(d)?;
    if matches!(&v, Value::Array(a) if a.len() == 3 && a.iter().any(Value::is_string)) {
        return PointExpr3::deserialize(&v)
            .map(|p| Some(MoveTranslate::Exprs(p)))
            .map_err(|_| D::Error::custom(whole("translate entries must be numbers or length expressions")));
    }
    move_point_value::<D::Error>(v, "translate", true).map(|p| p.map(MoveTranslate::Point))
}
move_point!(axis_key, "axis", false, Direction3);

/// `occurrence.move`'s `origin`, as `translate`: three numbers or length expressions (#8192).
fn move_origin_key<'de, D: Deserializer<'de>>(d: D) -> Result<Option<MoveTranslate>, D::Error> {
    let v = Value::deserialize(d)?;
    if matches!(&v, Value::Array(a) if a.len() == 3 && a.iter().any(Value::is_string)) {
        return PointExpr3::deserialize(&v)
            .map(|p| Some(MoveTranslate::Exprs(p)))
            .map_err(|_| D::Error::custom(whole("origin entries must be numbers or length expressions")));
    }
    move_point_value::<D::Error>(v, "origin", true).map(|p| p.map(MoveTranslate::Point))
}
move_point!(at_key, "at", true, Point3);
move_point!(point_key, "point", true, Point3);

/// A placement path as `placing::parent_path` and `component.move_bodies` read `parent_path`,
/// `component_path` and `from_path`: up to 64 occurrence ids (none is the design itself).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlacementPath(pub Vec<u64>);

impl<'de> Deserialize<'de> for PlacementPath {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d)?
            .as_array()
            .filter(|a| a.len() <= 64)
            .and_then(|a| a.iter().map(Value::as_u64).collect::<Option<Vec<_>>>())
            .map(PlacementPath)
            .ok_or_else(|| D::Error::custom("must list 0..64 occurrence ids"))
    }
}

impl JsonSchema for PlacementPath {
    fn schema_name() -> Cow<'static, str> {
        "PlacementPath".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "An exact placement path: up to 64 occurrence ids from the root down; empty for the design itself.",
            "type": "array",
            "items": {"type": "integer", "minimum": 0, "maximum": u64::MAX},
            "maxItems": 64
        })
    }
}

/// `component.revert_position`'s `occurrences`: 1 to 10000 occurrence ids.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OccurrenceIds(pub Vec<u64>);

impl<'de> Deserialize<'de> for OccurrenceIds {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d)?
            .as_array()
            .filter(|a| !a.is_empty() && a.len() <= 10_000)
            .and_then(|a| a.iter().map(Value::as_u64).collect::<Option<Vec<_>>>())
            .map(OccurrenceIds)
            .ok_or_else(|| D::Error::custom(whole("occurrences must list 1..10000 ids")))
    }
}

impl JsonSchema for OccurrenceIds {
    fn schema_name() -> Cow<'static, str> {
        "OccurrenceIds".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "1 to 10000 occurrence ids.",
            "type": "array",
            "items": {"type": "integer", "minimum": 0, "maximum": u64::MAX},
            "minItems": 1,
            "maxItems": 10000
        })
    }
}

/// `occurrence.move`'s `angle`: a number (radians) or an angle expression, which the handler
/// evaluates against the design's parameters.
#[derive(Clone, Debug, PartialEq)]
pub struct MoveAngle(pub Value);

impl<'de> Deserialize<'de> for MoveAngle {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            v @ (Value::Number(_) | Value::String(_)) => Ok(MoveAngle(v)),
            _ => Err(D::Error::custom(whole("angle must be a number or angle expression"))),
        }
    }
}

impl JsonSchema for MoveAngle {
    fn schema_name() -> Cow<'static, str> {
        "MoveAngle".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "An angle in radians (a number) or an angle expression such as \"30 deg\".", "type": ["number", "string"]})
    }
}

/// Which frame `occurrence.move` reads its move in: `local` or `world`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum MoveSpace {
    Local,
    World,
}

fn move_space<'de, D: Deserializer<'de>>(d: D) -> Result<Option<MoveSpace>, D::Error> {
    super::view_navigation::read_as(d, "space must be local or world")
}

/// `occurrence.move`'s `matrix`: 12 numbers (a row-major 3×4) or 16 (a 4×4), flat or as rows. The
/// parameters read it with `tolerance` (`matrix::rigid`), which refuses what isn't a rigid move.
#[derive(Clone, Debug, PartialEq)]
pub struct MatrixParam(pub Value);

impl<'de> Deserialize<'de> for MatrixParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d).map(MatrixParam)
    }
}

impl JsonSchema for MatrixParam {
    fn schema_name() -> Cow<'static, str> {
        "MoveMatrix".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let row = json!({"type": "array", "items": {"type": "number"}, "minItems": 4, "maxItems": 4});
        json_schema!({
            "description": "A rigid move as a row-major 3x4 (12 numbers) or 4x4 (16 numbers) matrix, flat or as 3 or 4 rows of 4.",
            "anyOf": [
                {"type": "array", "items": {"type": "number"}, "minItems": 12, "maxItems": 12},
                {"type": "array", "items": {"type": "number"}, "minItems": 16, "maxItems": 16},
                {"type": "array", "items": row, "minItems": 3, "maxItems": 4}
            ]
        })
    }
}

/// `matrix` of `occurrence.move` and `file.insert_step`: as [`MatrixParam`], and the translation
/// column (the last entry of each of the first three rows) may be length expressions that name
/// parameters (#8192), which the placed occurrence then follows.
#[derive(Clone, Debug, PartialEq)]
pub struct ExprMatrixParam(pub Value);

impl<'de> Deserialize<'de> for ExprMatrixParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d).map(ExprMatrixParam)
    }
}

impl JsonSchema for ExprMatrixParam {
    fn schema_name() -> Cow<'static, str> {
        "MoveMatrixExprs".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let n = json!({"type": "number"});
        let e = generator.subschema_for::<LengthExpr>();
        let row = json!({"type": "array", "prefixItems": [n, n, n, e], "items": false, "minItems": 4, "maxItems": 4});
        let last = json!({"type": "array", "items": n, "minItems": 4, "maxItems": 4});
        json_schema!({
            "description": "A rigid move as a row-major 3x4 (12 numbers) or 4x4 (16 numbers) matrix, flat or as 3 or 4 rows of 4. The translation column (the 4th entry of each of the first three rows) may be a number in mm or a length expression; one that names a parameter is kept, and the occurrence follows the parameter.",
            "anyOf": [
                {"type": "array", "prefixItems": [n, n, n, e, n, n, n, e, n, n, n, e], "items": false, "minItems": 12, "maxItems": 12},
                {"type": "array", "prefixItems": [n, n, n, e, n, n, n, e, n, n, n, e, n, n, n, n], "items": false, "minItems": 16, "maxItems": 16},
                {"type": "array", "prefixItems": [row, row, row, last], "items": false, "minItems": 3, "maxItems": 4}
            ]
        })
    }
}

/// `occurrence.move`'s `tolerance`, read only with `matrix`: a number above 0 and at most 1e-3.
#[derive(Clone, Debug, PartialEq)]
pub struct MatrixTolerance(pub Value);

impl<'de> Deserialize<'de> for MatrixTolerance {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d).map(MatrixTolerance)
    }
}

impl JsonSchema for MatrixTolerance {
    fn schema_name() -> Cow<'static, str> {
        "MatrixTolerance".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "A number above 0 and at most 0.001.", "type": "number", "exclusiveMinimum": 0, "maximum": 0.001})
    }
}

/// `occurrence.move`'s `base_transform`: the 4×4 matrix a move starts from, as the Browser's
/// drag passes it, in the layout of a placement's `transform` (4 columns of 4 numbers): finite,
/// affine (the fourth number of the first three columns is 0, of the last 1) and invertible.
#[derive(Clone, Debug, PartialEq)]
pub struct BaseTransform(pub solidcraft_doc::Mat);

impl<'de> Deserialize<'de> for BaseTransform {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        crate::cmd::base_transform(&Value::deserialize(d)?).map(BaseTransform).map_err(|message| D::Error::custom(whole(message)))
    }
}

impl JsonSchema for BaseTransform {
    fn schema_name() -> Cow<'static, str> {
        "BaseTransform".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let row = json!({"type": "array", "items": {"type": "number"}, "minItems": 4, "maxItems": 4});
        json_schema!({
            "description": "A 4x4 matrix as 4 columns of 4 numbers, as a placement's `transform` is given (the translation is the last column): finite, affine (the fourth number of the first three columns is 0, of the last column 1) and invertible.",
            "type": "array",
            "items": row,
            "minItems": 4,
            "maxItems": 4
        })
    }
}

macro_rules! wraps_keys {
    ($params:ident, $keys:ident, $name:literal) => {
        impl JsonSchema for $params {
            fn schema_name() -> Cow<'static, str> {
                $name.into()
            }
            fn json_schema(generator: &mut SchemaGenerator) -> Schema {
                $keys::json_schema(generator)
            }
        }
    };
}

fn occurrence_required(schema: &mut Schema) {
    require(schema, "occurrence");
}

fn component_and_bodies_required(schema: &mut Schema) {
    require(schema, "component");
    require(schema, "bodies");
}

fn component_and_sketches_required(schema: &mut Schema) {
    require(schema, "component");
    require(schema, "sketches");
}

fn occurrence_or_component_required(schema: &mut Schema) {
    schema.insert("anyOf".into(), json!([{"required": ["occurrence"]}, {"required": ["component"]}]));
}

fn drag_schema(schema: &mut Schema) {
    schema.insert("anyOf".into(), json!([{"required": ["occurrence"]}, {"required": ["path"]}]));
    // A move by `at` and `point`, or a turn by `rotate`: one or the other.
    schema.insert(
        "allOf".into(),
        json!([
            {"anyOf": [{"required": ["at", "point"]}, {"required": ["rotate"]}]},
            {"not": {"required": ["rotate", "at"]}},
            {"not": {"required": ["rotate", "point"]}}
        ]),
    );
}

fn move_schema(schema: &mut Schema) {
    require(schema, "occurrence");
    let mut pairs: Vec<Value> = ["translate", "axis", "angle", "origin"].map(|key| json!({"not": {"required": ["matrix", key]}})).into();
    for target in ["to", "to_matrix"] {
        for key in ["translate", "axis", "angle", "origin", "matrix", "base_transform"] {
            pairs.push(json!({"not": {"required": [target, key]}}));
        }
    }
    pairs.push(json!({"not": {"required": ["to", "to_matrix"]}}));
    for key in ["axis", "angle", "origin", "matrix", "to", "to_matrix", "base_transform", "keep_joints"] {
        pairs.push(json!({"not": {"required": ["until_contact", key]}}));
    }
    schema.insert("allOf".into(), Value::Array(pairs));
    schema.insert("dependentRequired".into(), json!({"until_contact": ["translate"]}));
}

/// `sketches` as `name_or_id_values` reads it (one name, or a list of names and ids, with its
/// messages), where `null`, `[]` and a missing key all get the handler's
/// `` `sketches` must list sketches ``.
fn sketch_names<'de, D: Deserializer<'de>>(d: D) -> Result<Option<SketchKeys>, D::Error> {
    // Each message starts with "must", so the check names the key in front, as the reader does.
    let keys = match Value::deserialize(d)? {
        Value::Null => Vec::new(),
        v @ Value::String(_) => vec![v],
        Value::Array(list) if list.len() > params::MAX_STRING_LIST => {
            return Err(D::Error::custom(format!("must list at most {} keys", params::MAX_STRING_LIST)));
        }
        Value::Array(list) => {
            if let Some((i, v)) = list.iter().enumerate().find(|(_, v)| !v.is_string() && !v.is_u64()) {
                return Err(D::Error::custom(format!("must list names or ids; the entry {} is {}", i + 1, params::json_brief(v))));
            }
            list
        }
        v => return Err(D::Error::custom(format!("must be a list of names or ids; it is {}", params::json_brief(&v)))),
    };
    if keys.is_empty() { Err(D::Error::custom(whole("`sketches` must list sketches"))) } else { Ok(Some(SketchKeys(keys))) }
}

/// The sketches' keys, each a name or an id as given (not serialized, so the schema keeps no
/// `null` default).
#[derive(Debug)]
pub struct SketchKeys(pub Vec<Value>);

fn sketch_names_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "The sketches: one name, or a list of 1 to 10000 names and ids. A number is an id; a string is an exact name, then an id.",
        "anyOf": [
            {"type": "string"},
            {"type": "array", "items": {"anyOf": [{"type": "string"}, {"type": "integer", "minimum": 0}]}, "minItems": 1, "maxItems": params::MAX_STRING_LIST}
        ]
    })
}

/// One occurrence move in explicit [`CapturePositionParams::moves`] (used by `timeline.redefine`).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CapturedMoveParam {
    /// The occurrence, by id.
    pub occurrence: u64,
    /// Frame for `translate` and `rotate_axis`: `local` (default) or `world`.
    #[serde(default)]
    pub space: Option<MoveSpace>,
    /// Translation [x, y, z] as length numbers (design unit) or expressions.
    #[serde(default)]
    pub translate: Option<[LengthExpr; 3]>,
    /// Optional rotation pivot [x, y, z] as length numbers or expressions.
    #[serde(default)]
    pub origin: Option<[LengthExpr; 3]>,
    /// Optional rotation axis `[x, y, z]` (default `[0, 0, 1]`).
    #[serde(default)]
    pub rotate_axis: Option<Direction3>,
    /// Optional rotation angle (degrees if numeric, or angle expression like `"30 deg"`).
    #[serde(default)]
    pub angle: Option<AngleExpr>,
    /// Optional column-major 4×4 pure rotation matrix (`col 3 == [0, 0, 0, 1]`).
    #[serde(default)]
    pub rotation: Option<[[f64; 4]; 4]>,
    /// Optional placement path from root to `occurrence` for nested `world` moves.
    #[serde(default)]
    pub path: Option<OccurrencePath>,
}

/// One non-rigid joint snapshot in explicit [`CapturePositionParams::joints`] (used by `timeline.redefine`).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CapturedJointParam {
    /// The non-rigid joint, by id.
    pub joint: u64,
    /// Captured DOF values (mm for translations, radians for angles).
    #[serde(default)]
    pub values: Vec<f64>,
    /// Optional expressions per DOF.
    #[serde(default)]
    pub exprs: Vec<Option<String>>,
}

/// Make every pending occurrence move a timeline `CapturePosition` feature and save every moving
/// joint's current values for Revert Position, or record explicit moves and joints (`timeline.redefine`).
/// The exploded view is shown, never captured: it stays shown, and the design keeps its placements.
#[derive(Debug, Default, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct CapturePositionParams {
    /// Explicit occurrence moves to record instead of draining pending moves.
    #[serde(default)]
    pub moves: Option<Vec<CapturedMoveParam>>,
    /// Explicit non-rigid joint snapshots to record instead of reading current joints.
    #[serde(default)]
    pub joints: Option<Vec<CapturedJointParam>>,
    /// Optional timeline feature name.
    #[serde(default)]
    pub name: Option<String>,
    /// Whether to add a Capture Position entry to the timeline (default true). `false` keeps every
    /// pending move as the component's placement, with no entry. A move that follows a parameter
    /// stays pending then: only an entry keeps what it follows.
    #[serde(default)]
    pub timeline: Option<bool>,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// What `component.capture_position` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CapturePositionResult {
    /// How many pending moves became the occurrences' placements.
    pub captured: usize,
    /// How many joints had their current values saved, for Revert Position to put back.
    pub joints: usize,
    /// The timeline feature created, when at least one move or joint was captured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feature: Option<u64>,
    /// With `timeline: false`: how many moves stay pending because they follow a parameter.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub pending: usize,
    /// The occurrences whose move was not kept, by name: the joints put them back where they hold
    /// them. Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reverted: Vec<String>,
    /// With `reverted`: what to change instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Drop pending occurrence moves, putting the occurrences back where they were captured. Without
/// `occurrences`, the joints also go back to the values Capture Position saved, clamped to their
/// limits. One undo step, not a history step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct RevertPositionParams {
    /// The occurrences to put back, by id. Default: every one with a pending move.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OccurrenceIds")]
    pub occurrences: Option<OccurrenceIds>,
}

/// What `component.revert_position` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RevertPositionResult {
    /// How many pending moves were dropped.
    pub reverted: usize,
    /// How many joints went back to the values Capture Position saved (clamped to their
    /// limits). Only when every occurrence is reverted (no `occurrences`).
    pub joints: usize,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Ground a placement, or let it go (a grounded part stays where it is when joints move
/// things). Without `grounded` it toggles.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = occurrence_required)]
pub struct GroundParams {
    // Optional in the type and required in the schema (`occurrence_required`).
    /// The occurrence, by id or name.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OccurrenceRef")]
    pub occurrence: Option<OccurrenceRef>,
    /// The occurrence's exact placement, as occurrence ids from the top of the design (1 to 64),
    /// ending in `occurrence`. It is only checked.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OccurrencePath")]
    pub path: Option<OccurrencePath>,
    /// `true` grounds it, `false` frees it. Default: toggle.
    #[serde(default)]
    pub grounded: Option<bool>,
}

/// What `occurrence.ground` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GroundResult {
    /// The occurrence, by id.
    pub occurrence: u64,
    /// Whether it is grounded now.
    pub grounded: bool,
    /// The resulting placement within its parent, in the design's column-major matrix form.
    pub transform: [[f64; 4]; 4],
    /// Names of occurrences whose world placement changed in the solve (their first path when
    /// nested in a component placed more than once). Empty also when already correctly placed.
    pub moved: Vec<String>,
    /// Joint errors and conflicts from the assembly-wide solve, including unrelated joints.
    /// Degrees of freedom and the fixed-occurrence list are omitted.
    #[serde(flatten)]
    pub solved: super::joints::SolveReport,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

fn occurrence_and_name_required(schema: &mut Schema) {
    require(schema, "occurrence");
    require(schema, "name");
}

/// Rename one placement of a component. The component and its other placements keep their names.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = occurrence_and_name_required)]
pub struct RenameOccurrenceParams {
    // Optional in the type and required in the schema (`occurrence_and_name_required`).
    /// The occurrence, by id or name.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OccurrenceRef")]
    pub occurrence: Option<OccurrenceRef>,
    /// The new name. One another placement or component has takes the next free number:
    /// `Left (2)`. A bare number or `root` is refused, as commands read those as ids.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentName")]
    pub name: Option<ComponentName>,
}

/// What `occurrence.rename` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RenameOccurrenceResult {
    /// The occurrence, by id.
    pub occurrence: u64,
    /// Its name now, trimmed, with the number it took when the name was another's.
    pub name: String,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Place a component again (Paste as an instance): a new occurrence of the same component, which
/// shares its contents, at the selected placement's transform (pending moves included) moved by
/// `translate`. Give the `occurrence` to copy, or the `component`.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = occurrence_or_component_required)]
pub struct CopyKeys {
    // `occurrence` or `component` is needed: optional in the type and required in the schema
    // (`occurrence_or_component_required`), so that the handler's message is what a caller sees.
    /// The placement to copy, by id or name. When given, `component` is not read.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OccurrenceRef")]
    pub occurrence: Option<OccurrenceRef>,
    /// The component to place again, by id or name: its first placement is copied. Read only
    /// without `occurrence`.
    #[serde(default, deserialize_with = "component", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentRef")]
    pub component: Option<ComponentRef>,
    /// The placement's exact path, as occurrence ids from the top of the design (1 to 64),
    /// ending in the placement copied. Needed for a placement inside a component placed more
    /// than once, with `in_place`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OccurrencePath")]
    pub path: Option<OccurrencePath>,
    /// The component the copy goes in, by id or name. Default: the copied placement's parent.
    #[serde(default, deserialize_with = "parent", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentRef")]
    pub parent: Option<ComponentRef>,
    /// Move the copy by this much, in mm (up to 1e9). Default: no move.
    #[serde(default, deserialize_with = "translate_key", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Move3")]
    pub translate: Option<Move3>,
    /// `false`: the copy has the selected transform within its parent. `true`: it sits where the
    /// selected placement is in the world, and `translate` is along the world axes. Default:
    /// `false`.
    #[serde(default)]
    pub in_place: Option<bool>,
    /// With `in_place: true`: the placement of `parent` to place the copy by, as occurrence ids
    /// from the top (up to 64; none is the design). A parent placed more than once puts the copy
    /// in every instance. Default: the parent's only placement, else the active one. Read only
    /// with `in_place: true`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PlacementPath")]
    pub parent_path: Option<PlacementPath>,
}

/// `occurrence.copy`'s parameters: [`CopyKeys`], with `component` read only without `occurrence`
/// and `parent_path` only with `in_place: true`, as the handler reads them.
#[derive(Debug)]
pub struct CopyParams(pub CopyKeys);

impl<'de> Deserialize<'de> for CopyParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let mut value = Value::deserialize(d)?;
        if value.get("occurrence").is_some() {
            value = without(value, &["component"]);
        }
        if value.get("in_place").and_then(Value::as_bool) != Some(true) {
            value = without(value, &["parent_path"]);
        }
        staged(&value, &[&["occurrence", "component"], &["path"], &["parent"], &["translate"]]).map(CopyParams)
    }
}

wraps_keys!(CopyParams, CopyKeys, "CopyParams");

/// What `occurrence.copy` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CopyResult {
    /// The new placement, by id.
    pub occurrence: u64,
    /// The welds made along with it, by number: those wholly between its parts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub welds: Vec<String>,
    /// What was told while those welds were built, and each one left out with why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub weld_notes: Vec<String>,
    /// The component it places, by id.
    pub component: u64,
    /// When a Combine had used up a body of the part, tools not kept: the new placement places a
    /// copy of the part of its own instead (then `occurrence` and `component` are the copy's), and
    /// why. Left out otherwise.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub independent: Vec<IndependentPlacement>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A part placed again after a Combine used up one of its bodies, tools not kept. Placed again,
/// the part would lose that body at every placement, and the Combine refuses that. So the new
/// placements place a copy of the part of its own, made as Paste New makes it: the part as it is
/// shown, without that body, unlinked from it. The Combine keeps the placement it used.
#[derive(Debug, Serialize, JsonSchema)]
pub struct IndependentPlacement {
    /// The part placed again.
    pub part: String,
    /// The copy of its own that the new placements place, unlinked from `part`.
    pub copy: String,
    /// The copy, by component id.
    pub component: u64,
    /// The Combine that used up a body of `part`.
    pub combine: String,
    /// The body it used up.
    pub body: String,
}

/// Paste New: an independent copy of a component, with its nested components, features, bodies,
/// materials, styles, joints and motion, placed at the source placement's transform (pending
/// moves included) moved by `translate`. Unlike `occurrence.copy`, the copy shares nothing with
/// the original. A body reassigned from outside becomes base geometry; links kept to outside
/// things and joints omitted at the boundary are listed in `notices`.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = component_required)]
pub struct PasteNewKeys {
    // Optional in the type and required in the schema (`component_required`).
    /// The component to copy, by id or name (not the design).
    #[serde(default, deserialize_with = "component", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentRef")]
    pub component: Option<ComponentRef>,
    /// The source placement, by id or name; it must place `component`. Default: the component's
    /// first placement.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OccurrenceRef")]
    pub occurrence: Option<OccurrenceRef>,
    /// The source placement's exact path, as occurrence ids from the top of the design (1 to 64),
    /// ending in the placement copied.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OccurrencePath")]
    pub path: Option<OccurrencePath>,
    /// The component the copy goes in, by id or name. Default: the source placement's parent. It
    /// may not be the component or one inside it.
    #[serde(default, deserialize_with = "parent", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentRef")]
    pub parent: Option<ComponentRef>,
    /// Move the copy by this much, in mm (up to 1e9). Default: no move.
    #[serde(default, deserialize_with = "translate_key", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Move3")]
    pub translate: Option<Move3>,
    /// `false`: the copy has the source transform within its parent. `true`: it sits where the
    /// source placement is in the world, and `translate` is along the world axes. Default:
    /// `false`.
    #[serde(default)]
    pub in_place: Option<bool>,
    /// With `in_place: true`: the placement of `parent` to place the copy by, as occurrence ids
    /// from the top (up to 64; none is the design). Read only with `in_place: true`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PlacementPath")]
    pub parent_path: Option<PlacementPath>,
}

/// `component.paste_new`'s parameters: [`PasteNewKeys`], with `parent_path` read only with
/// `in_place: true`, as the handler reads it.
#[derive(Debug)]
pub struct PasteNewParams(pub PasteNewKeys);

impl<'de> Deserialize<'de> for PasteNewParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let mut value = Value::deserialize(d)?;
        if value.get("in_place").and_then(Value::as_bool) != Some(true) {
            value = without(value, &["parent_path"]);
        }
        let first: &[&str] = if value.get("occurrence").is_some() { &["occurrence", "path"] } else { &["occurrence"] };
        staged(&value, &[&["component"], first, &["translate"], &["parent"], &["path"]]).map(PasteNewParams)
    }
}

wraps_keys!(PasteNewParams, PasteNewKeys, "PasteNewParams");

/// What `component.paste_new` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PasteNewResult {
    /// The copy of the component, by id.
    pub component: u64,
    /// Its placement, by id.
    pub occurrence: u64,
    /// The new features, by id.
    pub features: Vec<u64>,
    /// How many components were made: the copy and what is inside it.
    pub components: usize,
    /// How many bodies the copy has.
    pub bodies: usize,
    /// The bodies copied as frozen geometry (their features stay with the original).
    pub frozen_bodies: Vec<String>,
    /// What was left behind or kept pointing outside the copy: links to bodies, sketches, planes,
    /// parameters and features outside it, and joints and motion across its boundary.
    pub notices: Vec<String>,
    /// The welds made along with it, by number: those wholly between its parts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub welds: Vec<String>,
    /// What was told while those welds were built, and each one left out with why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub weld_notes: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Move an occurrence: by `translate`, or turned by `angle` about `axis` through `origin`, or by
/// a rigid `matrix` instead of those. Nested occurrences' definitions stay shared. A grounded
/// occurrence refuses unless `move_grounded` is true. When joints hold it to something fixed and
/// put it back, the reply says so (`reverted`).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = move_schema)]
pub struct MoveKeys {
    // Optional in the type and required in the schema (`move_schema`).
    /// The occurrence, by id or name.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OccurrenceRef")]
    pub occurrence: Option<OccurrenceRef>,
    /// The occurrence's exact placement, as occurrence ids from the top of the design (1 to 64),
    /// ending in `occurrence`. Needed with `space: world` for a placement inside a component
    /// placed more than once.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OccurrencePath")]
    pub path: Option<OccurrencePath>,
    /// The frame of the move: `local` is the parent's (the placement's own), `world` is world
    /// coordinates. Default: `local`.
    #[serde(default, deserialize_with = "move_space", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "MoveSpace")]
    pub space: Option<MoveSpace>,
    /// Move by this much, in mm: numbers or length expressions. An occurrence moved by
    /// expressions that name parameters keeps them and moves with them. Default: no move. Not with
    /// `matrix`.
    #[serde(default, deserialize_with = "move_translate_key", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PointExpr3")]
    pub translate: Option<MoveTranslate>,
    /// The axis to turn about, not zero when `angle` is. Default: Z. Not with `matrix`.
    #[serde(default, deserialize_with = "axis_key", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Direction3")]
    pub axis: Option<Direction3>,
    /// The turn about `axis`: radians, or an angle expression. Default: 0. Not with `matrix`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "MoveAngle")]
    pub angle: Option<MoveAngle>,
    /// The point the turn is about, in mm, numbers or length expressions (kept when they name
    /// parameters, as `translate`'s are). Default: the origin. Not with `matrix`.
    #[serde(default, deserialize_with = "move_origin_key", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PointExpr3")]
    pub origin: Option<MoveTranslate>,
    /// A rigid move instead of `translate`, `axis`, `angle` and `origin`: a rotation and a
    /// translation. One that is a rotation only up to `tolerance` is made exact; a scale, shear or
    /// mirror is refused. Its translation column may be length expressions (#8192).
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ExprMatrixParam")]
    pub matrix: Option<ExprMatrixParam>,
    /// Absolute placement (#12150): where the occurrence goes in `space`, not a move. Not with
    /// `translate`, `axis`, `angle`, `origin`, `matrix`, `to_matrix` or `base_transform`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub to: Option<MoveTo>,
    /// Absolute placement as a rigid matrix, in the form `matrix` takes: where the occurrence goes
    /// in `space`, not a move. Not with `translate`, `axis`, `angle`, `origin`, `matrix`, `to` or
    /// `base_transform`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "MatrixParam")]
    pub to_matrix: Option<MatrixParam>,
    /// With `matrix` or `to_matrix`: the largest accepted |RᵀR − I| per entry. Default: 1e-9.
    /// Read only with those.
    #[serde(default)]
    pub tolerance: Option<MatrixTolerance>,
    /// `true` makes the move the occurrence's placement now; `false` keeps it pending until
    /// `component.capture_position`. Default: `true`.
    #[serde(default)]
    pub capture: Option<bool>,
    /// `true` moves a grounded occurrence, which stays grounded. Default: `false`, which refuses.
    #[serde(default)]
    pub move_grounded: Option<bool>,
    /// `true` keeps the joints that hold the occurrence (#24112): its rigid joints are changed in
    /// place (same names, same partners) to hold it where the move puts it, as `joint.edit`'s
    /// `translate_world` would. A move by translation only; a joint that is not a plain rigid one
    /// toward the fixed parts refuses the move (what the part carries follows it). An offset that
    /// follows an expression keeps it, with the shift added to it. One undo step.
    /// Default: `false` (the joints put it back, `reverted`).
    #[serde(default)]
    pub keep_joints: Option<bool>,
    /// The transform the move starts from, in place of the occurrence's current one (what a drag
    /// in the Browser passes).
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "BaseTransform")]
    pub base_transform: Option<BaseTransform>,
    /// Stop at contact (#32341): `translate` gives the direction and the longest travel, and the
    /// occurrence moves along it only as far as it can before one of its bodies comes within
    /// `clearance` of another body, found on each moving body's exact swept volume, so nothing is
    /// passed through. A body it touches, or is within `clearance` of, where it starts stops it
    /// only where the move brings them closer, so it can slide along that body or away from it; a
    /// body it overlaps where it starts does not stop it, so a plug partly in its socket can be
    /// pushed home. Expressions
    /// in `translate` are not kept. A translation only, captured: not with `axis`, `angle`,
    /// `origin`, `matrix`, `to`, `to_matrix`, `base_transform`, `keep_joints` or
    /// `capture: false`. The reply's `until_contact` says how far it moved and what stopped it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub until_contact: Option<UntilContact>,
}

/// `until_contact.tolerance`: above 0 and at most 1 mm.
fn until_contact_tolerance(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["number", "null"], "exclusiveMinimum": 0, "maximum": 1})
}

/// `occurrence.move`'s `until_contact`: what the occurrence stops at.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UntilContact {
    /// The bodies or occurrences (ids or names) it may meet. Default: every other solid body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub against: Option<StringList>,
    /// Stop this far short of touching, in mm. Default: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 0.0, max = 1e6))]
    pub clearance: Option<f64>,
    /// How close to the stop the move ends, in mm: it ends on the clear side, at most this far
    /// from it. Above 0, at most 1. Default: 0.01.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "until_contact_tolerance")]
    pub tolerance: Option<f64>,
}

/// `occurrence.move`'s `to`: a placement as a position and a turn about an axis through it.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveTo {
    /// Where the occurrence's origin goes, in mm.
    pub position: Point3,
    /// The axis of its turn from the frame's axes. Default: Z.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub axis: Option<Direction3>,
    /// The turn about `axis`: radians, or an angle expression. Default: 0.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    pub angle: Option<MoveAngle>,
}

/// `occurrence.move`'s parameters: [`MoveKeys`], read as the handler reads them: with `matrix`,
/// `translate`, `axis`, `angle` and `origin` are refused and `tolerance` is read; without it,
/// `tolerance` is not.
#[derive(Debug)]
pub struct MoveParams(pub MoveKeys);

impl<'de> Deserialize<'de> for MoveParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let mut value = Value::deserialize(d)?;
        let absolute = ["to", "to_matrix"].into_iter().filter(|k| value.get(*k).is_some()).collect::<Vec<_>>();
        if let Some(key) = absolute.first() {
            if absolute.len() > 1 {
                return Err(D::Error::custom(whole("give either to or to_matrix, not both")));
            }
            if let Some(k) = ["translate", "axis", "angle", "origin", "matrix", "base_transform"].into_iter().find(|k| value.get(*k).is_some()) {
                return Err(D::Error::custom(whole(format!("give either {key} or {k}, not both"))));
            }
            if *key == "to_matrix" {
                let tolerance = crate::cmd::matrix_tolerance(&value, "").map_err(|e| D::Error::custom(whole(refusal(e))))?;
                crate::cmd::rigid_matrix(value.get("to_matrix").unwrap_or(&Value::Null), tolerance, "")
                    .map_err(|e| D::Error::custom(whole(refusal(e))))?;
                return staged(&value, &[&["occurrence"], &["space"], &["path"]]).map(MoveParams);
            }
            value = without(value, &["tolerance"]);
            return staged(&value, &[&["occurrence"], &["to"], &["space"], &["path"]]).map(MoveParams);
        }
        if value.get("matrix").is_some() {
            read_stages::<MoveKeys, D::Error>(&value, &[&["occurrence"]])?;
            if let Some(key) = ["translate", "axis", "angle", "origin"].into_iter().find(|k| value.get(*k).is_some()) {
                return Err(D::Error::custom(whole(format!("give either matrix or {key}, not both"))));
            }
            let tolerance = crate::cmd::matrix_tolerance(&value, "").map_err(|e| D::Error::custom(whole(refusal(e))))?;
            // The translation column may be length expressions (#8192); the handler evaluates them.
            let (numbers, _) = crate::cmd::matrix_with_exprs(value.get("matrix").unwrap_or(&Value::Null), |_| Ok(0.0), "")
                .map_err(|e| D::Error::custom(whole(refusal(e))))?;
            crate::cmd::rigid_matrix(&numbers, tolerance, "").map_err(|e| D::Error::custom(whole(refusal(e))))?;
            return staged(&value, &[&["space"], &["path"]]).map(MoveParams);
        }
        value = without(value, &["tolerance"]);
        staged(&value, &[&["occurrence"], &["translate"], &["axis"], &["angle"], &["origin"], &["space"], &["path"]]).map(MoveParams)
    }
}

wraps_keys!(MoveParams, MoveKeys, "MoveParams");

/// What `occurrence.move` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MoveResult {
    /// The occurrence, by id.
    pub occurrence: u64,
    /// Its placement in its parent now, as a 4×4 matrix (its pending one with `capture: false`).
    pub transform: [[f64; 4]; 4],
    /// Whether the move is pending, not captured.
    pub pending: bool,
    /// Present, and `true`, when joints hold the occurrence to something fixed and put it back:
    /// `transform` is where it is.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reverted: bool,
    /// With `reverted`, or for a pending move that the joints will not keep: the joint that holds the
    /// occurrence and what to change instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// When `angle` or `to.angle` was a plain number: that it was read as radians, the turn in
    /// degrees, and how to give degrees instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle_note: Option<String>,
    /// With `until_contact`: how far the occurrence moved and what stopped it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until_contact: Option<UntilContactResult>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `occurrence.move` with `until_contact` did.
#[derive(Debug, Serialize, JsonSchema)]
pub struct UntilContactResult {
    /// How far it moved along `translate`, in mm: 0 when joints put it back (`reverted`).
    pub travel_mm: f64,
    /// The length of `translate`: the longest it could have moved, in mm.
    pub requested_mm: f64,
    /// The pair it stopped at: a body of the occurrence (`a`) and the body it met (`b`). `null`
    /// when it met nothing and moved the whole of `translate`.
    pub stopped_by: Option<BodyPair>,
    /// Pairs touching, or within `clearance`, where it started: they stopped it only where the
    /// move brought them closer.
    pub touching_at_start: Vec<BodyPair>,
    /// Pairs overlapping where it started: they did not stop it.
    pub overlapping_at_start: Vec<BodyPair>,
    /// Pairs whose distance could not be measured (a mesh or open body): they did not stop it.
    pub unchecked: Vec<BodyPair>,
}

/// Two bodies, by world name.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BodyPair {
    pub a: String,
    pub b: String,
}

/// Drag a placement by `point - at`, in world coordinates, and capture its position: the grabbed
/// point `at` goes to `point`. Any chain of joints it is in that is joined to nothing grounded
/// moves with it; other pending moves stay pending; shared definitions move in all their
/// placements. Grounded parts and parts that joints hold to something fixed are refused
/// (`joint.reach` moves those).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = drag_schema)]
pub struct DragKeys {
    // `occurrence` or `path` is needed, and `at` and `point` both: optional in the type and
    // required in the schema (`drag_schema`), so that the handler's message is what a caller sees.
    /// The placement, by id or name. Without it, `path` names the placement.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OccurrenceRef")]
    pub occurrence: Option<OccurrenceRef>,
    /// The placement's exact path, as occurrence ids from the top of the design (1 to 64); with
    /// `occurrence` it must end in it.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OccurrencePath")]
    pub path: Option<OccurrencePath>,
    /// The grabbed point on the placement, in world coordinates (mm).
    #[serde(default, deserialize_with = "at_key", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Point3")]
    pub at: Option<Point3>,
    /// Where that point goes, in world coordinates (mm).
    #[serde(default, deserialize_with = "point_key", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Point3")]
    pub point: Option<Point3>,
    /// Turn the placement instead of moving it by `point - at` (Assemble mode's Alt + left
    /// drag): by `angle` radians about the world line through `origin` along `axis`. Not with
    /// `at` and `point`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "DragRotate")]
    pub rotate: Option<DragRotate>,
    /// Reply `continuous`, for a drag that goes on over several calls (the viewport's). It
    /// changes nothing else. Default: `false`.
    #[serde(default)]
    pub continuous: Option<bool>,
}

/// The turn a drag made, as its reply gives it back.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DragTurned {
    /// A point on the line turned about, in world coordinates (mm).
    pub origin: [f64; 3],
    /// The line's direction, in world coordinates.
    pub axis: [f64; 3],
    /// How far it turned, in radians (right-handed about `axis`).
    pub angle: f64,
}

/// `occurrence.drag`'s `rotate`: a turn about a world line.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DragRotate {
    /// A point on the line turned about, in world coordinates (mm).
    pub origin: Point3,
    /// The line's direction, in world coordinates; its largest component above 1e-9 and below 1e150.
    pub axis: Direction3,
    /// How far to turn, in radians (right-handed about `axis`).
    pub angle: f64,
}

/// `occurrence.drag`'s parameters: [`DragKeys`], read as the handler reads them: `path` stands
/// for `occurrence` when it is missing, and `at` and `point` are asked for together.
#[derive(Debug)]
pub struct DragParams(pub DragKeys);

impl<'de> Deserialize<'de> for DragParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(d)?;
        if value.is_object() {
            if value.get("occurrence").is_none() && value.get("path").is_none_or(|path| OccurrencePath::deserialize(path).is_err()) {
                return Err(D::Error::custom(whole("give `occurrence` or `path` (1..64 occurrence ids)")));
            }
            read_stages::<DragKeys, D::Error>(&value, &[&["occurrence", "path"]])?;
            if value.get("rotate").is_some() {
                if value.get("at").is_some() || value.get("point").is_some() {
                    return Err(D::Error::custom(whole("give either `rotate` or `at` and `point`, not both")));
                }
            } else if value.get("at").is_none() || value.get("point").is_none() {
                return Err(D::Error::custom(whole("`at` and `point` must both be given")));
            }
        }
        staged(&value, &[&["at"], &["point"], &["rotate"]]).map(DragParams)
    }
}

wraps_keys!(DragParams, DragKeys, "DragParams");

/// What `occurrence.drag` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DragResult {
    /// The placement dragged, by id.
    pub occurrence: u64,
    /// Its exact path.
    pub path: Vec<u64>,
    /// The occurrences moved: it first, then those a chain of joints carries with it.
    pub moved: Vec<u64>,
    /// How far they moved, `point - at` (mm); zero for a turn.
    pub translate: [f64; 3],
    /// The turn given as `rotate`, when the call turned the placement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotate: Option<DragTurned>,
    /// What the call gave as `continuous`.
    pub continuous: bool,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Measure an occurrence where its placement puts it, in world coordinates, with what is inside
/// it unless `descendants` is false: material-aware mass and centre of mass, and volume, density
/// and inertia for closed, consistently oriented bodies, with totals and principal moments.
/// Pending moves are included. The design is not changed.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = occurrence_required)]
pub struct OccurrencePropertiesParams {
    // Optional in the type and required in the schema (`occurrence_required`).
    /// The occurrence, by id or name.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OccurrenceRef")]
    pub occurrence: Option<OccurrenceRef>,
    /// The occurrence's exact placement, as occurrence ids from the top of the design (1 to 64),
    /// ending in `occurrence`. Needed when it is nested under several instances.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OccurrencePath")]
    pub path: Option<OccurrencePath>,
    /// Include the placements inside it. Default: `true`.
    #[serde(default, deserialize_with = "descendants_flag", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub descendants: Option<bool>,
    /// A point or an axis to give the total moment of inertia about too (`total.inertia_about`).
    #[serde(default, deserialize_with = "about", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<About>")]
    pub about: Option<About>,
    /// Other placements measured together with this one (at most 256), each as occurrence ids
    /// from the top of the design: `bodies` and `total` then cover them all, and `placements`
    /// has a row for each. A placement inside another of them is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub with: Option<Vec<OccurrencePath>>,
}

/// One of the placements `occurrence.properties` measured together (`with`): what its bodies
/// add to the totals.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PlacementRow {
    /// The occurrence, by id.
    pub occurrence: u64,
    /// Its placement, as occurrence ids from the top.
    pub path: Vec<u64>,
    /// Its name.
    pub name: Option<String>,
    /// How many bodies were measured under it.
    pub body_count: usize,
    /// The mass of its closed bodies (g).
    pub mass_g: f64,
    /// The volume of its closed bodies (mm³).
    pub volume_mm3: f64,
    /// The area of all its bodies (mm²).
    pub area_mm2: f64,
}

/// Where an occurrence sits in one frame, in the forms `occurrence.move` takes.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PlacementPose {
    /// Its origin, in mm.
    pub position: [f64; 3],
    /// The unit axis of its turn from the frame's axes. No turn: +Z.
    pub axis: [f64; 3],
    /// The turn about `axis`, in degrees, from 0 to 180.
    pub angle_deg: f64,
    /// The same placement as three rows of four: the rotation, with the translation in the last
    /// column of each row.
    pub matrix: [[f64; 4]; 3],
}

/// Where an occurrence sits: in its parent component and in the world.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OccurrencePlacement {
    /// Its own placement, in the component it is placed in.
    pub in_parent: PlacementPose,
    /// Its placement in the world: every placement above it applied.
    pub world: PlacementPose,
}

/// What `occurrence.properties` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OccurrencePropertiesResult {
    /// The occurrence, by id.
    pub occurrence: u64,
    /// Its name.
    pub name: Option<String>,
    #[serde(flatten)]
    pub properties: PhysicalProperties,
    /// Where it sits, in its parent and in the world, pending moves included.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<OccurrencePlacement>,
    /// With `with`: one row per placement measured, this one first. Left out otherwise.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub placements: Vec<PlacementRow>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Move bodies into another component, keeping them where they are in the world. All or
/// nothing, one undo step; refused while the timeline is rolled back.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = component_and_bodies_required)]
pub struct MoveBodiesParams {
    // Optional in the type and required in the schema (`component_and_bodies_required`).
    /// The bodies, by name.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "DefinitionBodies")]
    pub bodies: Option<DefinitionBodies>,
    /// The component they go to, by id or name.
    #[serde(default, deserialize_with = "component", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentRef")]
    pub component: Option<ComponentRef>,
    /// The placement of that component to place them by, as occurrence ids from the top (up to
    /// 64). A component placed more than once gets them in every instance. Default: its only
    /// placement, else the active one.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PlacementPath")]
    pub component_path: Option<PlacementPath>,
    /// The placement of their component they move from, as occurrence ids from the top (up to
    /// 64). Default: its only placement, else its first, where its bodies have their own names.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PlacementPath")]
    pub from_path: Option<PlacementPath>,
}

/// What `component.move_bodies` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MoveBodiesResult {
    /// The bodies that moved.
    pub bodies: Vec<String>,
    /// The component they went to, by id.
    pub component: u64,
    /// The Body Transfer features that moved them, by id, in the order of `bodies`.
    pub features: Vec<u64>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Move sketches into another component. They keep their own coordinates (`component.move_features`
/// keeps them where they are in the world), except that a sketch on an exactly attached face
/// stays where it is on the face.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = component_and_sketches_required)]
pub struct MoveSketchesParams {
    // Optional in the type and required in the schema (`component_and_sketches_required`): left
    // out, `null` or empty, the handler refuses the call with its own message.
    #[serde(default, deserialize_with = "sketch_names")]
    #[schemars(schema_with = "sketch_names_schema")]
    pub sketches: Option<SketchKeys>,
    /// The component they go to, by id or name.
    #[serde(default, deserialize_with = "component", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ComponentRef")]
    pub component: Option<ComponentRef>,
}

/// What `component.move_sketches` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MoveSketchesResult {
    /// The sketches that moved, by feature id.
    pub sketches: Vec<u64>,
    /// The component they went to, by id.
    pub component: u64,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Mirror components across a plane. Each occurrence is placed again as its mirror image, as
/// the same part (`as: instance`, for a part symmetric about one of its own mid-planes) or as a
/// new opposite-hand part (`as: opposite_hand`). A placement is a rigid move: the mirror image
/// is placed as the reflection across the plane followed by the part's own reflection in its
/// mid-plane, which shows the mirror image exactly. The mirrored occurrence follows its source
/// and the plane until either is deleted (unless `follow` is false). Joints of the source are
/// not copied. Never opens a dialog.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MirrorComponentsParams {
    /// What to mirror: occurrence names (`Bracket:2`) or ids, or component names or ids (their
    /// first occurrence), each as text (an id as `"17"`). Not the design's root.
    pub components: StringList,
    /// The mirror plane, in world coordinates: XY, XZ, YZ (or Top, Front, Right), a construction
    /// plane's name or id (followed when it changes), `{origin, normal}` or
    /// `{origin, x_dir, y_dir}` (origin coordinates may be length expressions, followed when
    /// their parameters change).
    pub plane: MirrorPlane,
    /// What the mirror makes. `instance`: a new occurrence of the same component, refused for a
    /// part that is not symmetric about one of its own X, Y or Z mid-planes unless `symmetry`
    /// names one. `opposite_hand`: a new component named `<name> (mirror)`, its bodies the
    /// source's own bodies mirrored in the part's own frame (a Mirror feature in it, rebuilt
    /// when the source's features change), placed so it is the exact mirror image; a component
    /// that holds other components is refused. Default: instance.
    #[serde(default, rename = "as", deserialize_with = "mirror_as", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "MirrorAsSchema")]
    pub as_: Option<MirrorAs>,
    /// The part's own mid-plane (through the middle of its box, square to its own X, Y or Z
    /// axis; case ignored) that the placement reflects it in. `auto` (the default): for an
    /// instance, the one of these the part is symmetric about, the one most square to the
    /// mirror plane first; for an opposite hand, the one most square to the mirror plane.
    #[serde(default, deserialize_with = "mirror_symmetry", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "MirrorSymmetrySchema")]
    pub symmetry: Option<Option<usize>>,
    /// Keep each mirrored occurrence at the mirror image of its source as the source moves and
    /// the plane changes; a following occurrence is not moved on its own. False places it once.
    /// Default: true.
    #[serde(default)]
    pub follow: Option<bool>,
}

pub(crate) fn mirror_as<'de, D: Deserializer<'de>>(d: D) -> Result<Option<MirrorAs>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        v => mirror_as_form(&v).map(Some).map_err(|e| D::Error::custom(whole(e))),
    }
}

pub(crate) fn mirror_symmetry<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Option<usize>>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        v => mirror_symmetry_form(&v).map(Some).map_err(|e| D::Error::custom(whole(e))),
    }
}

/// The schema of `as`.
pub struct MirrorAsSchema;

impl JsonSchema for MirrorAsSchema {
    fn schema_name() -> Cow<'static, str> {
        "MirrorAs".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "instance or opposite_hand.", "type": "string", "enum": ["instance", "opposite_hand"]})
    }
}

/// The schema of `symmetry`.
pub struct MirrorSymmetrySchema;

impl JsonSchema for MirrorSymmetrySchema {
    fn schema_name() -> Cow<'static, str> {
        "MirrorSymmetry".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "auto, X, Y or Z (case ignored).", "type": "string", "pattern": "^([Aa][Uu][Tt][Oo]|[XxYyZz])$"})
    }
}

/// A plane as `features::plane_param` takes it: a name, a construction plane's id, or an object.
/// Whether it names a plane of the design is the handler's to say.
#[derive(Clone, Debug, PartialEq)]
pub struct MirrorPlane(pub Value);

impl<'de> Deserialize<'de> for MirrorPlane {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            v @ (Value::String(_) | Value::Number(_) | Value::Object(_)) => Ok(MirrorPlane(v)),
            _ => Err(D::Error::custom("must be XY, XZ, YZ, a construction plane name or id, or {origin, normal}")),
        }
    }
}

impl JsonSchema for MirrorPlane {
    fn schema_name() -> Cow<'static, str> {
        "MirrorPlane".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "XY, XZ, YZ, a construction plane's name or id, {origin, normal} or {origin, x_dir, y_dir}.",
            "anyOf": [{"type": "string"}, {"type": "integer", "minimum": 0}, {"type": "object"}]
        })
    }
}

/// One mirrored occurrence.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MirroredOccurrence {
    /// The occurrence it mirrors.
    pub source: u64,
    /// The new occurrence, placed at the mirror image.
    pub occurrence: u64,
    /// Its name (`Bracket:2`, `Bracket (mirror):1`).
    pub name: String,
    /// Its component: the source's for an instance, the new opposite-hand part's otherwise.
    pub component: u64,
    /// `instance` or `opposite_hand`.
    #[serde(rename = "as")]
    pub kind: String,
    /// The part's own axis square to the mid-plane it is reflected in: X, Y or Z.
    pub symmetry: String,
    /// Whether it follows its source and the plane.
    pub follows: bool,
    /// The Mirror feature that makes an opposite-hand part's bodies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feature: Option<u64>,
}

/// What `component.mirror` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MirrorComponentsResult {
    /// The new occurrences, in the order of `components`.
    pub occurrences: Vec<u64>,
    /// Each one with what it mirrors and how.
    pub mirrored: Vec<MirroredOccurrence>,
    /// Each part a Combine had used up a body of, tools not kept: its new placements place a copy
    /// of it of its own instead, as `occurrence.copy` does (`mirrored` names that copy's). Left out
    /// when there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub independent: Vec<IndependentPlacement>,
    /// Each opposite-hand part that could not take the mirror image of its source's mass override.
    /// Left out when there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// The welds made along with it, by number: those wholly between its parts.
    pub welds: Vec<String>,
    /// What was told while those welds were built, and each one left out with why.
    pub weld_notes: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Set or clear the mass values robot exports use for a component's own bodies (a bought motor
/// modelled as a solid block). Its nested components keep theirs. Give none to clear them.
/// Properties and the bill of materials keep the mass worked out from the bodies.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PhysicalOverrideParams {
    /// The component, by id or name. Not the root design.
    pub component: IdOrName,
    /// Mass in kg. Required with `com` or `inertia`.
    #[serde(default)]
    pub mass: Option<f64>,
    /// Centre of mass in mm, in the component's frame. Default: worked out from its bodies.
    #[serde(default)]
    pub com: Option<[f64; 3]>,
    /// Inertia about the centre of mass, kg m², along the component's axes: xx, yy, zz, xy, xz, yz.
    /// Default: worked out from its bodies, scaled by the mass.
    #[serde(default)]
    pub inertia: Option<[f64; 6]>,
}

/// What `component.physical_override` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PhysicalOverrideResult {
    /// The component, by id.
    pub component: u64,
    /// The mass now saved in kg. Absent when cleared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mass: Option<f64>,
    /// Each opposite-hand part that follows it and could not take the mirror image of the values.
    /// Left out when there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Set what a body, or every body of a component, looks like to a simulator.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct BodyCollisionParams {
    /// The body, by name. Give this or `component`.
    #[serde(default)]
    pub body: Option<String>,
    /// The component whose bodies to set, by id or name. Give this or `body`.
    #[serde(default)]
    pub component: Option<IdOrName>,
    /// `auto` (the export decides), `mesh`, `box`, `cylinder`, `sphere` or `none`.
    pub shape: String,
}

/// A body can follow the view or keep a style of its own. Only the latter is stored.
fn body_style<'de, D: Deserializer<'de>>(d: D) -> Result<Option<solidcraft_doc::BodyVisualStyle>, D::Error> {
    use serde::de::IntoDeserializer;
    let name = String::deserialize(d)?;
    if name == "inherit" {
        return Ok(None);
    }
    solidcraft_doc::BodyVisualStyle::deserialize(name.into_deserializer()).map(Some)
}

fn body_style_schema(_: &mut SchemaGenerator) -> Schema {
    use solidcraft_doc::BodyVisualStyle::{Shaded, ShadedWithEdges, ShadedWithHiddenEdges, Wireframe};
    json_schema!({"type": "string", "enum": ["inherit", ShadedWithEdges, Shaded, Wireframe, ShadedWithHiddenEdges]})
}

fn body_or_bodies(schema: &mut Schema) {
    schema.insert("oneOf".into(), json!([{"required": ["body"]}, {"required": ["bodies"]}]));
}

/// Save a visual style for one or more bodies, or clear their saved style.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = body_or_bodies)]
pub struct BodyVisualStyleParams {
    /// One body, by name. Give this or `bodies`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub body: Option<String>,
    /// Several bodies, by name. Give this or `body`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Vec<String>", length(min = 1))]
    pub bodies: Option<Vec<String>>,
    /// The style to save, or `inherit` to follow the view.
    #[serde(deserialize_with = "body_style")]
    #[schemars(required, schema_with = "body_style_schema")]
    pub style: Option<solidcraft_doc::BodyVisualStyle>,
}

/// What `body.visual_style` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BodyVisualStyleResult {
    pub bodies: Vec<String>,
    #[schemars(schema_with = "body_style_schema")]
    pub style: &'static str,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Draw bodies with or without their edge lines, whatever the visual style.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct BodyEdgeLinesParams {
    /// The body, by name. Give this or `bodies`.
    #[serde(default)]
    pub body: Option<String>,
    /// Several bodies, by name. Give this or `body`.
    #[serde(default)]
    pub bodies: Option<Vec<String>>,
    /// `false` draws the bodies without their edge lines; `true` (the default) draws them as the
    /// visual style says.
    #[serde(default)]
    pub show: Option<bool>,
}

/// What `body.edge_lines` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BodyEdgeLinesResult {
    /// The bodies set.
    pub bodies: Vec<String>,
    /// Whether they now draw their edge lines.
    pub show: bool,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Draw mesh bodies with or without their triangles' sides as faint lines.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct BodyTriangleEdgesParams {
    /// The mesh body, by name. Give this or `bodies`.
    #[serde(default)]
    pub body: Option<String>,
    /// Several mesh bodies, by name. Give this or `body`.
    #[serde(default)]
    pub bodies: Option<Vec<String>>,
    /// `true` (the default) draws each side of the bodies' triangles as a faint line, in every
    /// visual style and with their edge lines hidden too; `false` draws only their outlines.
    #[serde(default)]
    pub show: Option<bool>,
}

/// What `body.triangle_edges` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BodyTriangleEdgesResult {
    /// The bodies set.
    pub bodies: Vec<String>,
    /// Whether they now draw their triangle edges.
    pub show: bool,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `body.collision` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BodyCollisionResult {
    /// The bodies set.
    pub bodies: Vec<String>,
    /// The shape they now have.
    pub shape: String,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Count bodies in the mass, or leave them out of it (a body there only to be seen).
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct BodyMassParams {
    /// The body, by name. Give this, `bodies` or `component`.
    #[serde(default)]
    pub body: Option<String>,
    /// Several bodies, by name. Give this, `body` or `component`.
    #[serde(default)]
    pub bodies: Option<Vec<String>>,
    /// The component whose own bodies to set, by id or name. Give this, `body` or `bodies`.
    #[serde(default)]
    pub component: Option<IdOrName>,
    /// `false` leaves the bodies out of the mass: they add no mass, centre of mass or inertia to
    /// physical properties, the bill of materials' weight or a physics export, and are still
    /// drawn and exported as geometry. `true` counts them again. Give this, `mass` or both.
    #[serde(default)]
    pub include: Option<bool>,
    /// The mass the body weighs, in kg, in place of its volume times its material's density, in
    /// physical properties, the bill of materials, the joint tools and every export: its centre
    /// of mass stays its shape's and its inertia scales with the mass; it keeps its material and
    /// look. One `body` only; `null` takes the given mass off (any bodies), so it weighs what its
    /// material says again. Above 0, at most 1e9. A body of a linked design has the mass given in
    /// that design until this command sets the body here.
    #[serde(default)]
    pub mass: Option<f64>,
}

/// What `body.mass` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BodyMassResult {
    /// The bodies set.
    pub bodies: Vec<String>,
    /// Whether they now add their mass.
    pub include: bool,
    /// The mass the body is now given, in kg; left out when it weighs what its material says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mass: Option<f64>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
