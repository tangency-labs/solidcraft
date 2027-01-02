//! Contracts and result types for the commands in `cmd/joints.rs`.

use std::borrow::Cow;
use std::collections::BTreeMap;

use cad_values::Vec3;
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};
use solidcraft_doc::joints::cam::MAX_PROFILE_EDGES;
use solidcraft_doc::joints::{Constraint, Coupling, JointExprs, JointKind, Snap};
use solidcraft_geom::Vec3Geom;

use super::check::whole;
use super::component::OccurrencePath;
use super::motion::require;
use super::types::{AngleExpr, IdOrName, LengthExpr, Point3, present};
use crate::cmd::joints::{MAX_FACE_NAME, MAX_REACH_JOINTS};
use crate::params;

/// A joint origin as joint.create takes it: a joint origin's name, or an object with the snap
/// (`occurrence`, then `face`, `circle`, `edge` or `point`, or a `frame`). Kept as given, for the
/// handler, which reads it as it reads joint.create's sides.
#[derive(Clone, Debug, PartialEq)]
pub struct JointOriginParam(pub Value);

impl<'de> Deserialize<'de> for JointOriginParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            v @ (Value::String(_) | Value::Object(_)) => {
                check_secondary_axis_request(&v).map_err(D::Error::custom)?;
                check_past_chamfer(&v).map_err(D::Error::custom)?;
                Ok(JointOriginParam(v))
            }
            _ => Err(D::Error::custom("must be a joint origin's name or an object")),
        }
    }
}

impl JsonSchema for JointOriginParam {
    fn schema_name() -> Cow<'static, str> {
        "JointOrigin".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let faces = generator.subschema_for::<[WorldPoint; 2]>();
        let snap = generator.subschema_for::<Option<BetweenFacesSnap>>();
        json_schema!({
            "description": "A joint origin, as joint.create takes a side: a joint origin's name, or an object with occurrence and face, circle, edge or point (world coordinates, or a face's name), with path?, z?, x?, end?, past_chamfer?, on?, corner?, with `faces` (two world points on one occurrence, plus optional `snap` projected onto their midplane), or with a frame {origin, z, x?}.",
            "anyOf": [
                {"type": "string", "minLength": 1},
                {"type": "object", "allOf": [secondary_axis_origin_schema(), between_faces_origin_schema()], "properties": {"faces": faces, "snap": snap, "past_chamfer": {"type": "boolean", "default": false}}}
            ]
        })
    }
}

fn alignment_reference_schema() -> Value {
    let name = json!({"type":"string","minLength":1,"maxLength":512});
    let id = json!({"type":"integer","minimum":1});
    json!({"anyOf":[
        {"type":"object","additionalProperties":false,"properties":{"type":{"enum":["edge"]},"name":name},"required":["type","name"]},
        {"type":"object","additionalProperties":false,"properties":{"type":{"enum":["cylinder"]},"name":name},"required":["type","name"]},
        {"type":"object","additionalProperties":false,"properties":{"type":{"enum":["circle_center"]},"name":name,"end":name},"required":["type","name","end"]},
        {"type":"object","additionalProperties":false,"properties":{"type":{"enum":["construction"]},"feature":id},"required":["type","feature"]},
        {"type":"object","additionalProperties":false,"properties":{"type":{"enum":["construction_plane"]},"feature":id},"required":["type","feature"]},
        {"type":"object","additionalProperties":false,"properties":{"type":{"enum":["sketch_line"]},"sketch":id,"curve":name},"required":["type","sketch","curve"]},
        {"type":"object","additionalProperties":false,"properties":{"type":{"enum":["origin_axis"]},"axis":{"enum":["X","Y","Z"]}},"required":["type","axis"]},
        {"type":"object","additionalProperties":false,"properties":{"type":{"enum":["origin_plane"]},"plane":{"enum":["XY","XZ","YZ"]}},"required":["type","plane"]}
    ]})
}

/// Optional secondary alignment: null clears, omission retains it during editing.
#[derive(Clone, Debug, Serialize)]
#[serde(transparent)]
pub struct AlignmentArg(pub Value);

impl AlignmentArg {
    pub(crate) fn read(v: &Value) -> Result<Self, String> {
        if v.is_null() {
            return Ok(Self(Value::Null));
        }
        let m = v.as_object().ok_or("alignment must be an object or null")?;
        if m.keys().any(|k| !matches!(k.as_str(), "face" | "reference" | "reverse" | "occurrence")) {
            return Err("unknown alignment field".into());
        }
        if let Some(o) = m.get("occurrence") {
            serde_json::from_value::<IdOrName>(o.clone()).map_err(|e| e.to_string())?;
        }
        let reverse = match m.get("reverse") {
            None => false,
            Some(Value::Bool(v)) => *v,
            _ => return Err("alignment reverse must be a boolean".into()),
        };
        let x = match (m.get("face"), m.get("reference")) {
            (Some(Value::String(face)), None) => solidcraft_doc::joints::XRef::Planar { planar_face: face.clone(), reverse },
            (None, Some(r)) => {
                solidcraft_doc::joints::XRef::Reference { reference: serde_json::from_value(r.clone()).map_err(|e| e.to_string())?, reverse }
            }
            _ => return Err("select one named face or typed alignment reference".into()),
        };
        if !x.is_finite() {
            return Err("alignment identity is empty, invalid or out of range".into());
        }
        Ok(Self(v.clone()))
    }
}

impl<'de> Deserialize<'de> for AlignmentArg {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Self::read(&Value::deserialize(d)?).map_err(D::Error::custom)
    }
}

impl JsonSchema for AlignmentArg {
    fn schema_name() -> Cow<'static, str> {
        "SecondaryAlignment".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let occurrence = json!({"anyOf":[{"type":"integer","minimum":0},{"type":"string","minLength":1}]});
        let name = json!({"type":"string","minLength":1,"maxLength":512});
        json_schema!({"anyOf":[{"type":"null"},
            {"type":"object","additionalProperties":false,"properties":{"face":name,"reverse":{"type":"boolean"},"occurrence":occurrence},"required":["face"]},
            {"type":"object","additionalProperties":false,"properties":{"reference":alignment_reference_schema(),"reverse":{"type":"boolean"},"occurrence":occurrence},"required":["reference"]}
        ]})
    }
}

/// Edit a joint in place. The sides `a` and `b` take a joint origin as joint.create does; a side
/// left out keeps its place, and the two must stay on different occurrences. The joint re-solves
/// and keeps its limits, its drive and the expressions it follows; a relation's values start
/// again where its parts are when its sides, type, offset, angle or flip change.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct EditJointParams {
    /// The joint, by id or name.
    pub joint: IdOrName,
    /// Side a: a joint origin, as joint.create takes it. Default: a keeps its place.
    #[serde(default, deserialize_with = "present")]
    pub a: Option<JointOriginParam>,
    /// Side b: a joint origin, as joint.create takes it. Default: b keeps its place.
    #[serde(default, deserialize_with = "present")]
    pub b: Option<JointOriginParam>,
    /// Secondary reference on side a; null clears it, omission keeps it.
    #[serde(default, deserialize_with = "present")]
    pub a_alignment: Option<AlignmentArg>,
    /// Secondary reference on side b; null clears it, omission keeps it.
    #[serde(default, deserialize_with = "present")]
    pub b_alignment: Option<AlignmentArg>,
    /// The joint's type, as joint.create takes it (rigid, revolute, slider, ...).
    #[serde(default, rename = "type", deserialize_with = "present")]
    pub kind: Option<String>,
    /// Whether b's z lies along a's instead of against it, as joint.create's `flip`.
    #[serde(default, deserialize_with = "present")]
    pub flip: Option<bool>,
    /// Whether a revolute joint turns the other way for the same values, limits and drives, as
    /// joint.create's `reverse`. Default: as it is.
    #[serde(default, deserialize_with = "present")]
    pub reverse: Option<bool>,
    /// The distance from a's frame to b's along z: a length, or an expression the joint follows.
    #[serde(default, deserialize_with = "present")]
    pub offset: Option<LengthExpr>,
    /// The lateral offset along a's frame x, in mm or an expression the joint follows.
    #[serde(default, deserialize_with = "present")]
    pub offset_x: Option<LengthExpr>,
    /// The lateral offset along a's frame y, in mm or an expression the joint follows.
    #[serde(default, deserialize_with = "present")]
    pub offset_y: Option<LengthExpr>,
    /// The turn about that distance: an angle, or an expression the joint follows.
    #[serde(default, deserialize_with = "present")]
    pub angle: Option<AngleExpr>,
    /// Shift b relative to a by this vector `[dx, dy, dz]`, in mm in WORLD coordinates (#24112),
    /// including off the joint's offset axis: the joint's `offset` and `offset_x` / `offset_y`
    /// change by the vector's parts along a's frame. A plain rigid joint only; not with `a`, `b`,
    /// `type`, `offset`, `offset_x` or `offset_y`. An offset that follows an expression keeps it,
    /// with the shift added to it (`(expression) + 5 mm`).
    #[serde(default, deserialize_with = "present")]
    pub translate_world: Option<Point3>,
    /// Keep both occurrences at their current world placements when changing `a`, `b`,
    /// alignment or `type` (default false): derives `flip`, `offset`, `offset_x`, `offset_y`,
    /// `angle` and relation values from the current poses instead of moving the ungrounded
    /// occurrence. Refuses if combined with explicit placement overrides (`offset`, `offset_x`,
    /// `offset_y`, `angle`, `flip`, `translate_world`), expression-driven offsets/angle, or
    /// origins/constraints that cannot hold the current poses.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub keep_in_place: Option<bool>,
    /// Suppress the joint (true) or bring it back (false).
    #[serde(default, deserialize_with = "present")]
    pub suppressed: Option<bool>,
    /// The joint's new name, at most 128 characters once surrounding spaces are cut (the joint's
    /// own name is taken whatever its length). Left out or blank, the joint keeps its name, but an
    /// automatic one (`Rigid Joint1`) follows a changed `type`.
    #[serde(default, deserialize_with = "present")]
    pub name: Option<String>,
    /// Leave out the degrees of freedom and the fixed occurrences in the reply.
    #[serde(default, deserialize_with = "present")]
    pub quiet: Option<bool>,
}

/// A joint the solve reports: its id, name and why.
#[derive(Debug, Serialize, JsonSchema)]
pub struct JointProblem {
    /// The joint, by id.
    pub joint: u64,
    /// The joint's name.
    pub name: String,
    /// Why it conflicts or could not be applied.
    pub why: String,
    /// For a conflict: what kind it is. Left out for an error, and in quiet replies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ConflictKind>,
    /// For a conflict: the joint's loop in words with the names of its joints and occurrences, and
    /// why it conflicts (`why` as before). Left out for an error, and in quiet replies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// For a conflict: the joints of the loop it closes, around it, the conflicting joint last.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub joints: Vec<ConflictJoint>,
    /// For a conflict: the occurrences of that loop, around it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub occurrences: Vec<ConflictOccurrence>,
    /// For a conflict: the origins of the loop's joints that hold persistent face or edge names,
    /// with the feature that made each. Left out when they hold none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub origins: Vec<ConflictOrigin>,
}

impl JointProblem {
    /// A problem with no loop detail.
    pub fn plain(joint: u64, name: String, why: String) -> Self {
        JointProblem { joint, name, why, kind: None, message: None, joints: Vec::new(), occurrences: Vec::new(), origins: Vec::new() }
    }
}

/// What a conflict is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConflictKind {
    /// The joint joins two held parts (grounded, or the root): nothing can move to close it.
    BothPartsHeld,
    /// The joint closes a loop of joints that places its parts elsewhere: the loop is over-constrained.
    OverConstrainedLoop,
    /// The loop meets at the values but would have to come apart on the way to them.
    LoopCannotStayClosed,
}

impl From<solidcraft_doc::joints::ConflictKind> for ConflictKind {
    fn from(kind: solidcraft_doc::joints::ConflictKind) -> Self {
        use solidcraft_doc::joints::ConflictKind as K;
        match kind {
            K::BothPartsHeld => ConflictKind::BothPartsHeld,
            K::OverConstrainedLoop => ConflictKind::OverConstrainedLoop,
            K::LoopCannotStayClosed => ConflictKind::LoopCannotStayClosed,
        }
    }
}

/// A joint of a conflicting loop.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ConflictJoint {
    /// The joint, by id.
    pub id: u64,
    /// Its name.
    pub name: String,
}

/// An occurrence of a conflicting loop.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ConflictOccurrence {
    /// The occurrence, by id (0 is the root).
    pub id: u64,
    /// Its name (`root` for the root).
    pub name: String,
}

/// An origin of a conflicting loop's joint, with the persistent names it holds.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ConflictOrigin {
    /// The joint the origin belongs to, by id.
    pub joint: u64,
    /// The joint's side: `a` or `b`.
    pub side: String,
    /// The occurrence the origin is on, by id (0 is the root).
    pub occurrence: u64,
    /// That occurrence's name.
    pub occurrence_name: String,
    /// The faces and edges the origin is made on, by persistent name with the feature that made
    /// each: `Feature (F3:top)`.
    pub references: Vec<String>,
}

/// The degrees of freedom one occurrence keeps (6 free, 0 fixed).
#[derive(Debug, Serialize, JsonSchema)]
pub struct OccurrenceDof {
    /// The occurrence, by id (0 is the root).
    pub occurrence: u64,
    /// Its remaining degrees of freedom.
    pub dof: usize,
}

/// What `joint.edit` returns: the edited joint, the joints that disagree with the solved
/// placement, and those the solve could not apply. Unless `quiet`, also each occurrence's degrees
/// of freedom and the occurrences fixed in place. Its `warnings` also name each value that a
/// drawing view's position or a kept motion trace had and the joint's new type has not.
#[derive(Debug, Serialize, JsonSchema)]
pub struct EditJointResult {
    /// The edited joint, by id.
    pub joint: u64,
    /// The joint's new name, when its automatic name followed its new type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub conflicts: Vec<JointProblem>,
    pub errors: Vec<JointProblem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dof: Option<Vec<OccurrenceDof>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixed: Option<Vec<u64>>,
    /// Both sides moved to other faces with `flip` left out while the joint has `flip: true`: that
    /// flip was set for the old faces and may turn b over on the new ones. Also each motion study
    /// key that a changed type moved to another value of the joint, or dropped. Left out when there
    /// is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

// ---------------------------------------------------------------------------------------------
// joint.create, joint.as_built, joint.drive, joint.limits, joint.delete, joint.list,
// joint.inspect and joint.solve (#12503).
//
// The handlers read their parameters from the raw JSON, so each key here reads as its handler
// reads it and fails with the handler's message. Whether a joint, an occurrence, a joint origin
// or a face exists stays the handler's to check. A key the handler refuses when it is left out
// (`type`, `a`, `b`, `joint`) is optional in the type and required in the schema, so that the
// handler's message, not the check's "is required", is what a caller sees. A handler that reads
// a key only in some cases (`value` when `values` is a list, `joint` when `origin` or `link` is
// given) has its contract read it in the same cases, so a call that works today gets no warning.
// ---------------------------------------------------------------------------------------------

/// A joint by its id (a number) or its name, as `joint_id` reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct JointKey(pub String);

impl JointKey {
    fn read(v: &Value) -> Result<Self, String> {
        match v {
            Value::Number(n) => Ok(JointKey(n.to_string())),
            Value::String(s) => Ok(JointKey(s.clone())),
            _ => Err("`joint` must be an id or a name".into()),
        }
    }
}

impl JsonSchema for JointKey {
    fn schema_name() -> Cow<'static, str> {
        "JointKey".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "A joint's id (a number) or its name.", "type": ["number", "string"]})
    }
}

/// An occurrence by its id (a number) or its name, as `occurrence_id` reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct OccurrenceKey(pub String);

impl OccurrenceKey {
    fn read(v: &Value) -> Result<Self, String> {
        match v {
            Value::Number(n) => Ok(OccurrenceKey(n.to_string())),
            Value::String(s) => Ok(OccurrenceKey(s.clone())),
            _ => Err("an occurrence must be an id or a name".into()),
        }
    }
}

impl JsonSchema for OccurrenceKey {
    fn schema_name() -> Cow<'static, str> {
        "OccurrenceKey".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "An occurrence by id or name (0 or `root`: the root), or the name of a component: its first occurrence.",
            "type": ["number", "string"]
        })
    }
}

/// A joint's type, as `kind_param` reads it: ignoring case, spaces, `_` and `-`, with the aliases
/// the engine takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct JointTypeParam(pub JointKind);

const TYPE_MESSAGE: &str = "`type` must be rigid, revolute, slider, cylindrical, pin_slot, planar, ball, parallel, perpendicular, angle, point_on_plane, point_on_line or line_on_plane";

/// The spellings `JointKind::parse` takes, canonical ones first.
const JOINT_TYPES: &[&str] = &[
    "rigid",
    "revolute",
    "slider",
    "cylindrical",
    "pin_slot",
    "planar",
    "ball",
    "parallel",
    "perpendicular",
    "angle",
    "point_on_plane",
    "point_on_line",
    "line_on_plane",
    "rotate",
    "slide",
    "square",
    "point_on_face",
    "point_on_axis",
    "line_on_face",
];

impl JointTypeParam {
    fn read(v: &Value) -> Result<Self, String> {
        v.as_str().and_then(JointKind::parse).map(JointTypeParam).ok_or_else(|| TYPE_MESSAGE.to_string())
    }
}

impl JsonSchema for JointTypeParam {
    fn schema_name() -> Cow<'static, str> {
        "JointType".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A joint's type: rigid, revolute (turns), slider (slides), cylindrical (both), pin_slot, planar or ball; or a relation that ties only some directions or points, made where the parts are: parallel, perpendicular, angle, point_on_plane, point_on_line or line_on_plane. Case, spaces, `_` and `-` are ignored, and rotate, slide, square, point_on_face, point_on_axis and line_on_face are also taken.",
            "type": "string",
            "examples": JOINT_TYPES
        })
    }
}

/// A joint value: a number (degrees for an angle, mm for a distance), or an expression, as
/// `joints::value` reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct JointValue(pub Value);

impl JointValue {
    fn check(v: &Value) -> Result<(), String> {
        match v {
            Value::Number(n) if n.as_f64().is_some_and(|x| x.is_finite() && x.abs() < 1e9) => Ok(()),
            Value::String(_) => Ok(()),
            _ => Err(format!("a joint value {}", params::expr_problem(Some(v)))),
        }
    }
    fn read(v: &Value) -> Result<Self, String> {
        Self::check(v).map(|()| JointValue(v.clone()))
    }
}

impl JsonSchema for JointValue {
    fn schema_name() -> Cow<'static, str> {
        "JointValue".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A number (degrees for an angle, mm for a distance; below 1e9 in size), or an expression (text) over the design's parameters, such as \"width / 2\" or \"30 deg\".",
            "anyOf": [
                {"type": "number", "exclusiveMinimum": -1e9, "exclusiveMaximum": 1e9},
                {"type": "string"}
            ]
        })
    }
}

/// The values of a joint, one per coordinate in the order `joint.list` names them.
#[derive(Clone, Debug, PartialEq)]
pub struct JointValues(pub Vec<Value>);

impl JointValues {
    fn read(v: &Value) -> Result<Self, String> {
        match v {
            Value::Array(items) => items.iter().try_for_each(JointValue::check).map(|()| JointValues(items.clone())),
            // A lone number or non-blank text is read as a list of one, as the runtime takes it;
            // a lone blank text (`""`) is not a value, as a `value` beside it would be needed.
            value if !matches!(value, Value::String(t) if t.trim().is_empty()) => JointValue::check(value).map(|()| JointValues(vec![value.clone()])),
            _ => Err("`values` must be a list of joint values".into()),
        }
    }
}

impl JsonSchema for JointValues {
    fn schema_name() -> Cow<'static, str> {
        "JointValues".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let item = generator.subschema_for::<JointValue>();
        json_schema!({
            "description": "A list of values, one for each of the joint's coordinates in order (the angle first for a cylindrical joint). Angles in degrees, distances in mm, or expressions.",
            "type": "array",
            "items": item
        })
    }
}

/// A joint's limits: one `[min, max]` pair for each value, `null` for a value with no limit.
#[derive(Clone, Debug, PartialEq)]
pub struct JointLimits(pub Vec<Value>);

impl JointLimits {
    fn read(v: &Value) -> Result<Self, String> {
        let Value::Array(items) = v else { return Err("`limits` must be a list of [min, max] pairs, with null for a value without limits".into()) };
        for item in items {
            match item {
                Value::Null => {}
                // A list of fewer than two is left out by the handler; of two or more, the first two
                // are read.
                Value::Array(pair) if pair.len() >= 2 => pair.iter().take(2).try_for_each(JointValue::check)?,
                Value::Array(_) => {}
                _ => return Err("`limits` must be a list of [min, max] pairs, with null for a value without limits".into()),
            }
        }
        Ok(JointLimits(items.clone()))
    }
}

impl JsonSchema for JointLimits {
    fn schema_name() -> Cow<'static, str> {
        "JointLimits".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let value = generator.subschema_for::<JointValue>();
        json_schema!({
            "description": "The limits of each value in order: [min, max] (degrees or mm, or expressions), or null for a value without limits. Not more pairs than the joint has values.",
            "type": "array",
            "items": {
                "anyOf": [
                    {"type": "null"},
                    {"type": "array", "prefixItems": [value, value]}
                ]
            }
        })
    }
}

const FACES_FORM: &str = "`faces` must be two points, one on each face: [[x, y, z], [x, y, z]]";

/// The wall pair, shared by the command handler and the two joint-origin contracts.
pub(crate) fn faces_param(v: &Value) -> Result<Option<[Vec3; 2]>, &'static str> {
    faces_from_fields(|k| v.get(k))
}

fn faces_from_fields<'a>(get: impl Fn(&str) -> Option<&'a Value>) -> Result<Option<[Vec3; 2]>, &'static str> {
    let Some(faces) = get("faces") else {
        if get("snap").is_some_and(|s| !s.is_null()) {
            return Err("`snap` is only valid with `faces`");
        }
        return Ok(None);
    };
    if ["face", "circle", "edge", "point", "frame", "plane", "axis", "sketch", "curve"].iter().any(|k| get(k).is_some()) {
        return Err("`faces` cannot be combined with another joint origin reference");
    }
    if get("x").is_some_and(|x| !x.is_null()) || get("z").is_some_and(|z| !z.is_null()) {
        return Err("a between-faces origin defines its own axes; do not give `x` or `z`");
    }
    let [a, b] = faces.as_array().map(Vec::as_slice).ok_or(FACES_FORM)? else { return Err(FACES_FORM) };
    Ok(Some([params::vec3(a).ok_or(FACES_FORM)?, params::vec3(b).ok_or(FACES_FORM)?]))
}

/// A joint origin as `joint.create` reads a side: a joint origin's name, or an object that says
/// where (`face`, `circle`, `edge` or `point`: a point in world coordinates, or for the first two
/// a face's name; a `plane` or an `axis`: a name or key, or a definition object; or a `frame`).
/// Kept as given, for the handler.
#[derive(Clone, Debug, PartialEq)]
pub struct JointOriginArg(pub Value);

/// Validate the keys of a sketch-point joint origin (`{sketch: id|name, point | curve, ...}`),
/// shared by `MakeJointOriginParams::check` and `JointOriginArg::read`.
fn check_sketch_origin(m: &Map<String, Value>) -> Result<(), String> {
    match m.get("sketch") {
        Some(Value::Number(n)) if n.as_u64().is_some() => {}
        Some(Value::String(s)) if !s.is_empty() => {}
        _ => return Err("`sketch` must be a sketch id or name".into()),
    }
    if let Some(occ) = m.get("occurrence").filter(|o| !o.is_null()) {
        OccurrenceKey::read(occ)?;
    }
    let has_point = m.get("point").is_some_and(|p| !p.is_null());
    let has_curve = m.get("curve").is_some_and(|c| !c.is_null());
    if has_point && has_curve {
        return Err("a sketch origin takes `point` or `curve`, not both".into());
    }
    if has_point {
        match m.get("point").and_then(Value::as_str) {
            Some(p) if !p.is_empty() && p.len() <= 512 => {}
            _ => return Err("`point` must be a sketch point id (1 to 512 characters)".into()),
        }
    } else if has_curve {
        match m.get("curve").and_then(Value::as_str) {
            Some(c) if !c.is_empty() && c.len() <= 512 => {}
            _ => return Err("`curve` must be a sketch curve id (1 to 512 characters)".into()),
        }
    } else {
        return Err("a sketch origin needs `point` (e.g. \"c1.center\", \"p1\") or `curve` (a circle, arc or ellipse id)".into());
    }
    origin_x(m)?;
    origin_end(m, false)
}

/// A slot point identifies one rim and both of its round walls on the picked component.
pub(crate) fn check_slot_faces(m: &Map<String, Value>) -> Result<(), String> {
    let Some(names) = m.get("slot_faces").filter(|v| !v.is_null()) else { return Ok(()) };
    if m.get("point").and_then(params::vec3).is_none()
        || ["face", "circle", "edge", "faces", "sketch", "plane", "axis", "frame"].iter().any(|k| m.get(*k).is_some_and(|v| !v.is_null()))
    {
        return Err("`slot_faces` requires a point origin".into());
    }
    let valid = |n: &Value| n.as_str().is_some_and(|s| !s.is_empty() && s.len() <= MAX_FACE_NAME);
    if !names.as_array().is_some_and(|a| a.len() == 3 && a.iter().all(valid)) {
        return Err("`slot_faces` needs the rim face name and two round wall names".into());
    }
    Ok(())
}

fn slot_faces_schema() -> Value {
    json!({"description":"With point, follow the middle of one straight slot. Name the face around the opening, then both round walls.",
        "type":"array","items":{"type":"string","minLength":1,"maxLength":MAX_FACE_NAME},"minItems":3,"maxItems":3})
}

impl JointOriginArg {
    fn read(v: &Value) -> Result<Self, String> {
        if let Some(m) = v.as_object() {
            check_slot_faces(m)?;
        }
        check_past_chamfer(v)?;
        if v.is_string() {
            return Ok(JointOriginArg(v.clone()));
        }
        if faces_param(v)?.is_some() {
            let m = v.as_object().ok_or("a joint origin must be an object")?;
            check_between_faces_origin(m)?;
            return Ok(JointOriginArg(v.clone()));
        }
        check_secondary_axis_request(v)?;
        if v.get("sketch").is_some() {
            let m = v.as_object().ok_or("a joint origin must be an object")?;
            check_sketch_origin(m)?;
            return Ok(JointOriginArg(v.clone()));
        }
        let named = ["face", "circle"].iter().any(|k| v.get(*k).and_then(Value::as_str).is_some());
        let picked = ["face", "circle", "edge", "point"].iter().any(|k| v.get(*k).and_then(params::vec3).is_some());
        // A plane or axis side, as the handler's plane_origin and axis_origin read them: a name
        // or key, or a plane/axis definition object. Read further by the handler.
        let datum = ["plane", "axis"].iter().any(|k| matches!(v.get(*k), Some(Value::String(_)) | Some(Value::Object(_))));
        if named || picked || datum {
            return Ok(JointOriginArg(v.clone()));
        }
        match v.get("frame") {
            Some(f) if f.get("origin").and_then(params::vec3).is_some() => Ok(JointOriginArg(v.clone())),
            Some(_) => Err("`frame` needs origin and z".into()),
            None => Err("a joint origin needs face, circle, edge, point, plane, axis or frame [x, y, z], or a face's name".into()),
        }
    }
}

impl JsonSchema for JointOriginArg {
    fn schema_name() -> Cow<'static, str> {
        "JointOriginArg".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let path = generator.subschema_for::<OccurrencePath>();
        let faces = generator.subschema_for::<[WorldPoint; 2]>();
        let snap = generator.subschema_for::<Option<BetweenFacesSnap>>();
        // `params::vec3` reads [x, y, z] and {x, y, z}.
        let forms = [
            json!({"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3}),
            json!({"type": "object", "properties": {"x": {"type": "number"}, "y": {"type": "number"}, "z": {"type": "number"}}, "required": ["x", "y", "z"]}),
        ];
        let point = json!({"anyOf": forms});
        let at = |description: &str| json!({"description": description, "anyOf": forms});
        json_schema!({
            "description": "A joint origin: the name of a joint origin made with joint.origin, or an object that says where it is, in world coordinates. Give one of face, circle, edge, point, sketch (with point or curve), plane or axis (a point [x, y, z]; for face and circle also a face's name; a plane or axis by name or definition object), faces (two points, one on each of two faces of one part: the plane midway between them, with optional `snap` projected onto that midplane), or a frame {origin, z, x?}.",
            "anyOf": [
                {"type": "string", "description": "The name of a joint origin."},
                {
                    "type": "object",
                    "allOf": [secondary_axis_origin_schema(), between_faces_origin_schema()],
                    "properties": {
                        "occurrence": {"description": "The occurrence the origin is on, by id or name. Default: the placement of `body`, else found from the point, or the named face's or sketch's component.", "type": ["number", "string"]},
                        "path": {"description": "The placement picked, as occurrence ids from the top of the assembly down to occurrence: says which copy of a sub-assembly placed more than once.", "anyOf": [path, {"type": "null"}]},
                        "face": {"description": "The centre of a planar face, or a round end of a round face: a point on it [x, y, z], or its name. A planar face's centre moves with the face's outline, not with a hole in it.", "anyOf": [point, {"type": "string"}]},
                        "circle": {"description": "The centre of a round end: a point [x, y, z] on its wall, rim or centre, or the round face's name. The usual form for a screw, pin or shaft in a hole: it follows the hole when the part changes.", "anyOf": [point, {"type": "string"}]},
                        "faces": {"description": "Two distinct parallel planar faces of one occurrence, a world point on each. Defines the midplane, independent of their order. Do not also give another reference, x or z.", "allOf": [faces]},
                        "snap": {"description": "With `faces`: an optional snap reference on the same occurrence whose resolved point is projected onto the midplane.", "allOf": [snap]},
                        "edge": at("A point [x, y, z] on an edge of a planar face: the edge's middle. On a round edge it is a point on the rim, not the centre: use circle for a hole."),
                        "slot_faces": slot_faces_schema(),
                        "point": {"description": "A point [x, y, z], fixed in the part unless slot_faces names a slot opening (use circle for a hole). Or with sketch a sketch point id (e.g. \"c1.center\", \"p1\", \"origin\"), which follows the sketch.", "anyOf": [point, {"type": "string", "minLength": 1}]},
                        "sketch": {"description": "A sketch on the component, by id or name, paired with point or curve.", "type": ["number", "string"]},
                        "curve": {"description": "With sketch: a circle, arc or ellipse curve id whose centre the origin snaps to.", "type": "string", "minLength": 1},
                        "plane": {"description": "The plane to sit on: \"XY\", \"XZ\" or \"YZ\" (the design's own), \"o:<ids>/origin/<item>\" (a placement's origin plane), a construction plane's name, or a plane definition object.", "anyOf": [{"type": "string", "minLength": 1}, {"type": "object"}]},
                        "axis": {"description": "The axis to sit on: \"X\", \"Y\" or \"Z\", \"o:<ids>/origin/<item>\" (a placement's origin axis), a construction axis's name, or an axis definition object.", "anyOf": [{"type": "string", "minLength": 1}, {"type": "object"}]},
                        "frame": {"description": "An explicit frame {origin: [x, y, z], z: [x, y, z], x?: [x, y, z]}.", "type": "object"},
                        "z": {"description": "The frame's z axis, a direction [x, y, z], where it is not the face's normal. Null is omitted.", "anyOf": [point, {"type": "null"}]},
                        "x": {"description": "The frame's turn about z: a direction [x, y, z], a face's name or {face: [x, y, z]}. Null is omitted.", "anyOf": [point, {"type": "string"}, {"type": "object"}, {"type": "null"}]},
                        "end": {"description": "A circle's end: the name of the face across its rim there.", "type": "string"},
                        "past_chamfer": {"description": "For a circle on a hole's cylindrical wall: reach the flat end over widening internal cones. Default false.", "type": "boolean", "default": false},
                        "on": at("An edge origin: a point on the face to use."),
                        "corner": at("An edge origin: a point near one end of the edge, for the corner there."),
                        "body": {"description": "The body the origin is on, by its name as model.bodies lists it: the origin goes on that body's placement, even where another part is as near the point (a copy's name says which copy; the body's own name, its placement nearest the point). With occurrence or path: a body of that placement. Also the body a face name is on.", "type": "string"}
                    }
                }
            ]
        })
    }
}

macro_rules! read_with {
    ($($t:ty),*) => {$(
        impl<'de> Deserialize<'de> for $t {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                Self::read(&Value::deserialize(d)?).map_err(|m| D::Error::custom(whole(m)))
            }
        }
    )*};
}

read_with!(JointKey, OccurrenceKey, JointTypeParam, ConstraintTypeParam, JointValue, JointValues, JointLimits, JointOriginArg, CombineRefArg);

/// The call's keys as an object. (`TypedContract::check` has refused anything else already.)
fn keys<'de, D: Deserializer<'de>>(d: D) -> Result<Map<String, Value>, D::Error> {
    Map::<String, Value>::deserialize(d)
}

/// `key`, read by `read` when it is given (`null` included).
fn given<T, E: serde::de::Error>(m: &Map<String, Value>, key: &str, read: fn(&Value) -> Result<T, String>) -> Result<Option<T>, E> {
    m.get(key).map(|v| read(v).map_err(|e| E::custom(whole(e)))).transpose()
}

/// `key` as the handlers' `bool_` reads it, but refusing a value that is not a boolean, which the
/// handlers read as if the key were left out. `null` is left out.
fn flag<E: serde::de::Error>(m: &Map<String, Value>, key: &str) -> Result<Option<bool>, E> {
    match m.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(E::custom(whole(format!("`{key}` must be true or false")))),
    }
}

/// `key` as the handlers' `str_` reads it, but refusing a value that is not text.
fn text<E: serde::de::Error>(m: &Map<String, Value>, key: &str) -> Result<Option<String>, E> {
    match m.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(E::custom(whole(format!("`{key}` must be text")))),
    }
}

/// `key` as the handlers' `num` reads it, but refusing a value that is not a number.
fn number<E: serde::de::Error>(m: &Map<String, Value>, key: &str) -> Result<Option<f64>, E> {
    match m.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => Ok(n.as_f64()),
        Some(_) => Err(E::custom(whole(format!("`{key}` must be a number")))),
    }
}

/// `key` when it is not `null`, read by `read` (a list the handlers ignore unless it is one).
fn listed<T, E: serde::de::Error>(m: &Map<String, Value>, key: &str, read: fn(&Value) -> Result<T, String>) -> Result<Option<T>, E> {
    match m.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => read(v).map(Some).map_err(|e| E::custom(whole(e))),
    }
}

/// Add a joint between two occurrences, mated at two joint origins, and re-solve. A relation type
/// (parallel, perpendicular, angle, point_on_plane, point_on_line, line_on_plane) ties only some
/// directions or points and is made where the parts are. An expression given for `offset`,
/// `angle` or a value is kept with the joint and worked out again whenever the design changes. The
/// joint starts at its values inside its limits, and a part moved to a limit is said so in
/// `warnings`. One undo step.
#[derive(Debug, JsonSchema)]
#[schemars(deny_unknown_fields, transform = create_required)]
pub struct CreateJointParams {
    // `type`, `a` and `b` are optional in the type and required in the schema
    // (`create_required`): left out, the handler refuses them with its own message.
    /// The joint's type.
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointTypeParam")]
    pub kind: Option<JointTypeParam>,
    /// Side a: a joint origin, as an object in world coordinates or a joint origin's name. The
    /// two sides must be on different occurrences.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointOriginArg")]
    pub a: Option<JointOriginArg>,
    /// Side b: a joint origin, as `a`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointOriginArg")]
    pub b: Option<JointOriginArg>,
    /// Optional persistent secondary reference on side a.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a_alignment: Option<AlignmentArg>,
    /// Optional persistent secondary reference on side b.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub b_alignment: Option<AlignmentArg>,
    /// The joint's values to start at: one per coordinate (angles in degrees, distances in mm, or
    /// expressions the joint then follows). Default: 0 for each, or for a relation or a joint that
    /// closes a loop, where the parts are. Wins over `value`.
    #[serde(default)]
    pub values: Option<JointValues>,
    /// One value, for the joint's first coordinate, when `values` is not a list. Ignored (and not
    /// checked) when `values` is a list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointValue")]
    pub value: Option<JointValue>,
    /// The limits of each value: [min, max] pairs, with null for a value without limits. Default:
    /// none.
    #[serde(default)]
    pub limits: Option<JointLimits>,
    /// Whether b's z lies along a's instead of against it. Default: false (the origins are mated,
    /// b's z against a's as two faces meet); true keeps two origins given at one point with the
    /// same z and x as they are. A point origin without x takes its x from z, so give x on both,
    /// or use joint.as_built, to keep a turned part where it is.
    #[serde(default)]
    pub flip: Option<bool>,
    /// Match two picked planar faces with the least movement of b, keeping a in place. Only
    /// for a planar joint. Flip reverses the nearest facing; offset is measured from the side
    /// where b lies. Default: false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_planar_faces: Option<bool>,
    /// Match two circular or cylindrical references with a cylindrical joint. Keep a in place,
    /// align the axes with the least turn of b, and leave sliding and turning along the axis.
    /// Flip reverses the nearest facing. Default: false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_round_faces: Option<bool>,
    /// Match a cylindrical wall and a planar face tangentially, keeping a at its current
    /// placement and moving b. The gap is measured from the cylinder's surface. Default: false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_tangent_faces: Option<bool>,
    /// For a revolute joint, whether larger values turn b clockwise about a's z instead of
    /// anticlockwise; its limits and drives go along. Default: false.
    #[serde(default)]
    pub reverse: Option<bool>,
    /// The distance from a's frame to b's along z, in mm or an expression. Default: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointValue")]
    pub offset: Option<JointValue>,
    /// The lateral offset along a's frame x, in mm or an expression the joint follows. Default: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointValue")]
    pub offset_x: Option<JointValue>,
    /// The lateral offset along a's frame y, in mm or an expression the joint follows. Default: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointValue")]
    pub offset_y: Option<JointValue>,
    /// The turn about that distance, in degrees or an expression; for an angle relation, its tilt
    /// from mated. It is fixed: the joint's values start from there and don't include it.
    /// Default: none, or a half turn where that turns b less, so faces that already meet stay as
    /// they are.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointValue")]
    pub angle: Option<JointValue>,
    /// The joint's name. Default: its type, `Joint` and the first number no joint's name has.
    /// Blank text gives the default.
    #[serde(default)]
    pub name: Option<String>,
    /// Leave out `dof` and `fixed` in the reply. Default: false.
    #[serde(default)]
    pub quiet: Option<bool>,
    /// When the joint moves a part, capture the new position at once: a Capture Position marker
    /// at the timeline's insertion point records the move, and the timeline before it keeps the
    /// parts where they stood, so features made earlier are not moved off them (#26617).
    /// Default: false; the Joint tool sends true unless its Capture position option is cleared.
    #[serde(default)]
    pub capture: Option<bool>,
}

fn create_required(schema: &mut Schema) {
    require(schema, "type");
    require(schema, "a");
    require(schema, "b");
}

impl<'de> Deserialize<'de> for CreateJointParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let m = keys(d)?;
        // In the handler's order: the type, the sides, then the numbers.
        let kind = given(&m, "type", JointTypeParam::read)?;
        let a = given(&m, "a", JointOriginArg::read)?;
        let b = given(&m, "b", JointOriginArg::read)?;
        let a_alignment = given(&m, "a_alignment", AlignmentArg::read)?;
        let b_alignment = given(&m, "b_alignment", AlignmentArg::read)?;
        let offset = given(&m, "offset", JointValue::read)?;
        let offset_x = given(&m, "offset_x", JointValue::read)?;
        let offset_y = given(&m, "offset_y", JointValue::read)?;
        let angle = given(&m, "angle", JointValue::read)?;
        let values = listed(&m, "values", JointValues::read)?;
        // `value` is read only when `values` is not a list.
        let value = if values.is_some() { None } else { given(&m, "value", JointValue::read)? };
        let limits = listed(&m, "limits", JointLimits::read)?;
        Ok(CreateJointParams {
            kind,
            a,
            b,
            a_alignment,
            b_alignment,
            values,
            value,
            limits,
            flip: flag(&m, "flip")?,
            match_planar_faces: flag(&m, "match_planar_faces")?,
            match_round_faces: flag(&m, "match_round_faces")?,
            match_tangent_faces: flag(&m, "match_tangent_faces")?,
            reverse: flag(&m, "reverse")?,
            offset,
            offset_x,
            offset_y,
            angle,
            name: text(&m, "name")?,
            quiet: flag(&m, "quiet")?,
            capture: flag(&m, "capture")?,
        })
    }
}

/// An assembly constraint's type, as `assembly.constraint.create` takes it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConstraintTypeParam(pub Constraint);

pub(crate) const CONSTRAINT_MESSAGE: &str =
    "`type` must be mate, flush, distance, concentric, insert, parallel, perpendicular, angle, tangent, point_on_axis or center";

impl ConstraintTypeParam {
    fn read(v: &Value) -> Result<Self, String> {
        v.as_str().and_then(Constraint::parse).map(ConstraintTypeParam).ok_or_else(|| CONSTRAINT_MESSAGE.to_string())
    }
}

impl JsonSchema for ConstraintTypeParam {
    fn schema_name() -> Cow<'static, str> {
        "ConstraintType".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "The rule: mate (two planes against each other), flush (two planes facing the same way), distance (a plane or a point `offset` from a plane), concentric (two round faces on one axis), insert (two round edges at one centre: only a turn is left), parallel, perpendicular, angle (two planes or axes), tangent (a cylinder resting on a plane), point_on_axis, or center (a plane aligned to the midplane of two parallel faces; at least one side needs `faces`). Case, spaces, `_` and `-` are ignored; coincident, axis and centered are also taken.",
            "type": "string",
            "minLength": 1
        })
    }
}

/// A reference of a Combine's placement: a joint origin as joint.create takes a side, or the
/// reference as the feature saves it (`{occurrence, inside?, snap}`), which a Redefine sends back.
/// Kept as given, for the handler.
#[derive(Clone, Debug, PartialEq)]
pub struct CombineRefArg(pub Value);

impl CombineRefArg {
    fn read(v: &Value) -> Result<Self, String> {
        // A between-faces pick names its `faces`, and its `snap` (an object, a joint origin's
        // name or null) is the point it centres, so it is read as joint.create reads it.
        if v.get("faces").is_some() {
            return JointOriginArg::read(v).map(|o| CombineRefArg(o.0));
        }
        match v.get("snap") {
            Some(snap) if v.is_object() && snap.is_object() => Ok(CombineRefArg(v.clone())),
            Some(_) => Err("a saved reference's `snap` must be an object".into()),
            None => JointOriginArg::read(v).map(|o| CombineRefArg(o.0)),
        }
    }
}

impl JsonSchema for CombineRefArg {
    fn schema_name() -> Cow<'static, str> {
        "CombineRefArg".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let pick = generator.subschema_for::<JointOriginArg>();
        json_schema!({
            "description": "A reference: a joint origin as joint.create takes a side, or one as the Combine feature saves it ({occurrence, inside?, snap}).",
            "anyOf": [
                pick,
                {"type": "object", "properties": {"occurrence": {"type": "integer", "minimum": 0}, "inside": {"type": "array", "items": {"type": "integer", "minimum": 0}}, "snap": {"type": "object"}}, "required": ["occurrence", "snap"]}
            ]
        })
    }
}

/// One constraint of a Combine's `placement` (#23542): a rule between a reference on the target
/// and one on the tool, as `assembly.constraint.create` takes its `a` and `b`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct CombineConstraintParam {
    /// The rule, as assembly.constraint.create takes it.
    #[serde(rename = "type")]
    pub kind: ConstraintTypeParam,
    /// The reference on the target, which stays: a joint origin as joint.create takes a side.
    pub target: CombineRefArg,
    /// The reference on the tool, which moves.
    pub tool: CombineRefArg,
    /// The gap from the target's reference to the tool's, in mm or an expression (needed for
    /// distance; a tangent's is on top of the radius). Default: 0.
    #[serde(default)]
    pub offset: Option<JointValue>,
    /// An angle rule's angle, in degrees or an expression (needed for angle).
    #[serde(default)]
    pub angle: Option<JointValue>,
    /// Turn the tool over: its reference along the target's instead of the way the rule puts it.
    /// Default: a mate is against, a flush along, the others as the bodies face now.
    #[serde(default)]
    pub flip: Option<bool>,
}

/// Constrain two parts by a geometric rule between a reference on each: the rule is kept as a
/// joint of the kind it needs (a mate is planar), made where the parts are, so b moves no further
/// than the rule needs and keeps every motion it leaves free. Several constraints between one pair
/// add up. One undo step.
#[derive(Debug, JsonSchema)]
#[schemars(deny_unknown_fields, transform = create_required)]
pub struct CreateConstraintParams {
    /// The rule.
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ConstraintTypeParam")]
    pub kind: Option<ConstraintTypeParam>,
    /// Side a's reference: a joint origin as joint.create takes it. Center needs a planar reference
    /// on each side and a pair of parallel faces (`faces`) on at least one side.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointOriginArg")]
    pub a: Option<JointOriginArg>,
    /// Side b's reference, as `a`; b is the part that moves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointOriginArg")]
    pub b: Option<JointOriginArg>,
    /// The gap from a's reference to b's, in mm or an expression (a mate's or flush's gap, a
    /// distance; needed for distance). Default: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointValue")]
    pub offset: Option<JointValue>,
    /// An angle constraint's angle, in degrees or an expression (needed for angle).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointValue")]
    pub angle: Option<JointValue>,
    /// Turn b over: its reference along a's instead of the way the rule puts it. Default: a mate
    /// is against, a flush along, the others as the parts face now.
    #[serde(default)]
    pub flip: Option<bool>,
    /// A mate between two planar faces: true brings the two faces' centres together, so b moves
    /// sideways as well as across the gap. Default: false, b keeps its place in the plane. Any
    /// other rule or reference is refused.
    #[serde(default)]
    pub center_faces: Option<bool>,
    /// The constraint's name. Default: the rule and the first free number (Mate1).
    #[serde(default)]
    pub name: Option<String>,
    /// Leave out `dof` and `fixed` in the reply. Default: false.
    #[serde(default)]
    pub quiet: Option<bool>,
}

impl<'de> Deserialize<'de> for CreateConstraintParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let m = keys(d)?;
        Ok(CreateConstraintParams {
            kind: given(&m, "type", ConstraintTypeParam::read)?,
            a: given(&m, "a", JointOriginArg::read)?,
            b: given(&m, "b", JointOriginArg::read)?,
            offset: given(&m, "offset", JointValue::read)?,
            angle: given(&m, "angle", JointValue::read)?,
            flip: flag(&m, "flip")?,
            center_faces: flag(&m, "center_faces")?,
            name: text(&m, "name")?,
            quiet: flag(&m, "quiet")?,
        })
    }
}

/// Change a constraint (a joint made with `assembly.constraint.create`) in place: its rule, gap,
/// angle, facing, name or suppression. A new rule must fit the references the constraint has; the gap
/// carries over. The change goes through joint.edit: the values start again where the parts are.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct EditConstraintParams {
    /// The constraint, by id or name.
    pub constraint: IdOrName,
    /// The new rule, as assembly.constraint.create takes it. Default: the rule it has.
    #[serde(default, rename = "type", deserialize_with = "present")]
    pub kind: Option<ConstraintTypeParam>,
    /// The gap: a length, or an expression the constraint follows. Default: the gap it has.
    #[serde(default, deserialize_with = "present")]
    pub offset: Option<LengthExpr>,
    /// An angle rule's angle: an angle, or an expression. Needed to change to angle.
    #[serde(default, deserialize_with = "present")]
    pub angle: Option<AngleExpr>,
    /// True turns b over: from the new rule's way after a type change, else from how it faces now.
    #[serde(default, deserialize_with = "present")]
    pub flip: Option<bool>,
    /// A mate between two planar faces: true brings the two faces' centres together (b moves
    /// sideways as well as across the gap), false leaves b where it is in the plane. Default: as
    /// it is. Any other rule or reference is refused.
    #[serde(default, deserialize_with = "present")]
    pub center_faces: Option<bool>,
    /// The constraint's new name, at most 128 characters once surrounding spaces are cut (the
    /// constraint's own name is taken whatever its length). Blank text changes nothing.
    #[serde(default, deserialize_with = "present")]
    pub name: Option<String>,
    /// Suppress the constraint (true) or bring it back (false).
    #[serde(default, deserialize_with = "present")]
    pub suppressed: Option<bool>,
    /// Leave out the degrees of freedom and the fixed occurrences in the reply.
    #[serde(default, deserialize_with = "present")]
    pub quiet: Option<bool>,
}

/// Add a joint between two occurrences that stay where they are: its frame is a joint origin
/// (`at`, default b's origin), and the joint starts with the origins coinciding as they are. An
/// origin on a or b is kept on its face or hole there, so the joint follows it as the design
/// changes; a circle's also takes the other part's hole or pin centred there on the same axis,
/// when it has one, so the joint follows both. One undo step.
#[derive(Debug, JsonSchema)]
#[schemars(deny_unknown_fields, transform = as_built_required)]
pub struct AsBuiltJointParams {
    // `type`, `a` and `b` are optional in the type and required in the schema
    // (`as_built_required`), as in `CreateJointParams`.
    /// The joint's type, as joint.create takes it.
    #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointTypeParam")]
    pub kind: Option<JointTypeParam>,
    /// Occurrence a, by id or name; it stays where it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OccurrenceKey")]
    pub a: Option<OccurrenceKey>,
    /// Occurrence b, by id or name; it stays where it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OccurrenceKey")]
    pub b: Option<OccurrenceKey>,
    /// The joint's frame: a joint origin, as joint.create takes one. Default: b's origin, which is
    /// fixed in both parts: for a part in a hole give the hole's `circle`, which the joint follows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointOriginArg")]
    pub at: Option<JointOriginArg>,
    /// The joint's name. Default: its type, `Joint` and the first number no joint's name has.
    /// Blank text gives the default.
    #[serde(default)]
    pub name: Option<String>,
    /// The limits of each value: [min, max] pairs, with null for a value without limits. Default:
    /// none.
    #[serde(default)]
    pub limits: Option<JointLimits>,
    /// Leave out `dof` and `fixed` in the reply. Default: false.
    #[serde(default)]
    pub quiet: Option<bool>,
    /// Not a value of this joint, which starts at zero: only whether `values` is given matters.
    /// Given, a relation type is not started from where its parts are.
    #[serde(default)]
    pub values: Option<Value>,
    /// Like `values`: only whether it is given matters.
    #[serde(default)]
    pub value: Option<Value>,
}

fn as_built_required(schema: &mut Schema) {
    require(schema, "type");
    require(schema, "a");
    require(schema, "b");
}

impl<'de> Deserialize<'de> for AsBuiltJointParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let m = keys(d)?;
        Ok(AsBuiltJointParams {
            kind: given(&m, "type", JointTypeParam::read)?,
            a: given(&m, "a", OccurrenceKey::read)?,
            b: given(&m, "b", OccurrenceKey::read)?,
            at: given(&m, "at", JointOriginArg::read)?,
            limits: listed(&m, "limits", JointLimits::read)?,
            name: text(&m, "name")?,
            quiet: flag(&m, "quiet")?,
            values: m.get("values").cloned(),
            value: m.get("value").cloned(),
        })
    }
}

/// Set a joint's values by hand, as far as its limits, contact sets and closed loops allow; the
/// other joints of a closed loop follow, and the motion stops where the loop can no longer close.
/// A value driven drops the expression joint.create gave it. Give `value` or `values`, or `index`
/// with `value` to drive one coordinate while the others follow.
#[derive(Debug, JsonSchema)]
#[schemars(deny_unknown_fields, transform = drive_required)]
pub struct DriveJointParams {
    // `joint` is optional in the type and required in the schema (`drive_required`): left out,
    // the handler refuses it with its own message.
    /// The joint, by id or name. A rigid joint does not move.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointKey")]
    pub joint: Option<JointKey>,
    /// The values to drive to: one per coordinate (angles in degrees, distances in mm, or
    /// expressions worked out once). A value not given keeps its own. Not with `index`.
    #[serde(default)]
    pub values: Option<JointValues>,
    /// One value: the joint's first coordinate, or with `index` the one that `index` names. Used
    /// when `values` is not a list; ignored (and not checked) when it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointValue")]
    pub value: Option<JointValue>,
    /// Drive only this coordinate, counted from zero (0 for a revolute joint's angle); the others
    /// follow. Goes with `value`, not `values`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "u64")]
    pub index: Option<u64>,
    /// Leave out `dof` and `fixed` in the reply. Default: false.
    #[serde(default)]
    pub quiet: Option<bool>,
    /// A frame of a drag: the reply says `continuous`, and the app's command line doesn't echo it.
    /// Default: false.
    #[serde(default)]
    pub continuous: Option<bool>,
    /// Where a contact check runs past its sample or work budget: false fails the drive; true
    /// stops it at the last placement checked clear (`stopped_by_budget`). Default: false.
    #[serde(default)]
    pub stop_at_budget: Option<bool>,
    /// Joints that keep the values they have now while the rest of a closed loop follows: the
    /// second axis of a universal joint, say, while the first is driven. The drive stops where the
    /// loop cannot close with them there. Not the driven joint, nor one a motion link sets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointKeyList")]
    pub keep: Option<JointKeyList>,
}

fn drive_required(schema: &mut Schema) {
    require(schema, "joint");
    // The handler refuses a call with neither (`give value or values`), and one with `index` and
    // `values`.
    schema.insert("anyOf".into(), json!([{"required": ["value"]}, {"required": ["values"]}]));
    schema.insert("not".into(), json!({"required": ["index", "values"]}));
}

impl<'de> Deserialize<'de> for DriveJointParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let m = keys(d)?;
        let joint = given(&m, "joint", JointKey::read)?;
        // `index`, once given (`null` included), must name a coordinate of the joint.
        let index = match m.get("index") {
            None => None,
            Some(v) => Some(v.as_u64().ok_or_else(|| D::Error::custom(whole("index is outside this joint's coordinates")))?),
        };
        let (values, value) = if index.is_some() {
            // One coordinate: `values` is refused, whatever it holds, and `value` is read.
            if m.contains_key("values") {
                return Err(D::Error::custom(whole("index goes with value, not values")));
            }
            (None, given(&m, "value", JointValue::read)?)
        } else {
            let values = listed(&m, "values", JointValues::read)?;
            // `value` is read only when `values` is not a list.
            let value = if values.is_some() { None } else { given(&m, "value", JointValue::read)? };
            (values, value)
        };
        Ok(DriveJointParams {
            joint,
            values,
            value,
            index,
            quiet: flag(&m, "quiet")?,
            continuous: flag(&m, "continuous")?,
            stop_at_budget: flag(&m, "stop_at_budget")?,
            keep: listed(&m, "keep", |v| JointKeyList::read(v).map_err(|e| e.replace("`joints`", "`keep`")))?,
        })
    }
}

/// Set one of a joint's value limits, or clear it. A value already past the new limit moves to
/// it. Give `min` and `max` together, or neither to clear.
#[derive(Debug, JsonSchema)]
#[schemars(deny_unknown_fields, transform = limits_required)]
pub struct JointLimitsParams {
    // `joint` is optional in the type and required in the schema, as in `DriveJointParams`.
    /// The joint, by id or name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointKey")]
    pub joint: Option<JointKey>,
    /// Which value, counted from zero (0 for a revolute joint's angle); a negative number is 0
    /// and a fraction is refused. Default: 0.
    #[serde(default)]
    pub index: Option<f64>,
    /// The lowest the value goes, in degrees or mm, or an expression. With `max`; leave both out
    /// to clear the limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointValue")]
    pub min: Option<JointValue>,
    /// The highest the value goes, as `min`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointValue")]
    pub max: Option<JointValue>,
    /// Leave out `dof` and `fixed` in the reply. Default: false.
    #[serde(default)]
    pub quiet: Option<bool>,
}

fn limits_required(schema: &mut Schema) {
    require(schema, "joint");
    schema.insert("dependentRequired".into(), json!({"min": ["max"], "max": ["min"]}));
}

impl<'de> Deserialize<'de> for JointLimitsParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let m = keys(d)?;
        let joint = given(&m, "joint", JointKey::read)?;
        let index = number(&m, "index")?;
        // Both or neither, `null` counted as given; the minimum is read first.
        let (min, max) = match (m.get("min"), m.get("max")) {
            (Some(lo), Some(hi)) => {
                let lo = JointValue::read(lo).map_err(|e| D::Error::custom(whole(e)))?;
                (Some(lo), Some(JointValue::read(hi).map_err(|e| D::Error::custom(whole(e)))?))
            }
            (None, None) => (None, None),
            _ => return Err(D::Error::custom(whole("give both `min` and `max`, or neither to clear"))),
        };
        Ok(JointLimitsParams { joint, index, min, max, quiet: flag(&m, "quiet")? })
    }
}

/// Delete a joint (and the motion links it is in), a joint origin or a motion link. Give
/// `origin` to delete a joint origin, or else `link` to delete a motion link, or else `joint`.
/// With `origin` or `link` the other keys are not read. One undo step.
#[derive(Debug, JsonSchema)]
#[schemars(deny_unknown_fields, transform = delete_required)]
pub struct DeleteJointParams {
    /// The joint origin to delete, by name. Wins over `link` and `joint`.
    #[serde(default)]
    pub origin: Option<String>,
    /// The motion link to delete, by its index in `joint.list`'s `links` (a negative number is
    /// 0, a fraction is refused). Wins over `joint`; not read when `origin` is given.
    #[serde(default)]
    pub link: Option<f64>,
    /// The joint to delete, by id or name. Read only without `origin` and `link`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointKey")]
    pub joint: Option<JointKey>,
    /// Leave out `dof` and `fixed` in the reply. Read only when a joint is deleted. Default:
    /// false.
    #[serde(default)]
    pub quiet: Option<bool>,
}

fn delete_required(schema: &mut Schema) {
    // The handler refuses a call with none of them (`joint must be an id or a name`).
    schema.insert("anyOf".into(), json!([{"required": ["origin"]}, {"required": ["link"]}, {"required": ["joint"]}]));
}

impl<'de> Deserialize<'de> for DeleteJointParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let m = keys(d)?;
        let unread = |origin, link| DeleteJointParams { origin, link, joint: None, quiet: None };
        // The modes, in the handler's order: a joint origin's name, a link's number, a joint.
        match m.get("origin") {
            Some(Value::String(name)) => return Ok(unread(Some(name.clone()), None)),
            None | Some(Value::Null) => {}
            Some(_) => return Err(D::Error::custom(whole("`origin` must be the name of a joint origin"))),
        }
        match m.get("link") {
            Some(Value::Number(n)) if n.as_f64().and_then(params::finite).is_some() => return Ok(unread(None, n.as_f64())),
            None | Some(Value::Null) | Some(Value::Number(_)) => {}
            Some(_) => return Err(D::Error::custom(whole("`link` must be a motion link's index, a number"))),
        }
        Ok(DeleteJointParams { origin: None, link: None, joint: given(&m, "joint", JointKey::read)?, quiet: flag(&m, "quiet")? })
    }
}

/// What every joint command that moves parts reports: the joints that disagree with the solved
/// placement, and those it could not apply.
/// Unless `quiet`, also each occurrence's degrees of freedom and the occurrences fixed in place.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SolveReport {
    /// The joints that disagree with the placement found through others.
    pub conflicts: Vec<JointProblem>,
    /// The joints that could not be applied (a lost origin, an expression that no longer works).
    pub errors: Vec<JointProblem>,
    /// Each occurrence's remaining degrees of freedom (6 free, 0 fixed). Left out with `quiet`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dof: Option<Vec<OccurrenceDof>>,
    /// The occurrences fixed in place (grounded, or the root), by id. Left out with `quiet`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixed: Option<Vec<u64>>,
}

/// What `joint.limits` and `joint.solve` return: the solve.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SolveResult {
    #[serde(flatten)]
    pub solved: SolveReport,
    /// With `dof_free_only`: how many occurrences were left out of `dof`. Left out when none were.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub omitted: Option<Omitted>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `joint.create` and `joint.as_built` return: the solve after the joint is added.
#[derive(Debug, Serialize, JsonSchema)]
pub struct JointAddedResult {
    #[serde(flatten)]
    pub solved: SolveReport,
    /// The new joint, by id.
    pub joint: u64,
    /// Its name.
    pub name: String,
    /// The Capture Position marker that recorded the move the joint made, which the joint holds
    /// from. Left out when the joint moved nothing or `capture` was false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marker: Option<u64>,
    /// A value that starts inside its limits, not where it was given: the part moved there as it
    /// was joined; or a joint between two grounded parts that don't meet where it puts them, which
    /// moves neither (#12867); or a joint between two parts that an import's rigid group holds
    /// together, which moves neither until `component.unlock` releases them (#40329); or a `face`
    /// point on the border between faces: which one was taken, and the others there. Left out when
    /// there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// The unit of a joint value.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ValueUnit {
    /// Degrees: an angle.
    Deg,
    /// Millimetres: a distance.
    Mm,
}

/// One of a joint's values, as `joint.list` gives it (rounded for reading).
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct NamedValue {
    /// The coordinate's name (angle, distance, slide, …).
    pub name: String,
    /// Its value, in `unit`.
    pub value: f64,
    /// `deg` for an angle, `mm` for a distance.
    pub unit: ValueUnit,
    /// Its limits [min, max] in `unit`, or `null` for none.
    pub limits: Option<[f64; 2]>,
    /// What a simulator reads for it (`joint.dynamics`), or `null` for none saved.
    pub dynamics: Option<ValueDynamics>,
}

/// A joint value's saved dynamics, in SI (`joint.dynamics`); each `null` when not set.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, JsonSchema)]
pub struct ValueDynamics {
    /// The most force or torque, in N or N m.
    pub effort: Option<f64>,
    /// The highest speed, in m/s or rad/s.
    pub velocity: Option<f64>,
    /// Damping, in N s/m or N m s/rad.
    pub damping: Option<f64>,
    /// Friction, in N or N m.
    pub friction: Option<f64>,
    /// The rotor inertia a motor adds at the joint, in kg m² or kg.
    pub armature: Option<f64>,
    /// The position drive, `null` when there is none.
    pub drive: Option<JointDriveResult>,
}

/// A joint's type as the replies name it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum JointKindName {
    Rigid,
    Revolute,
    Slider,
    Cylindrical,
    PinSlot,
    Planar,
    Ball,
    Parallel,
    Perpendicular,
    Angle,
    PointOnPlane,
    PointOnLine,
    LineOnPlane,
}

/// The expressions a joint's numbers follow, over the design's parameters.
#[derive(Debug, Serialize, JsonSchema)]
pub struct JointExpressions {
    /// The lateral x offset's expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset_x: Option<String>,
    /// The lateral y offset's expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset_y: Option<String>,
    /// The offset's expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<String>,
    /// The angle's expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<String>,
    /// The expression of each value by index, `null` for a value that is a number.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<Option<String>>,
    /// The expressions of each value's limits by index, as `[minimum, maximum]`, `null` for an
    /// end that is a number.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub limits: Vec<[Option<String>; 2]>,
}

/// A joint origin's snap as saved, in the component's coordinates.
pub struct SnapShape;

impl JsonSchema for SnapShape {
    fn schema_name() -> Cow<'static, str> {
        "Snap".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let point = json!({"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3});
        let face_pick = json!({"type": "object", "properties": {"pick": point, "face": {"type": "string"}}, "required": ["pick", "face"]});
        json_schema!({
            "description": "Where a joint origin sits on its component's geometry, as saved. For between_faces, a and b each hold a pick and a persistent face name, and optional snap holds the inner snap projected onto their midplane. For sketch_point, sketch is the sketch feature id and point is the point reference string. Points and directions are [x, y, z].",
            "type": "object",
            "properties": {
                "type": {"enum": ["frame", "face_center", "circle_center", "edge", "point", "plane", "between_faces", "axis", "sketch_point"]},
                "a": face_pick, "b": face_pick,
                "snap": {"type": "object", "properties": {"type": {"enum": ["frame", "face_center", "circle_center", "edge", "point", "plane", "axis", "sketch_point"]}}, "required": ["type"]},
                "origin": point, "pick": point, "z": point,
                "slot_faces": slot_faces_schema(),
                "point": {"anyOf": [point, {"type": "string"}]},
                "sketch": {"type": "integer", "minimum": 0},
                "x": {"description": "A direction [x, y, z], or {face, pick?}: a face the turn is taken from."},
                "face": {"type": "string"}, "end": {"type": "string"}, "edge": {"type": "string"}, "corner": {"type": "string"},
                "past_chamfer": {"description": "Reach the flat end over widening internal cones from the cylindrical wall.", "type": "boolean", "default": false},
                "axis": {"type": "object"}
            },
            "required": ["type"]
        })
    }
}

/// A motion link's coupling: the geometry its ratio comes from.
pub struct CouplingShape;

impl JsonSchema for CouplingShape {
    fn schema_name() -> Cow<'static, str> {
        "Coupling".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "What the link's ratio is worked out from: `type` is gear (ra, rb, internal?, reverse?), rack_pinion (radius, reverse?), screw (pitch, reverse?) or cam (profile, follower, tip?, reverse?), with the keys that type holds.",
            "type": "object",
            "properties": {"type": {"enum": ["gear", "rack_pinion", "screw", "cam"]}},
            "required": ["type"]
        })
    }
}

/// A cam's follower travel over one turn of the cam.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CamLift {
    /// The follower's lowest value, in `unit`.
    pub min: f64,
    /// Its highest value.
    pub max: f64,
    /// `max` less `min`.
    pub rise: f64,
    /// `deg` for an oscillating follower, `mm` for a translating one.
    pub unit: ValueUnit,
}

/// A motion link, as `joint.list` and `joint.inspect` give it: b's value follows a's.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LinkInfo {
    /// The driving joint, by id.
    pub a: u64,
    /// The driving value's index.
    pub ia: usize,
    /// The driven joint, by id.
    pub b: u64,
    /// The driven value's index.
    pub ib: usize,
    /// b's units per a's, per degree: b = ratio · a + offset. A cam has a `lift` instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ratio: Option<f64>,
    /// In b's units (`unit`).
    pub offset: f64,
    /// The expression the offset follows, as typed (over the design's parameters, in b's units),
    /// when it was given as one: a parameter change moves the offset to what it gives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset_expr: Option<String>,
    /// b's unit.
    pub unit: ValueUnit,
    /// What the ratio is worked out from, for a gear, a rack and pinion, a screw or a cam.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "CouplingShape")]
    pub coupling: Option<Coupling>,
    /// Why the coupling, or the offset's expression, can't be worked out now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// A cam's follower travel: `null` when its table is not whole (a hand-edited file). Only for
    /// a cam.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lift: Option<Option<CamLift>>,
    /// The link is a cam of a linked design, between the joints a flexible occurrence of it has
    /// here. It follows the travel that design worked out, has a `lift` and no `coupling`, and
    /// can't be changed here: change the cam in the linked design, then update the link.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub carried_cam: bool,
}

/// A joint origin's frame in the world.
#[derive(Debug, Serialize, JsonSchema)]
pub struct JointFrame {
    /// The origin [x, y, z], in mm.
    pub origin: [f64; 3],
    /// The z axis [x, y, z].
    pub z: [f64; 3],
}

/// A joint as `joint.list` gives it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ListedJoint {
    /// The joint, by id.
    pub id: u64,
    /// Its name.
    pub name: String,
    /// Its type.
    #[serde(rename = "type")]
    #[schemars(with = "JointKindName")]
    pub kind: JointKind,
    /// Side a's occurrence, by id.
    pub a: u64,
    /// Side b's occurrence, by id.
    pub b: u64,
    /// The occurrences inside `a`, by id, down to the one side a is on: that copy of it. Left
    /// out for a side on `a` itself.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub a_inside: Vec<u64>,
    /// The occurrences inside `b`, by id, down to the one side b is on. Left out for a side on
    /// `b` itself.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub b_inside: Vec<u64>,
    /// Its values as the solver places them (after motion links), with their limits.
    pub values: Vec<NamedValue>,
    /// Whether b's z lies along a's.
    pub flip: bool,
    /// Whether larger values of a revolute joint turn b clockwise about a's z. Left out when not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reverse: bool,
    /// The distance from a's frame to b's along z, in mm.
    pub offset: f64,
    /// The offsets along a's frame x and y, in mm, before the joint's motion.
    pub offset_xy: [f64; 2],
    /// The fixed turn from a's frame to b's about z, in degrees, before the joint's motion: the
    /// values turn b on from there. An angle relation's tilt from mated.
    pub angle: f64,
    /// Whether the joint is suppressed (it places nothing).
    pub suppressed: bool,
    /// Whether the joint places nothing now though it isn't suppressed itself: a part it joins is
    /// not placed (the active configuration suppresses it, the pattern that placed it is
    /// suppressed or rolled back, or nothing places the component it is in), or the position marker it is held from is rolled back. Left
    /// out when it isn't.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub inactive: bool,
    /// Whether the joint is shown in the viewport.
    pub visible: bool,
    /// The direction in the world along which `offset` is measured (a's frame z), `null` when a's
    /// origin is lost: a positive `offset` puts b that far along it (#24112).
    pub offset_axis_world: Option<[f64; 3]>,
    /// Side a's frame in the world, `null` when its origin is lost.
    pub frame_a: Option<JointFrame>,
    /// Side b's frame in the world, `null` when its origin is lost.
    pub frame_b: Option<JointFrame>,
    /// The expressions the joint follows. Left out when it has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointExpressions")]
    pub expressions: Option<JointExprs>,
    /// The assembly constraint the joint was made as (mate, flush…). Left out for a joint made
    /// as a joint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub constraint: Option<Constraint>,
}

/// A named joint origin.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ListedOrigin {
    /// Its name.
    pub name: String,
    /// The occurrence it is on, by id.
    pub occurrence: u64,
}

/// Joints joined to nothing grounded, which the solver holds afloat: it keeps one of their parts
/// where the design has it and places the rest, so driving them moves nothing.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FloatingChain {
    /// The chain's occurrences, by name.
    pub occurrences: Vec<String>,
    /// Its joints, by name. Driving them moves nothing.
    pub joints: Vec<String>,
}

/// What `joint.list` returns: the solve, then every joint, motion link and joint origin.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ListJointsResult {
    #[serde(flatten)]
    pub solved: SolveReport,
    /// Every joint.
    pub joints: Vec<ListedJoint>,
    /// Every motion link, by its index.
    pub links: Vec<LinkInfo>,
    /// Every named joint origin.
    pub origins: Vec<ListedOrigin>,
    /// Joint chains joined to nothing grounded (with a joint filter, only the chains holding a
    /// joint it keeps).
    pub floating: Vec<FloatingChain>,
    /// Every rigid group: the parts an import placed, held where they are in their parents, one
    /// row however many parts it holds. Absent when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rigid_groups: Vec<ListedRigidGroup>,
    /// What the filters left out. Left out when nothing was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub omitted: Option<Omitted>,
    /// Every joint in a few numbers, with `summary`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<JointSummary>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A rigid group as `joint.list` gives it.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ListedRigidGroup {
    /// Its id.
    pub id: u64,
    /// Its name: the component's when it was made.
    pub name: String,
    /// The import's component; `component.unlock` on it releases the parts.
    pub component: u64,
    /// How many occurrences it holds.
    pub members: usize,
}

/// The rows a filter left out of a reply, counted so that a caller knows they are there.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct Omitted {
    /// How many joints were left out.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub joints: usize,
    /// Those joints by type (as `type` names them).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub by_type: BTreeMap<String, usize>,
    /// How many floating chains were left out.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub floating: usize,
    /// How many occurrences were left out of `dof`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub dof: usize,
}

impl Omitted {
    /// `Some` when something was left out.
    pub fn some(self) -> Option<Self> {
        (self.joints > 0 || self.floating > 0 || self.dof > 0).then_some(self)
    }
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// Every joint in a few numbers, for an assembly too large to read row by row.
#[derive(Debug, Serialize, JsonSchema)]
pub struct JointSummary {
    /// How many joints there are.
    pub joints: usize,
    /// How many of each type (as `type` names them).
    pub by_type: BTreeMap<String, usize>,
    /// How many are suppressed.
    pub suppressed: usize,
    /// The rigid joints that hold components' contents together (an imported assembly's
    /// placements), one row per component: the innermost component holding both ends of each.
    /// The largest first, at most 20.
    pub rigid_groups: Vec<RigidGroupSummary>,
    /// The components past the first 20 in `rigid_groups`, counted. Left out when there are none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub more_rigid_groups: Option<MoreRigidGroups>,
}

/// The smaller rigid groups a summary counts instead of listing.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MoreRigidGroups {
    /// How many components.
    pub groups: usize,
    /// How many rigid joints they hold between them.
    pub joints: usize,
}

/// The rigid joints holding one component's contents together.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RigidGroupSummary {
    /// The component, by id.
    pub component: u64,
    /// Its name.
    pub name: String,
    /// How many rigid joints hold its contents.
    pub joints: usize,
    /// How many occurrences they tie together.
    pub members: usize,
}

/// List the joints, motion links and joint origins, with the solve. With no filter every joint is
/// listed, as always; the filters keep a joint only when it passes all of them, and `omitted` then
/// counts what they left out.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ListJointsParams {
    /// Leave out `dof` and `fixed` in the reply. Default: false.
    #[serde(default)]
    pub quiet: Option<bool>,
    /// Keep only joints of these types (as the reply's `type` names them). Default: every type.
    #[serde(default)]
    pub kinds: Option<Vec<JointTypeParam>>,
    /// Leave out every rigid joint. Default: false.
    #[serde(default)]
    pub exclude_rigid: Option<bool>,
    /// Leave out the rigid joints that hold a component's contents together (an imported
    /// assembly's placements: both ends inside the same component other than the root, as
    /// `component.unlock` removes them). Rigid joints between top-level parts stay. Default: false.
    #[serde(default)]
    pub exclude_rigid_groups: Option<bool>,
    /// Keep only joints that let something move: leave out rigid joints, suppressed joints and
    /// `inactive` ones (they place nothing). Default: false.
    #[serde(default)]
    pub moving_only: Option<bool>,
    /// Keep only joints with an end at one of these occurrences (by id or name) or at an
    /// occurrence placed inside one, at any depth (a component placed twice shares its contents,
    /// so they count for both); `dof` then lists only those occurrences. The root (0) matches
    /// only joints on the root itself. Default: every joint.
    #[serde(default)]
    pub occurrences: Option<Vec<OccurrenceKey>>,
    /// In `dof`, list only the occurrences that can still move (dof above 0); `omitted.dof`
    /// counts the others. Default: false.
    #[serde(default)]
    pub dof_free_only: Option<bool>,
    /// Add `summary`: every joint counted by type, the suppressed ones, and the rigid joints that
    /// hold components' contents, one row per component. Default: false.
    #[serde(default)]
    pub summary: Option<bool>,
}

/// Re-place the occurrences from the joints, and report conflicts, errors and degrees of freedom.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SolveJointsParams {
    /// Leave out `dof` and `fixed` in the reply. Default: false.
    #[serde(default)]
    pub quiet: Option<bool>,
    /// In `dof`, list only the occurrences that can still move (dof above 0); `omitted.dof`
    /// counts the others. Default: false.
    #[serde(default)]
    pub dof_free_only: Option<bool>,
}

/// Say what a joint is defined by and attached to: its two origins (the snap as saved, and the
/// feature, face, edge or sketch curve each name refers to), whether each is found today and why
/// not, its type, offset, angle, flip, values, expressions and motion links. Reads only: nothing
/// changes.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct InspectJointParams {
    /// The joint, by id or name. Default: every joint the filters keep.
    #[serde(default)]
    pub joint: Option<JointKey>,
    /// As `joint.list`'s: only joints of these types. Not used with `joint`.
    #[serde(default)]
    pub kinds: Option<Vec<JointTypeParam>>,
    /// As `joint.list`'s: leave out every rigid joint. Not used with `joint`.
    #[serde(default)]
    pub exclude_rigid: Option<bool>,
    /// As `joint.list`'s: leave out the rigid joints that hold a component's contents together.
    /// Not used with `joint`.
    #[serde(default)]
    pub exclude_rigid_groups: Option<bool>,
    /// As `joint.list`'s: leave out rigid, suppressed and inactive joints. Not used with `joint`.
    #[serde(default)]
    pub moving_only: Option<bool>,
    /// As `joint.list`'s: only joints with an end at (or inside) one of these occurrences. Not
    /// used with `joint`.
    #[serde(default)]
    pub occurrences: Option<Vec<OccurrenceKey>>,
}

/// What a face reference says about the feature that made the face.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum MadeBy {
    /// The feature.
    Feature {
        /// Its id.
        id: u64,
        /// Its name.
        name: String,
        /// Its type.
        #[serde(rename = "type")]
        kind: String,
    },
    /// The feature is gone.
    Gone {
        /// The id the name refers to.
        id: u64,
        /// Why there is none.
        error: String,
    },
}

/// The sketch curve a face was swept from.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum SweptFrom {
    /// The curve, in a sketch the feature takes.
    Curve {
        /// The sketch feature's id.
        id: u64,
        /// Its name.
        name: String,
        /// The curve's id in the sketch.
        curve: String,
        /// The curve's type (line, arc, circle, …).
        curve_type: Option<String>,
    },
    /// No sketch of the feature has the curve.
    Missing {
        /// The curve's id.
        curve: String,
        /// Why there is no such curve.
        error: String,
    },
}

/// What a face's persistent name refers to.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FaceReference {
    /// The persistent name, as saved.
    pub name: String,
    /// A name saved before exact names, so it may not be found again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unverified: Option<bool>,
    /// What the face is in the feature that made it (top, side:c1, …).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role_in_feature: Option<String>,
    /// The feature that made the face.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feature: Option<MadeBy>,
    /// The sketch curve a side face was swept from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sketch: Option<SweptFrom>,
}

/// What an edge's persistent name refers to: its two faces.
#[derive(Debug, Serialize, JsonSchema)]
pub struct EdgeReference {
    /// The persistent name, as saved.
    pub name: String,
    /// What each of the edge's faces refers to.
    pub faces: Vec<FaceReference>,
    /// A name saved before exact names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unverified: Option<bool>,
}

/// A persistent sketch-point reference held by a joint origin (`Snap::SketchPoint`).
#[derive(Debug, Serialize, JsonSchema)]
pub struct SketchPointReference {
    /// The sketch feature id.
    pub sketch: u64,
    /// The sketch feature name (empty if the sketch is gone).
    pub sketch_name: String,
    /// The point reference within the sketch (e.g. `c1.center`, `p1`, `origin`).
    pub point: String,
    /// Why the sketch is missing, when it is gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// What a reference names.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Referent {
    /// A face.
    Face(FaceReference),
    /// An edge.
    Edge(EdgeReference),
    /// A sketch point.
    SketchPoint(SketchPointReference),
}

/// What part of the snap a reference is.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReferenceRole {
    /// The face the origin is on.
    Face,
    /// A round origin's end face.
    End,
    /// The face its x axis is taken from.
    X,
    /// The edge an edge origin is on.
    Edge,
    /// The edge that gives an edge origin's corner.
    Corner,
    /// The sketch point the origin is on.
    SketchPoint,
}

/// A persistent name a joint origin holds, with what it refers to.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Reference {
    /// The part of the snap that holds the name.
    pub role: ReferenceRole,
    #[serde(flatten)]
    pub to: Referent,
}

/// A joint origin's frame in the world.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WorldFrame {
    /// The origin [x, y, z], in mm.
    pub origin: [f64; 3],
    /// The z axis [x, y, z].
    pub z: [f64; 3],
    /// The x axis [x, y, z].
    pub x: [f64; 3],
}

/// One of a joint's origins.
#[derive(Debug, Serialize, JsonSchema)]
pub struct JointSide {
    /// The occurrence the origin is on, by id (0 is the root).
    pub occurrence: u64,
    /// Its name (`root` for the root).
    pub occurrence_name: String,
    /// The component it places, by id.
    pub component: u64,
    /// The component's name (`root` for the root).
    pub component_name: String,
    /// The occurrence names from the top of the assembly down, with `/` between.
    pub path: String,
    /// The occurrences inside it down to the part the snap is on, by id: set for an origin on a
    /// part in a later copy of a sub-assembly. Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inside: Vec<u64>,
    /// The snap as saved, in the component's coordinates.
    #[schemars(with = "SnapShape")]
    pub snap: Snap,
    /// The persistent names the snap holds.
    pub references: Vec<Reference>,
    /// Whether the origin is found now.
    pub resolves: bool,
    /// Where it is in the world. Left out when it is not found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<WorldFrame>,
    /// Why the origin is lost. Left out when it is found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Which end of a motion link a joint is.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum LinkRole {
    /// The joint drives the link.
    Driver,
    /// The joint is driven by it.
    Driven,
}

/// A motion link a joint takes part in.
#[derive(Debug, Serialize, JsonSchema)]
pub struct JointLink {
    /// The link's index.
    pub index: usize,
    /// Whether the joint drives it or is driven by it.
    pub role: LinkRole,
    #[serde(flatten)]
    pub link: LinkInfo,
}

/// A joint as `joint.inspect` gives it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct InspectedJoint {
    /// The joint, by id.
    pub id: u64,
    /// Its name.
    pub name: String,
    /// Its type.
    #[serde(rename = "type")]
    #[schemars(with = "JointKindName")]
    pub kind: JointKind,
    /// Whether the joint is suppressed.
    pub suppressed: bool,
    /// As in `joint.list`: the joint places nothing now though it isn't suppressed itself. Left
    /// out when it isn't so.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub inactive: bool,
    /// Whether the joint is shown in the viewport.
    pub visible: bool,
    /// Whether b's z lies along a's.
    pub flip: bool,
    /// Whether larger values of a revolute joint turn b clockwise about a's z. Left out when not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reverse: bool,
    /// The distance from a's frame to b's along z, in mm.
    pub offset: f64,
    /// The offsets along a's frame x and y, in mm, before the joint's motion.
    pub offset_xy: [f64; 2],
    /// The direction in the world along which `offset` is measured (a's frame z), `null` when a's
    /// origin is lost (#24112).
    pub offset_axis_world: Option<[f64; 3]>,
    /// The turn about that distance, in degrees.
    pub angle: f64,
    /// Its values as the solver places them, as joint.list gives them.
    pub values: Vec<NamedValue>,
    /// The names of its coordinates.
    pub dofs: Vec<String>,
    /// Side a.
    pub a: JointSide,
    /// Side b.
    pub b: JointSide,
    /// The motion links it takes part in.
    pub links: Vec<JointLink>,
    /// Why the solve could not apply it.
    pub errors: Vec<String>,
    /// Where it disagrees with the placement found through other joints.
    pub conflicts: Vec<String>,
    /// The loop behind each of its conflicts: the joints and occurrences around it and the origins
    /// that close it, by name. Left out when it has no conflict.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conflict_details: Vec<JointProblem>,
    /// The expressions it follows. Left out when it has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointExpressions")]
    pub expressions: Option<JointExprs>,
    /// The assembly constraint it was made as (mate, flush…). Left out for a joint made as a joint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub constraint: Option<Constraint>,
}

/// What `joint.inspect` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct InspectJointResult {
    /// The joint asked for, or every joint the filters keep.
    pub joints: Vec<InspectedJoint>,
    /// What the filters left out. Left out when nothing was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub omitted: Option<Omitted>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// One driven value that ended up elsewhere than asked.
#[derive(Debug, Serialize, JsonSchema)]
pub struct HeldValue {
    /// The coordinate's name.
    pub name: String,
    /// The value asked for, in `unit`.
    pub requested: f64,
    /// The value it has, in `unit`.
    pub value: f64,
    /// `deg` or `mm`.
    pub unit: ValueUnit,
    /// Why: a motion link sets it, a limit holds it, contact or a closed loop stopped it.
    pub why: String,
}

/// Another joint's value that a drive changed: the joint is in a closed loop with the driven one.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FollowedValue {
    /// The joint, by id.
    pub joint: u64,
    /// The joint's name.
    pub joint_name: String,
    /// The coordinate's name.
    pub name: String,
    /// The value it had before the drive, in `unit`.
    pub from: f64,
    /// The value it has now, in `unit`.
    pub to: f64,
    /// `deg` or `mm`.
    pub unit: ValueUnit,
}

/// Where contact stopped a drive.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ContactStop {
    /// One of the bodies that touch.
    pub a: String,
    /// The other.
    pub b: String,
    /// How far from the start to the asked-for values the drive got (0 to 1).
    pub fraction: f64,
}

/// Where a closed loop stopped a drive.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LoopStop {
    /// The joint whose loop opens first, by name.
    pub joint: String,
    /// How far from the start to the asked-for values the drive got (0 to 1).
    pub fraction: f64,
}

/// Where a contact check's budget stopped a drive (`stop_at_budget`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BudgetStop {
    /// Which budget ran out: `samples`, `work` or `intersections`; or `frame`, a reach's `frame_checks`.
    pub budget: String,
    /// How far from the start to the asked-for values the drive got (0 to 1).
    pub fraction: f64,
}

/// What `joint.drive` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DriveJointResult {
    #[serde(flatten)]
    pub solved: SolveReport,
    /// The joint driven, by id.
    pub joint: u64,
    /// Its values now, as joint.list gives them.
    pub values: Option<Vec<NamedValue>>,
    /// True for a `continuous` call; left out otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuous: Option<bool>,
    /// The bodies that touched, when contact stopped the drive short; `null` otherwise.
    pub stopped_by_contact: Option<ContactStop>,
    /// The closed loop that stopped the drive short; `null` otherwise.
    pub stopped_by_loop: Option<LoopStop>,
    /// With `stop_at_budget`: the budget that stopped the drive short; left out otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_by_budget: Option<BudgetStop>,
    /// Whether any occurrence moved.
    pub moved: bool,
    /// The values asked for, in the same form as `values`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested: Option<Vec<NamedValue>>,
    /// Each driven value that ended up elsewhere than asked, and why. Left out when there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<Vec<HeldValue>>,
    /// The values of other joints the drive changed, because a closed loop joins them to the driven
    /// one, at most 100. A value a motion link sets is not listed. Left out when there is none, and
    /// for a `continuous` call. `keep` holds a joint where it is instead.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub followed: Vec<FollowedValue>,
    /// How many more there are than `followed` lists. Left out when it lists them all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub followed_omitted: Option<usize>,
    /// Why the joint can move nothing: it is suppressed, its origins are lost, an import's rigid
    /// group holds both its parts (`component.unlock` releases them), its chain joins nothing
    /// grounded, the position marker it is held from is rolled back, or, when nothing moved, the
    /// first held value's reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The occurrence joined to nothing grounded, when that is the reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unconnected: Option<String>,
    /// A value asked for beyond its joint's limits is held at the limit: one warning for each such
    /// value, saying how far past which limit it was. Left out when there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `joint.delete` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DeleteJointResult {
    #[serde(flatten)]
    pub deleted: JointDeleted,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What was deleted.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum JointDeleted {
    /// A joint origin (`origin`).
    Origin {
        /// The origin's name.
        deleted_origin: String,
        /// How many joints there are (the joints are not deleted with it).
        joints: usize,
    },
    /// A motion link (`link`).
    Link {
        /// The link's index.
        deleted_link: usize,
    },
    /// A joint, with the motion links it was in; the rest is re-solved.
    Joint {
        #[serde(flatten)]
        solved: SolveReport,
        /// The joint's id.
        deleted: u64,
    },
}

// ---------------------------------------------------------------------------------------------
// joint.origin, joint.rigid_group, joint.reach, joint.motion_link, joint.gear, joint.rack_pinion,
// joint.screw and joint.cam (#13185).
//
// As above: each key reads as its handler reads it and fails with the handler's message, and a key
// the handler refuses when it is left out is optional in the type and required in the schema. A
// key the handler reads only in some cases (a joint origin's `end`, `on` or `z`, a screw's `a` and
// `b`, a roller's `radius`) is read here in the same cases. Where the handler reads a key
// leniently (a value of the wrong type taken as if the key were left out) the type is stricter,
// which is what warn and strict report.
// ---------------------------------------------------------------------------------------------

/// A point [x, y, z] in mm, or {x, y, z}, as `params::vec3` reads it. Only its schema: the
/// parameter types read their points themselves, with each handler's message.
pub struct WorldPoint;

impl JsonSchema for WorldPoint {
    fn schema_name() -> Cow<'static, str> {
        "WorldPoint".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A point [x, y, z] in mm, or {x, y, z}, each number below 1e9 in size.",
            "anyOf": [
                {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3},
                {"type": "object", "properties": {"x": {"type": "number"}, "y": {"type": "number"}, "z": {"type": "number"}}, "required": ["x", "y", "z"]}
            ]
        })
    }
}

/// A direction [x, y, z] or {x, y, z}, which may not be zero. Only its schema.
pub struct WorldDirection;

impl JsonSchema for WorldDirection {
    fn schema_name() -> Cow<'static, str> {
        "WorldDirection".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A direction [x, y, z] or {x, y, z} of numbers below 1e9 in size, not the zero vector.",
            "anyOf": [
                {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3},
                {"type": "object", "properties": {"x": {"type": "number"}, "y": {"type": "number"}, "z": {"type": "number"}}, "required": ["x", "y", "z"]}
            ]
        })
    }
}

fn vector(v: &Value) -> Option<[f64; 3]> {
    params::vec3(v).map(|p| [p.x, p.y, p.z])
}

/// `key` as `joint.reach` reads a point (`direction` false) or a direction: finite and under 1e9
/// in length; a direction not zero. `null` is refused, not read as absent.
fn reach_vector<E: serde::de::Error>(m: &Map<String, Value>, key: &str, direction: bool) -> Result<Option<[f64; 3]>, E> {
    let Some(v) = m.get(key) else { return Ok(None) };
    let found = params::vec3(v).filter(|v| v.is_finite() && v.len() < 1e9);
    let found = if direction { found.and_then(Vec3::normalized) } else { found };
    match found {
        Some(_) => Ok(vector(v)),
        None if direction => Err(E::custom(whole(format!("`{key}` must be a direction [x, y, z]")))),
        None => Err(E::custom(whole(format!("`{key}` must be [x, y, z]")))),
    }
}

/// `key` as the handlers' `link` read: the index of a motion link, a whole number; whether the
/// link exists is the handler's to check.
fn link_index<E: serde::de::Error>(m: &Map<String, Value>, key: &str) -> Result<Option<u64>, E> {
    match m.get(key) {
        None => Ok(None),
        Some(v) => v.as_u64().map(Some).ok_or_else(|| E::custom(whole("no such motion link"))),
    }
}

/// A joint origin as an object or a name, as `origin_param` reads one before it looks at the
/// design (a coupling's round face, a cam's `tip`): the forms of [`JointOriginArg`], and a face
/// given by its name is 1…16384 characters.
fn origin_arg(v: &Value) -> Result<JointOriginArg, String> {
    let named = ["face", "circle"].iter().find_map(|k| v.get(*k).and_then(Value::as_str));
    if let Some(name) = named
        && (name.is_empty() || name.len() > MAX_FACE_NAME)
    {
        return Err(format!("a face name is 1…{MAX_FACE_NAME} characters"));
    }
    JointOriginArg::read(v)
}

/// A coupling's length: a number (mm), an expression (kept as typed, so it follows the
/// parameters), or `{circle: [x, y, z], occurrence?}`, the round face there, by its radius. Kept
/// as given, for the handler.
#[derive(Clone, Debug, PartialEq)]
pub struct CouplingSize(pub Value);

impl CouplingSize {
    /// `v` as `size_param` reads `key`.
    fn read(v: &Value, key: &str) -> Result<Self, String> {
        match v {
            Value::Number(_) => Ok(CouplingSize(v.clone())),
            Value::String(t) if t.len() <= 1000 => Ok(CouplingSize(v.clone())),
            Value::Object(o) if o.contains_key("circle") => origin_arg(v).map(|_| CouplingSize(v.clone())),
            _ => Err(format!("`{key}` must be a length (mm or an expression) or a round face ({{circle: [x, y, z]}})")),
        }
    }
}

impl JsonSchema for CouplingSize {
    fn schema_name() -> Cow<'static, str> {
        "CouplingSize".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<WorldPoint>();
        json_schema!({
            "description": "A length: a number (mm), an expression (text of at most 1000 bytes, kept as typed so it follows the design's parameters), or {circle: [x, y, z], occurrence?}, the round face there, by its radius, read again whenever the design changes. The circle is a point on the round face (not its centre), or the face's name as model.faces lists it.",
            "anyOf": [
                {"type": "number"},
                {"type": "string"},
                {
                    "type": "object",
                    "properties": {
                        "circle": {"description": "A point on the round face, in world coordinates, or its name.", "anyOf": [point, {"type": "string", "minLength": 1}]},
                        "occurrence": {"description": "The occurrence the face is on, by id or name. Default: found from the point, or the named face's component.", "type": ["number", "string"]}
                    },
                    "required": ["circle"]
                }
            ]
        })
    }
}

/// `key`, read by `CouplingSize::read` with the key named in its message.
fn size<E: serde::de::Error>(m: &Map<String, Value>, key: &str) -> Result<Option<CouplingSize>, E> {
    m.get(key).map(|v| CouplingSize::read(v, key).map_err(|e| E::custom(whole(e)))).transpose()
}

/// Two joints `a` and `b`, read in that order.
fn joint_pair<E: serde::de::Error>(m: &Map<String, Value>) -> Result<(Option<JointKey>, Option<JointKey>), E> {
    Ok((given(m, "a", JointKey::read)?, given(m, "b", JointKey::read)?))
}

/// A list of joints by id or name, as `joint.reach` reads `joints`.
#[derive(Clone, Debug, PartialEq)]
pub struct JointKeyList(pub Vec<JointKey>);

impl JointKeyList {
    fn read(v: &Value) -> Result<Self, String> {
        match v {
            Value::Array(items) if items.len() <= MAX_REACH_JOINTS => items.iter().map(JointKey::read).collect::<Result<_, _>>().map(JointKeyList),
            _ => Err(format!("`joints` must be a list of joints (ids or names), at most {MAX_REACH_JOINTS}")),
        }
    }
}

impl JsonSchema for JointKeyList {
    fn schema_name() -> Cow<'static, str> {
        "JointKeyList".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let joint = generator.subschema_for::<JointKey>();
        json_schema!({
            "description": "A list of joints, each by id or name.",
            "type": "array",
            "items": joint,
            "maxItems": MAX_REACH_JOINTS
        })
    }
}

/// The values joints start from, as `joint.reach` reads `from`: `{joint, values}` items. The
/// handler checks each item (its joint, and one finite value for each of the joint's coordinates).
#[derive(Clone, Debug, PartialEq)]
pub struct ReachStarts(pub Vec<Value>);

impl ReachStarts {
    /// `from` as the handler takes it: a list of at most [`MAX_REACH_JOINTS`] items.
    fn read(v: &Value) -> Result<Self, String> {
        match v {
            Value::Array(items) if items.len() <= MAX_REACH_JOINTS => Ok(ReachStarts(items.clone())),
            _ => Err(format!("`from` must be a list of {{joint, values}}, at most {MAX_REACH_JOINTS}")),
        }
    }
}

impl JsonSchema for ReachStarts {
    fn schema_name() -> Cow<'static, str> {
        "ReachStarts".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let joint = generator.subschema_for::<JointKey>();
        json_schema!({
            "description": "Joints and the values each starts from, as joint.list gives them (degrees and mm), one value for each of the joint's coordinates.",
            "type": "array",
            "items": {
                "type": "object",
                "properties": {
                    "joint": joint,
                    "values": {"type": "array", "items": {"type": "number", "exclusiveMinimum": -1e9, "exclusiveMaximum": 1e9}}
                },
                "required": ["joint", "values"]
            },
            "maxItems": MAX_REACH_JOINTS
        })
    }
}

/// Two or more occurrences, by id or name, as `joint.rigid_group` reads them.
#[derive(Clone, Debug, PartialEq)]
pub struct OccurrenceList(pub Vec<OccurrenceKey>);

impl OccurrenceList {
    fn read(v: &Value) -> Result<Self, String> {
        match v {
            Value::Array(items) if (2..=1000).contains(&items.len()) => {
                items.iter().map(OccurrenceKey::read).collect::<Result<_, _>>().map(OccurrenceList)
            }
            _ => Err("`occurrences` must list 2…1000 occurrences".into()),
        }
    }
}

impl JsonSchema for OccurrenceList {
    fn schema_name() -> Cow<'static, str> {
        "OccurrenceList".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let occurrence = generator.subschema_for::<OccurrenceKey>();
        json_schema!({
            "description": "2 to 1000 occurrences, each by id or name.",
            "type": "array",
            "items": occurrence,
            "minItems": 2,
            "maxItems": 1000
        })
    }
}

read_with!(JointKeyList, OccurrenceList);

/// Which follower a cam drives.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum CamFollower {
    /// A point on the cam's outline.
    Knife,
    /// A roller of the given `radius`.
    Roller,
    /// A flat face, square to a slider's line.
    Flat,
}

/// A cam's outline, as `cam_profile` reads it: a sketch's closed profile, or picked edges of the
/// cam's bodies. Whether the sketch, the profile or an occurrence exists, and whether the edges
/// close, is the handler's to check.
#[derive(Clone, Debug, PartialEq)]
pub enum CamProfileParam {
    /// A closed profile of a sketch (its largest by default).
    Sketch { sketch: String, index: Option<u64> },
    /// Points on the edges of the cam's bodies, in world coordinates.
    Edges { edges: Vec<[f64; 3]>, occurrence: Option<OccurrenceKey> },
}

impl CamProfileParam {
    fn read(v: &Value) -> Result<Self, String> {
        // `sketch`, once given (`null` included), makes it a sketch's profile, whatever else it has.
        if let Some(sketch) = v.get("sketch") {
            let sketch = crate::cmd::sketch_key(Some(sketch)).ok_or("`profile.sketch` must be a sketch id or name")?;
            let index = match v.get("index") {
                None => None,
                Some(i) => Some(i.as_u64().ok_or("the sketch has no such closed profile (an open curve makes none)")?),
            };
            return Ok(CamProfileParam::Sketch { sketch, index });
        }
        let Some(Value::Array(points)) = v.get("edges") else {
            return Err("`profile` is {sketch: id|name} or {edges: [[x, y, z], …]}".into());
        };
        if points.is_empty() || points.len() > MAX_PROFILE_EDGES {
            return Err(format!("pick 1 to {MAX_PROFILE_EDGES} edges"));
        }
        let edges = points.iter().map(vector).collect::<Option<Vec<_>>>().ok_or("`edges` are finite [x, y, z] points")?;
        let occurrence = v.get("occurrence").map(OccurrenceKey::read).transpose()?;
        Ok(CamProfileParam::Edges { edges, occurrence })
    }
}

impl JsonSchema for CamProfileParam {
    fn schema_name() -> Cow<'static, str> {
        "CamProfile".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<WorldPoint>();
        let occurrence = generator.subschema_for::<OccurrenceKey>();
        json_schema!({
            "description": "The cam's outline, in a plane square to its axis, read again whenever the design changes: {sketch, index?}, a closed profile of a sketch; or {edges, occurrence?}, points on edges of the cam's bodies that form one closed loop. A call with `sketch` is the first form, whatever else it has.",
            "anyOf": [
                {
                    "type": "object",
                    "properties": {
                        "sketch": {"description": "The sketch, by id or name.", "type": ["number", "string"]},
                        "index": {"description": "Which closed profile of the sketch, counted from zero. Default: the largest.", "type": "integer", "minimum": 0}
                    },
                    "required": ["sketch"]
                },
                {
                    "type": "object",
                    "properties": {
                        "edges": {"description": "Points on edges of the cam's bodies (world coordinates), 1 to 64, which form one closed loop.", "type": "array", "items": point, "minItems": 1, "maxItems": MAX_PROFILE_EDGES},
                        "occurrence": occurrence
                    },
                    "required": ["edges"],
                    "not": {"required": ["sketch"]}
                }
            ]
        })
    }
}

read_with!(CamProfileParam);

/// A joint origin's turn about z: `x` of `joint.origin`.
pub struct OriginX;

fn secondary_axis_x_schema() -> Value {
    json!({"anyOf":[
        {"type":"object","additionalProperties":false,"properties":{"reference":alignment_reference_schema(),"reverse":{"type":"boolean"}},"required":["reference"]},
        {"type":"object","additionalProperties":false,"properties":{"planar_face":{"type":"string","minLength":1,"maxLength":512},"reverse":{"type":"boolean"}},"required":["planar_face"]}
    ]})
}

/// Only the reserved new X form adds restrictions; ignored legacy keys keep their meaning.
fn secondary_axis_origin_schema() -> Value {
    let point = json!({"anyOf": [
        {"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3},
        {"type": "object", "properties": {"x": {"type": "number"}, "y": {"type": "number"}, "z": {"type": "number"}}, "required": ["x", "y", "z"]},
        {"type": "string"}
    ]});
    json!({"anyOf": [
        {"not": {"type": "object", "required": ["x"], "properties": {"x": {"type": "object", "anyOf":[{"required":["reference"]},{"required":["planar_face"]}]}}}},
        {"allOf": [
            {"properties": {"x": secondary_axis_x_schema()}},
            {"anyOf": [
                {"required": ["sketch"]},
                {"required": ["plane"]},
                {"required": ["axis"], "not": {"anyOf": [{"required": ["edge"]}, {"required": ["point"]}]}},
                {"required": ["face"], "properties": {"face": point}},
                {"required": ["circle"], "properties": {"circle": point}}
            ]}
        ]}
    ]})
}

fn check_secondary_axis_request(v: &Value) -> Result<(), String> {
    if faces_param(v)?.is_some() {
        let m = v.as_object().ok_or("a joint origin must be an object")?;
        check_between_faces_origin(m)?;
    }
    if v.get("x").is_some_and(|x| x.get("reference").is_some() || x.get("planar_face").is_some()) {
        let m = v.as_object().ok_or("a secondary axis needs an origin object")?;
        MakeJointOriginParams::check(m)?;
    }
    Ok(())
}

impl JsonSchema for OriginX {
    fn schema_name() -> Cow<'static, str> {
        "OriginX".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let direction = generator.subschema_for::<WorldDirection>();
        let point = generator.subschema_for::<WorldPoint>();
        json_schema!({
            "description": "A world direction, a face's name or {face}, or {reference: {type: construction, feature: id}} for a secondary construction axis on the origin's component. A two-point axis keeps the direction from its first point to its second. Point origins take only a direction.",
            "anyOf": [
                direction,
                {"type": "string", "minLength": 1},
                {"type": "object", "not": {"anyOf":[{"required":["reference"]},{"required":["planar_face"]}]}, "properties": {"face": {"anyOf": [point, {"type": "string", "minLength": 1}]}}, "required": ["face"]},
                secondary_axis_x_schema()
            ]
        })
    }
}

/// A joint origin's face or circle: a point on it, or its name. Only its schema.
pub struct OriginFace;

impl JsonSchema for OriginFace {
    fn schema_name() -> Cow<'static, str> {
        "OriginFace".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<WorldPoint>();
        json_schema!({
            "description": "A point in world coordinates, or a face's name as model.faces lists it (1 to 16384 characters).",
            "anyOf": [point, {"type": "string", "minLength": 1}]
        })
    }
}

/// An explicit frame: its origin and z, and optionally its x. Only its schema.
pub struct OriginFrame;

impl JsonSchema for OriginFrame {
    fn schema_name() -> Cow<'static, str> {
        "OriginFrame".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<WorldPoint>();
        let direction = generator.subschema_for::<WorldDirection>();
        json_schema!({
            "description": "An explicit frame in world coordinates.",
            "type": "object",
            "properties": {
                "origin": {"description": "The frame's origin.", "anyOf": [point]},
                "z": {"description": "The frame's z axis.", "anyOf": [direction]},
                "x": {"description": "The frame's x axis. Default: chosen from z.", "anyOf": [direction]}
            },
            "required": ["origin", "z"]
        })
    }
}

/// A joint origin's plane: a name or key, or a plane definition object. Only its schema.
pub struct OriginPlane;

impl JsonSchema for OriginPlane {
    fn schema_name() -> Cow<'static, str> {
        "OriginPlane".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A plane to sit on: \"XY\", \"XZ\" or \"YZ\" (the design's own), \"o:<ids>/origin/<item>\" (a placement's origin plane), a construction plane's name, or a plane definition object.",
            "anyOf": [{"type": "string", "minLength": 1}, {"type": "object"}]
        })
    }
}

/// A joint origin's axis: a name or key, or an axis definition object. Only its schema.
pub struct OriginAxis;

impl JsonSchema for OriginAxis {
    fn schema_name() -> Cow<'static, str> {
        "OriginAxis".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "An axis to sit on: \"X\", \"Y\" or \"Z\", \"o:<ids>/origin/<item>\" (a placement's origin axis), a construction axis's name, or an axis definition object.",
            "anyOf": [{"type": "string", "minLength": 1}, {"type": "object"}]
        })
    }
}

/// A snap reference projected onto the midplane of a `faces` origin: any joint origin reference
/// on the same occurrence except another `faces`. Only its schema.
pub struct BetweenFacesSnap;

impl JsonSchema for BetweenFacesSnap {
    fn schema_name() -> Cow<'static, str> {
        "BetweenFacesSnap".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A snap reference on the same occurrence whose resolved point is projected onto the midplane between `faces`: a named joint origin or an origin object (face, circle, edge, point, sketch, plane, axis or frame), not another `faces`.",
            "anyOf": [
                {"type": "string", "minLength": 1},
                {"type": "object", "not": {"anyOf": [{"required": ["faces"]}, {"required": ["snap"]}]}}
            ]
        })
    }
}

/// Make a named joint origin: a frame on a face, a round edge, an edge, a point, or given
/// outright, that joints can then take for a side by its name. Give one of `face`, `circle`,
/// `edge`, `point` or `frame`; a face or circle given by its name is found again by name, so the
/// origin follows its face as the design changes. Keys that apply only to some of these (`on` and
/// `corner` to an edge; `end` to a circle) are read only then. `body` puts the origin on that
/// body's placement.
#[derive(Debug, JsonSchema)]
#[schemars(deny_unknown_fields, transform = origin_required)]
pub struct MakeJointOriginParams {
    /// The origin's name. Default: `Joint Origin` and the first number no origin's name has.
    /// Blank text gives the default. A name already taken is refused.
    #[serde(default)]
    pub name: Option<String>,
    /// Robot exports write the origin as a frame of its own: an empty link on a fixed joint.
    /// Default false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub export_frame: Option<bool>,
    /// The occurrence the origin is on, by id or name. Default: the placement of `body`, else
    /// found from the point, or the named face's component.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OccurrenceKey")]
    pub occurrence: Option<OccurrenceKey>,
    /// The placement picked on: occurrence ids from the top of the assembly down, ending at
    /// `occurrence`, so a part in a sub-assembly placed more than once is on that copy. Default:
    /// the occurrence's first placement, or with no occurrence the placement of `body` or else
    /// the placement nearest the pick.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<OccurrencePath>")]
    pub path: Option<Value>,
    /// The centre of a planar face, or a round end of a round face: a point on it, or its name.
    /// The first of `face` and `circle` given by name wins; then the first given as a point of
    /// `face`, `circle`, `edge` and `point`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OriginFace")]
    pub face: Option<Value>,
    /// Two distinct parallel planar faces of one occurrence, a world point on each. Defines the
    /// midplane, independent of their order. Do not also give another reference, `x` or `z`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "[WorldPoint; 2]")]
    pub faces: Option<Value>,
    /// With `faces`: an optional snap reference on the same occurrence whose resolved point is
    /// projected onto the midplane between the two faces (a hole circle, face, edge, point,
    /// sketch point, plane, axis, frame, or named origin — not another `faces`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<BetweenFacesSnap>")]
    pub snap: Option<Value>,
    /// The centre of a round end: a point on its wall or rim, the end's centre, or the round
    /// face's name. The usual form for a hole, which it follows when the part changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OriginFace")]
    pub circle: Option<Value>,
    /// A point on an edge of a planar face: the edge's middle, z out of the face, y into it. On a
    /// round edge that is a point on the rim, not the centre: use `circle` for a hole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "WorldPoint")]
    pub edge: Option<Value>,
    /// A point: the frame's origin there, z along `z` (default: the world's z), x along `x`. It is
    /// fixed in the part unless `slot_faces` names a slot opening. Use `circle` for a hole.
    /// Or with `sketch`, a sketch point id (e.g. `c1.center`, `p1`, `origin`), which follows the
    /// sketch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OriginFace")]
    pub point: Option<Value>,
    /// With `point`, follow the middle of a straight slot by the names of the face around
    /// the opening and the two round walls.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "[String; 3]")]
    pub slot_faces: Option<Value>,
    /// A sketch on the component, by id or name, paired with `point` (a point id or
    /// `<curve>.center`) or `curve` (a circle, arc or ellipse id).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "IdOrName")]
    pub sketch: Option<Value>,
    /// With `sketch`: a circle, arc or ellipse curve id whose centre the origin snaps to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<String>")]
    pub curve: Option<Value>,
    /// The plane to sit on: `XY`, `XZ` or `YZ` (the design's own), `o:<ids>/origin/<item>` (a
    /// placement's origin plane), a construction plane's name, or a plane definition object. Read
    /// before the other keys: an origin with `plane` sits on the plane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OriginPlane")]
    pub plane: Option<Value>,
    /// The axis to sit on: `X`, `Y` or `Z`, `o:<ids>/origin/<item>` (a placement's origin axis),
    /// a construction axis's name, or an axis definition object. Read when no `edge` or `point`
    /// is given, after `plane`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OriginAxis")]
    pub axis: Option<Value>,
    /// An explicit frame, read only when no point is given in `face`, `circle`, `edge` or `point`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OriginFrame")]
    pub frame: Option<Value>,
    /// With `edge`: a point on the face to use. Default: the larger planar face beside the edge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<WorldPoint>")]
    pub on: Option<Value>,
    /// With `edge`: a point near one end of the edge, for the corner there (x and y along its two
    /// edges into the face), found again by name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<WorldPoint>")]
    pub corner: Option<Value>,
    /// The frame's z, a direction in world coordinates, instead of the face's normal. Read for an
    /// `edge` (then along the edge when it runs that way), a `circle` given as a point (the way
    /// out of its end) and a `point`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<WorldDirection>")]
    pub z: Option<Value>,
    /// The frame's x, its turn about z: a direction, a face's name or {face}. Read for a `face`,
    /// a `circle` and a `point` (a direction there). Default: chosen from z alone, or the x the
    /// face's frame has now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<OriginX>")]
    pub x: Option<Value>,
    /// With `circle`: the end, by the name of the face across its rim there. Default: the end
    /// nearer the pick. Refused for any other origin; for a circle given as a point with `z` it
    /// is not checked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub end: Option<Value>,
    /// With `circle` on a hole's cylindrical wall: reach the flat end over widening internal
    /// cones. Default false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub past_chamfer: Option<bool>,
    /// The body the origin is on, by its name as `model.bodies` lists it: the origin goes on that
    /// body's placement, even where another part is as near the point (a copy's name says which
    /// copy; the body's own name, its placement nearest the point). With `occurrence` or `path`:
    /// a body of that placement. Also the body a face name is on.
    #[serde(default)]
    pub body: Option<String>,
}

/// With `faces`, no other primary reference or custom axis applies; `snap` is only valid with `faces`.
fn between_faces_origin_schema() -> Value {
    json!({"anyOf": [
        {"not": {"required": ["faces"]}, "properties": {"snap": {"type": "null"}}},
        {
            "required": ["faces"],
            "not": {"anyOf": [
                {"required": ["face"]}, {"required": ["circle"]}, {"required": ["edge"]},
                {"required": ["point"]}, {"required": ["frame"]}, {"required": ["plane"]},
                {"required": ["axis"]}, {"required": ["sketch"]}, {"required": ["curve"]},
                {"required": ["end"]}
            ]},
            "properties": {"x": {"type": "null"}, "z": {"type": "null"}}
        }
    ]})
}

fn origin_required(schema: &mut Schema) {
    schema.insert("allOf".into(), json!([secondary_axis_origin_schema(), between_faces_origin_schema()]));
    // The handler refuses a call with none of them.
    schema.insert(
        "anyOf".into(),
        json!([{"required": ["face"]}, {"required": ["circle"]}, {"required": ["edge"]}, {"required": ["point"]}, {"required": ["sketch"]}, {"required": ["plane"]}, {"required": ["axis"]}, {"required": ["frame"]}, {"required": ["faces"]}]),
    );
}

/// The wording of the handler's refusals of a joint origin's keys.
const ORIGIN_X: &str = "`x` is a direction [x, y, z], a face's name, or {face: [x, y, z]}";
const END_NAME: &str = "`end` is the name of a face a round end lies on";
const END_ROUND: &str = "`end` is for a round origin (`circle`)";

/// The wording of the handler's refusals of a plane or axis origin's value: a name or key, or a
/// definition object.
const PLANE_FORM: &str = "`plane` must be a plane name (e.g. \"XY\", \"o:2/origin/XY\", \"Plane1\") or a plane definition object";
const AXIS_FORM: &str = "`axis` must be an axis name (e.g. \"Z\", \"o:2/origin/X\", \"Axis1\") or an axis definition object";

/// A face or end name the handlers take: 1…16384 characters.
fn face_name(v: &Value) -> bool {
    v.as_str().is_some_and(|n| !n.is_empty() && n.len() <= MAX_FACE_NAME)
}

/// `x`, as `x_param` reads it: `null` is left out; a direction, a face's name or `{face}`.
fn origin_x(m: &Map<String, Value>) -> Result<(), String> {
    let direction = |v: &Value| params::direction3(v).filter(|d| d.is_finite() && d.len() > 1e-9).map(|_| ()).ok_or_else(|| ORIGIN_X.to_string());
    match m.get("x") {
        None | Some(Value::Null) => Ok(()),
        Some(v) if face_name(v) => Ok(()),
        Some(Value::Object(o)) if o.contains_key("reference") || o.contains_key("planar_face") => {
            let r: solidcraft_doc::joints::XRef = serde_json::from_value(Value::Object(o.clone())).map_err(|e| format!("`x`: {e}"))?;
            if r.is_finite() { Ok(()) } else { Err("invalid secondary reference".into()) }
        }
        Some(Value::Object(o)) => match o.get("face") {
            Some(f) if face_name(f) => Ok(()),
            Some(p) => params::vec3(p).map(|_| ()).ok_or_else(|| ORIGIN_X.to_string()),
            None => Err(ORIGIN_X.to_string()),
        },
        Some(d) => direction(d),
    }
}

/// `z`, as `given_z` reads it: `null` is left out; else a direction that is not zero. Whether it
/// is given tells which of the handler's paths a call takes.
fn origin_z(m: &Map<String, Value>) -> Result<bool, String> {
    match m.get("z") {
        None | Some(Value::Null) => Ok(false),
        Some(z) => {
            params::direction3(z).filter(|z| z.is_finite() && z.len() > 1e-9).map(|_| true).ok_or_else(|| "`z` is a direction [x, y, z]".to_string())
        }
    }
}

fn check_past_chamfer(v: &Value) -> Result<(), String> {
    if v.get("past_chamfer").is_some_and(|value| !value.is_boolean()) {
        return Err("`past_chamfer` must be true or false".into());
    }
    Ok(())
}

/// `end`, as `settle` reads it: the name of a face, and only for a round origin. (`null` is not
/// left out: it is not a name.)
fn origin_end(m: &Map<String, Value>, round: bool) -> Result<(), String> {
    match m.get("end") {
        None => Ok(()),
        Some(v) if !face_name(v) => Err(END_NAME.into()),
        Some(_) if !round => Err(END_ROUND.into()),
        Some(_) => Ok(()),
    }
}

/// A point key the handler reads as a point or leaves out when it is not one (`on`, `corner`, a
/// point origin's `z`, a frame's `x`): a value that is not a point is refused here, `null`
/// is left out.
fn origin_point(v: Option<&Value>, message: &str) -> Result<(), String> {
    match v {
        None | Some(Value::Null) => Ok(()),
        Some(v) => vector(v).map(|_| ()).ok_or_else(|| message.to_string()),
    }
}

fn check_between_faces_snap(v: &Value) -> Result<(), String> {
    match v {
        Value::String(name) if !name.is_empty() => Ok(()),
        Value::String(_) => Err("`snap` must not be empty".into()),
        Value::Object(o) => {
            if o.contains_key("faces") || o.contains_key("snap") {
                return Err("between-faces `snap` cannot nest another `faces` origin".into());
            }
            MakeJointOriginParams::check(o)
        }
        _ => Err("`snap` must be a joint origin name or an origin object".into()),
    }
}

fn check_between_faces_origin(m: &Map<String, Value>) -> Result<(), String> {
    m.get("occurrence").map(OccurrenceKey::read).transpose()?;
    if let Some(snap) = m.get("snap").filter(|s| !s.is_null()) {
        check_between_faces_snap(snap)?;
    }
    origin_end(m, false)
}

impl MakeJointOriginParams {
    /// The keys `origin_param` reads, in the cases it reads them, in the order it reads them.
    fn check(m: &Map<String, Value>) -> Result<(), String> {
        check_slot_faces(m)?;
        if m.get("past_chamfer").is_some_and(|value| !value.is_boolean()) {
            return Err("`past_chamfer` must be true or false".into());
        }
        if !matches!(m.get("export_frame"), None | Some(Value::Null | Value::Bool(_))) {
            return Err("`export_frame` must be true or false".into());
        }
        // Then the path, by the same rule `occurrence.move` uses; `null` is left out.
        if let Some(path) = m.get("path").filter(|p| !p.is_null()) {
            OccurrencePath::deserialize(path).map_err(|_| "`path` must list 1..64 occurrence ids")?;
        }
        if faces_from_fields(|k| m.get(k))?.is_some() {
            return check_between_faces_origin(m);
        }
        // A sketch-point origin: {sketch: id|name, point: "<id>" | curve: "<id>", occurrence?, path?, x?}.
        if m.get("sketch").is_some() {
            return check_sketch_origin(m);
        }
        // A plane or axis origin, as plane_origin and axis_origin read them: a name or key, or
        // a definition object. `plane` wins; `axis` is read when no `edge` or `point` is given.
        let datum = if m.get("plane").is_some() {
            Some("plane")
        } else if m.get("axis").is_some() && m.get("edge").is_none() && m.get("point").is_none() {
            Some("axis")
        } else {
            None
        };
        if let Some(what) = datum {
            m.get("occurrence").map(OccurrenceKey::read).transpose()?;
            match m.get(what) {
                Some(Value::String(_)) | Some(Value::Object(_)) => {}
                // The handler's own wording, so strict and off fail the same bad origin alike.
                _ => return Err(if what == "plane" { PLANE_FORM.to_string() } else { AXIS_FORM.to_string() }),
            }
            origin_x(m)?;
            origin_end(m, false)?;
            return Ok(());
        }
        // A face or circle given by its name: the first of the two that is text.
        let named = ["face", "circle"].into_iter().find_map(|k| m.get(k).and_then(Value::as_str).map(|n| (k, n)));
        if let Some((what, name)) = named {
            if name.is_empty() || name.len() > MAX_FACE_NAME {
                return Err(format!("a face name is 1…{MAX_FACE_NAME} characters"));
            }
            if !matches!(m.get("body"), None | Some(Value::Null | Value::String(_))) {
                return Err("`body` must be text".into());
            }
            m.get("occurrence").map(OccurrenceKey::read).transpose()?;
            origin_x(m)?;
            return origin_end(m, what == "circle");
        }
        // Else a point on a face, circle, edge or point, else a frame.
        let picked = ["face", "circle", "edge", "point"].into_iter().find(|k| m.get(*k).and_then(params::vec3).is_some());
        let what = match (picked, m.get("frame")) {
            (Some(k), _) => k,
            (None, Some(f)) => {
                f.get("origin").and_then(params::vec3).ok_or("`frame` needs origin and z")?;
                "frame"
            }
            _ => return Err("a joint origin needs face, circle, edge, point, plane, axis or frame [x, y, z], or a face's name".into()),
        };
        if matches!(what, "edge" | "frame" | "point") && m.get("x").is_some_and(|x| x.get("reference").is_some() || x.get("planar_face").is_some()) {
            return Err("secondary axis alignment requires a face, circle, plane or axis origin".into());
        }
        m.get("occurrence").map(OccurrenceKey::read).transpose()?;
        match what {
            "face" => {
                origin_x(m)?;
                origin_end(m, false)
            }
            // With a `z`, the handler tries the end and then the point, so a bad `end` is not refused.
            "circle" => {
                origin_x(m)?;
                if origin_z(m)? { Ok(()) } else { origin_end(m, true) }
            }
            "edge" => {
                origin_point(m.get("on"), "`on` must be a point [x, y, z]")?;
                origin_point(m.get("corner"), "`corner` must be a point [x, y, z]")?;
                // With a `z` the origin is made at once, and `end` is not read.
                if origin_z(m)? { Ok(()) } else { origin_end(m, false) }
            }
            "point" => {
                origin_point(m.get("z"), "`z` is a direction [x, y, z]")?;
                match m.get("x") {
                    None | Some(Value::Null) => {}
                    Some(x) => {
                        vector(x).ok_or("a point origin's `x` is a direction [x, y, z]")?;
                    }
                }
                origin_end(m, false)
            }
            _ => {
                let frame = m.get("frame");
                frame.and_then(|f| f.get("z")).and_then(params::direction3).ok_or("`frame` needs a z axis")?;
                origin_point(frame.and_then(|f| f.get("x")), "`frame`'s x must be a direction [x, y, z]")?;
                origin_end(m, false)
            }
        }
    }
}

impl<'de> Deserialize<'de> for MakeJointOriginParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let m = keys(d)?;
        Self::check(&m).map_err(|e| D::Error::custom(whole(e)))?;
        let raw = |k: &str| m.get(k).cloned();
        // The name is read last, once the origin is made.
        Ok(MakeJointOriginParams {
            name: text(&m, "name")?,
            export_frame: m.get("export_frame").and_then(Value::as_bool),
            occurrence: m.get("occurrence").and_then(|v| OccurrenceKey::read(v).ok()),
            // Read by the handler's path parser, which `occurrence.move` shares.
            path: raw("path"),
            face: raw("face"),
            faces: raw("faces"),
            snap: raw("snap"),
            circle: raw("circle"),
            edge: raw("edge"),
            point: raw("point"),
            slot_faces: raw("slot_faces"),
            sketch: raw("sketch"),
            curve: raw("curve"),
            plane: raw("plane"),
            axis: raw("axis"),
            frame: raw("frame"),
            on: raw("on"),
            corner: raw("corner"),
            z: raw("z"),
            x: raw("x"),
            end: raw("end"),
            past_chamfer: m.get("past_chamfer").and_then(Value::as_bool),
            body: m.get("body").and_then(Value::as_str).map(str::to_string),
        })
    }
}

/// What `joint.origin` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MakeJointOriginResult {
    /// The new joint origin's name, as joints take it for a side.
    pub origin: String,
    /// A `face` point on the border between faces: which one was taken, and the others there. Left
    /// out when there is none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Join occurrences so that they move together, as they are: a rigid joint, made as built, from
/// the first occurrence to each of the others. One undo step for each joint.
#[derive(Debug, JsonSchema)]
#[schemars(deny_unknown_fields, transform = rigid_group_required)]
pub struct RigidGroupParams {
    // `occurrences` is optional in the type and required in the schema: left out, the handler
    // refuses it with its own message.
    /// The occurrences, each by id or name: 2 to 1000. The first is the one the others are joined
    /// to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OccurrenceList")]
    pub occurrences: Option<OccurrenceList>,
}

fn rigid_group_required(schema: &mut Schema) {
    require(schema, "occurrences");
}

impl<'de> Deserialize<'de> for RigidGroupParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let m = keys(d)?;
        Ok(RigidGroupParams { occurrences: given(&m, "occurrences", OccurrenceList::read)? })
    }
}

/// What `joint.rigid_group` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct RigidGroupResult {
    /// The rigid joints made, by id: one for each occurrence after the first.
    pub joints: Vec<u64>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Move an occurrence's point to a place in the world by changing the values of the joints on its
/// chain, from where they are to the nearest pose within their limits, through motion links and
/// keeping closed loops closed as joint.drive does. With contact sets on, the joints stop where
/// two parts of a set would pass into each other (`stopped_by_contact`), and those that leave both
/// parts where they are go on toward the point. With `z` the occurrence's axis is turned to point
/// that way too, and a contact stops every joint. Reaches as far as it can: the reply says how
/// close it got and what stopped it.
#[derive(Debug, JsonSchema)]
#[schemars(deny_unknown_fields, transform = reach_required)]
pub struct ReachParams {
    // `occurrence` and `point` are optional in the type and required in the schema
    // (`reach_required`): left out, the handler refuses them with its own message.
    /// The occurrence to move, by id or name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OccurrenceKey")]
    pub occurrence: Option<OccurrenceKey>,
    /// The copy of the occurrence to move: occurrence ids from the top of the assembly down,
    /// ending at `occurrence`. For an occurrence inside a sub-assembly placed more than once:
    /// each occurrence of a linked subassembly has its own copy of what is inside it. Default:
    /// the occurrence's first placement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<OccurrencePath>")]
    pub path: Option<Value>,
    /// Where its point goes, in world coordinates (mm).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "WorldPoint")]
    pub point: Option<[f64; 3]>,
    /// The occurrence's point, in the world where it is now (mm). Default: the centre of the box
    /// around its bodies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "WorldPoint")]
    pub at: Option<[f64; 3]>,
    /// The way the occurrence's axis then points, a direction in the world. Without `z` the
    /// occurrence is not turned, only moved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "WorldDirection")]
    pub z: Option<[f64; 3]>,
    /// The occurrence's axis, a direction in the world now, that `z` is the way it points.
    /// Default: its own z. Goes with `z`: refused without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "WorldDirection")]
    pub axis: Option<[f64; 3]>,
    /// Only these joints move toward the point, each by id or name (at most 1000); the other joints
    /// of a closed loop they are in follow. Default: every joint on its chain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointKeyList")]
    pub joints: Option<JointKeyList>,
    /// Which joints of its chain may move: `chain` (every one, the default), `subassembly` (only
    /// those with both ends inside the subassembly that places it; at the top of the assembly,
    /// the whole chain) or `joint` (only its own: the nearest one up its chain that moves). With
    /// `joints`, only those given of these.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<ReachScopeName>")]
    pub scope: Option<ReachScopeName>,
    /// The values some joints start from instead of the design's (at most 1000): the pose the last
    /// frame of a drag showed, so the one reach that applies the drag ends where the view showed
    /// it. With contact sets on, refused unless every value is already the design's, as the move
    /// to it would not be checked for contact. Default: every joint starts where the design has it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ReachStarts")]
    pub from: Option<ReachStarts>,
    /// Leave out `dof` and `fixed` in the reply. Default: false.
    #[serde(default)]
    pub quiet: Option<bool>,
    /// A frame of a drag: the reply says `continuous`, and the app's command line doesn't echo it.
    /// Default: false.
    #[serde(default)]
    pub continuous: Option<bool>,
    /// With contact sets on, a frame of a drag: the most positions the step's contact drives sample
    /// along the way, all of them together; the check where each drive starts and closing in on a
    /// contact found come on top. Where they would sample more, it stops at the last position checked
    /// clear, once a drive has one past where it started (`stopped_by_budget` {budget: `frame`}), and
    /// the next frame goes on from there. Default: no limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub frame_checks: Option<u64>,
}

fn reach_required(schema: &mut Schema) {
    require(schema, "occurrence");
    require(schema, "point");
    // `axis` goes with `z`.
    schema.insert("dependentRequired".into(), json!({"axis": ["z"]}));
}

impl<'de> Deserialize<'de> for ReachParams {
    /// Reads `joint.reach`'s keys as its handler reads them. `path` only has to read as a list of
    /// occurrence ids here: whether it is a placement of `occurrence` is the handler's to say.
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let m = keys(d)?;
        // In the handler's order.
        let occurrence = given(&m, "occurrence", OccurrenceKey::read)?;
        let path = m.get("path").filter(|path| !path.is_null()).cloned();
        if let Some(path) = &path {
            OccurrencePath::deserialize(path).map_err(|_| D::Error::custom(whole("`path` must list 1..64 occurrence ids")))?;
        }
        let point = reach_vector(&m, "point", false)?;
        let at = reach_vector(&m, "at", false)?;
        let z = reach_vector(&m, "z", true)?;
        let axis = reach_vector(&m, "axis", true)?;
        let joints = given(&m, "joints", JointKeyList::read)?;
        let scope = match m.get("scope").filter(|v| !v.is_null()) {
            None => None,
            Some(v) => Some(ReachScopeName::deserialize(v).map_err(|_| D::Error::custom(whole("`scope` must be chain, subassembly or joint")))?),
        };
        let from = given(&m, "from", ReachStarts::read)?;
        let frame_checks = match m.get("frame_checks").filter(|v| !v.is_null()) {
            None => None,
            Some(v) => {
                Some(v.as_u64().filter(|n| *n >= 1).ok_or_else(|| D::Error::custom(whole("`frame_checks` must be a whole number, at least 1")))?)
            }
        };
        Ok(ReachParams {
            occurrence,
            path,
            point,
            at,
            z,
            axis,
            joints,
            scope,
            from,
            quiet: flag(&m, "quiet")?,
            continuous: flag(&m, "continuous")?,
            frame_checks,
        })
    }
}

/// `joint.reach`'s `scope`: which joints of the occurrence's chain may move.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReachScopeName {
    Chain,
    Subassembly,
    Joint,
}

/// Which limit of a value a reach rests on.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum LimitSide {
    /// The lowest the value goes.
    Min,
    /// The highest.
    Max,
}

/// A limit a reach came to rest on, short of the point.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LimitStop {
    /// The joint, by name.
    pub joint: String,
    /// The coordinate that rests on its limit (angle, distance, …), by name.
    pub value: Option<String>,
    /// Which limit.
    pub limit: LimitSide,
}

/// A value a reach would have moved, which an expression keeps where it is.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct ExpressionStop {
    /// The joint, by name.
    pub joint: String,
    /// The coordinate the expression sets (angle, distance, …), by name.
    pub value: Option<String>,
    /// The expression, as it was typed.
    pub expression: String,
}

/// The closed loop that stopped a reach.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ReachLoopStop {
    /// The joint that closes the loop, by name.
    pub joint: String,
}

/// A joint a reach moved.
#[derive(Clone, Debug, Serialize, JsonSchema)]
pub struct ReachedJoint {
    /// The joint, by id.
    pub joint: u64,
    /// Its name.
    pub name: String,
    /// Its values now, as joint.list gives them.
    pub values: Vec<NamedValue>,
}

/// What `joint.reach` returns: the solve, then how close the occurrence's point got.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ReachResult {
    #[serde(flatten)]
    pub solved: SolveReport,
    /// The occurrence moved, by name.
    pub occurrence: String,
    /// Where its point is now, in world coordinates (mm).
    pub point: [f64; 3],
    /// How far that is from the target, in mm.
    pub error_mm: f64,
    /// With `z`: how far the axis points from where it was asked to, in degrees. Left out without.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_deg: Option<f64>,
    /// Whether the point (and the axis, with `z`) is at the target, within tolerance.
    pub reached: bool,
    /// The joints that moved, with their values now.
    pub values: Vec<ReachedJoint>,
    /// Whether any occurrence moved.
    pub moved: bool,
    /// The limits it rests on short of the point; `null` when none.
    pub stopped_by_limit: Option<Vec<LimitStop>>,
    /// The closed loop that stopped it (its chain alone gets closer); `null` when none.
    pub stopped_by_loop: Option<ReachLoopStop>,
    /// The values on its way that expressions set, short of the point: a reach doesn't move them
    /// (`joint.drive` does, and drops the expression). Left out when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stopped_by_expression: Vec<ExpressionStop>,
    /// With contact sets on: the pair of a set that stopped it where they touch, as `joint.drive`
    /// says (joints that leave both where they are went on from there); `null` when none.
    pub stopped_by_contact: Option<ContactStop>,
    /// With contact sets on: the contact check's budget that stopped this step short (a far point
    /// in one step needs more checks than one drive may make); it goes as far as the checks allow
    /// and the next reach goes on from there. Left out when none did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_by_budget: Option<BudgetStop>,
    /// Why nothing can move. Left out when the reach worked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// True for a `continuous` call; left out otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuous: Option<bool>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Tie one joint's value to another's: b = ratio · a + offset, in b's units, so that when a is
/// driven b follows. The link starts at b's value now (the offset is `offset`, or 0). A joint
/// follows one link at most, and two joints may not drive each other.
#[derive(Debug, JsonSchema)]
#[schemars(deny_unknown_fields, transform = motion_link_required)]
pub struct MotionLinkParams {
    // `a`, `b` and `ratio` are optional in the type and required in the schema: left out, the
    // handler refuses them with its own message.
    /// The driving joint, by id or name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointKey")]
    pub a: Option<JointKey>,
    /// The driven joint, by id or name. Not the same joint as `a`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointKey")]
    pub b: Option<JointKey>,
    /// b's units per a's, per degree for an angle (mm per degree for an angle driving a distance,
    /// degrees per mm the other way round).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FiniteNumber")]
    pub ratio: Option<f64>,
    /// The offset in b's units (degrees for an angle, mm for a distance), or an expression the
    /// offset then follows when the parameters it names change. Default: 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointValue")]
    pub offset: Option<JointValue>,
    /// Which of a's values drives, counted from zero (a negative number is 0, a fraction
    /// is refused). Default: 0.
    #[serde(default)]
    pub ia: Option<f64>,
    /// Which of b's values follows, counted from zero (a negative number is 0, a fraction
    /// is refused). Default: 0.
    #[serde(default)]
    pub ib: Option<f64>,
    /// Replace that motion link (its index in `joint.list`'s `links`) instead of adding one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "u64")]
    pub link: Option<u64>,
    /// Leave out `dof` and `fixed` in the reply. Default: false.
    #[serde(default)]
    pub quiet: Option<bool>,
}

fn motion_link_required(schema: &mut Schema) {
    require(schema, "a");
    require(schema, "b");
    require(schema, "ratio");
}

/// A number below 1e9 in size. Only its schema.
pub struct FiniteNumber;

impl JsonSchema for FiniteNumber {
    fn schema_name() -> Cow<'static, str> {
        "FiniteNumber".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"description": "A number below 1e9 in size.", "type": "number", "exclusiveMinimum": -1e9, "exclusiveMaximum": 1e9})
    }
}

impl<'de> Deserialize<'de> for MotionLinkParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let m = keys(d)?;
        // In the handler's order: the joints, the ratio, the indices, then the offset.
        let (a, b) = joint_pair(&m)?;
        let ratio = given(&m, "ratio", |v| match v {
            Value::Number(n) => n.as_f64().and_then(params::finite).ok_or_else(|| "`ratio` must be a number".to_string()),
            _ => Err("`ratio` must be a number".to_string()),
        })?;
        let (ia, ib) = (number(&m, "ia")?, number(&m, "ib")?);
        let offset = given(&m, "offset", JointValue::read)?;
        Ok(MotionLinkParams { a, b, ratio, offset, ia, ib, link: link_index(&m, "link")?, quiet: flag(&m, "quiet")? })
    }
}

/// What the coupling commands return: the solve, then the motion link made and its ratio.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CouplingResult {
    #[serde(flatten)]
    pub solved: SolveReport,
    /// The motion link made (or replaced), by its index in `joint.list`'s `links`.
    pub link: usize,
    /// The ratio worked out: b's units per a's, per degree (mm per degree, or degrees per mm).
    pub ratio: f64,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `joint.motion_link` returns: the solve, then the motion link made or replaced.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MotionLinkResult {
    #[serde(flatten)]
    pub solved: SolveReport,
    /// The motion link made (or replaced), by its index in `joint.list`'s `links`.
    pub link: usize,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Gear one turning joint to another: b turns the other way from a by the ratio of the pitch
/// radii (the same way for an internal gear), and keeps where it is, so the teeth mesh at the pose
/// they are in. The ratio follows the radii (an expression or a round face) as the design changes.
#[derive(Debug, JsonSchema)]
#[schemars(deny_unknown_fields, transform = gear_required)]
pub struct GearParams {
    // `a`, `b`, `ra` and `rb` are optional in the type and required in the schema: left out, the
    // handler refuses them with its own message.
    /// The driving joint, a revolute one, by id or name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointKey")]
    pub a: Option<JointKey>,
    /// The driven joint, a revolute one, by id or name. Not the same joint as `a`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointKey")]
    pub b: Option<JointKey>,
    /// a's gear: its pitch radius (or tooth count), in mm, an expression, or the round face.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "CouplingSize")]
    pub ra: Option<CouplingSize>,
    /// b's gear, as `ra`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "CouplingSize")]
    pub rb: Option<CouplingSize>,
    /// One is a ring gear: both turn the same way. Default: false (b turns the other way).
    #[serde(default)]
    pub internal: Option<bool>,
    /// Turn b the other way round. Default: false.
    #[serde(default)]
    pub reverse: Option<bool>,
    /// Replace that motion link (its index in `joint.list`'s `links`) instead of adding one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "u64")]
    pub link: Option<u64>,
    /// Leave out `dof` and `fixed` in the reply. Default: false.
    #[serde(default)]
    pub quiet: Option<bool>,
}

fn gear_required(schema: &mut Schema) {
    for key in ["a", "b", "ra", "rb"] {
        require(schema, key);
    }
}

impl<'de> Deserialize<'de> for GearParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let m = keys(d)?;
        let (a, b) = joint_pair(&m)?;
        let (ra, rb) = (size(&m, "ra")?, size(&m, "rb")?);
        let (internal, reverse) = (flag(&m, "internal")?, flag(&m, "reverse")?);
        Ok(GearParams { a, b, ra, rb, internal, reverse, link: link_index(&m, "link")?, quiet: flag(&m, "quiet")? })
    }
}

/// What the commands that make a whole mechanism return: the solve, then the joints and the motion
/// link made.
#[derive(Debug, Serialize, JsonSchema)]
pub struct MechanismResult {
    #[serde(flatten)]
    pub solved: SolveReport,
    /// The mechanism's name, which its joints' names start with.
    pub name: String,
    /// The joints made, by id: the driving part's first.
    pub joints: Vec<u64>,
    /// The motion link made, by its index in `joint.list`'s `links`.
    pub link: usize,
    /// The ratio worked out: the driven joint's units per the driving one's, per degree.
    pub ratio: f64,
    /// What the joints made say, as `joint.as_built` gives it. Left out when there is nothing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// The axis a part of a mechanism moves about or along: the z of a joint origin on it. It is read as
/// [`JointOriginArg`] is; the schema names the forms that pick a place on the part.
#[derive(Clone, Debug, PartialEq)]
pub struct PartAxisArg(pub Value);

impl PartAxisArg {
    fn read(v: &Value) -> Result<Self, String> {
        JointOriginArg::read(v).map(|origin| PartAxisArg(origin.0))
    }
}

impl JsonSchema for PartAxisArg {
    fn schema_name() -> Cow<'static, str> {
        "PartAxisArg".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<WorldPoint>();
        let at = |description: &str| json!({"description": description, "anyOf": [point.clone()]});
        let named = |description: &str| json!({"description": description, "anyOf": [point.clone(), {"type": "string"}]});
        json_schema!({
            "description": "The axis of a part: the z of a joint origin on it, by the origin's name (joint.origin makes one anywhere), or an object that says where it is, in world coordinates. Give one of circle, face, edge, point, plane or axis.",
            "anyOf": [
                {"type": "string", "description": "The name of a joint origin."},
                {
                    "type": "object",
                    "properties": {
                        "occurrence": {"description": "The part, by id or name. Default: the part found at the point.", "type": ["number", "string"]},
                        "body": {"description": "The body picked, by name.", "type": "string"},
                        "circle": named("A round face or edge: a point on it, or the face's name. Its axis."),
                        "face": named("A planar face: a point on it, or its name. Its centre and normal."),
                        "edge": at("An edge of a planar face: a point on it. Its middle, and the way out of that face. For the edge's own direction, give that as `z`."),
                        "point": at("A point of its own, with `z`."),
                        "z": at("The direction, for `point`; for a round face, which way along its axis; for an edge, the edge's own direction, when it runs that way."),
                        "plane": {"description": "A construction or origin plane, by name. Its normal.", "type": "string"},
                        "axis": {"description": "A construction or origin axis, by name.", "type": "string"}
                    }
                }
            ]
        })
    }
}

/// Put two gears on joints of their own and link them, in one step: each part turns, where it
/// stands, about the axis picked on it, and gear 2 turns with gear 1 by the ratio of the pitch
/// radii, the other way round (the same way for an internal gear). One undo step.
#[derive(Debug, JsonSchema)]
#[schemars(deny_unknown_fields, transform = gear_pair_required)]
pub struct GearPairParams {
    // `gear1`, `gear2`, `ra` and `rb` are optional in the type and required in the schema: left
    // out, the handler refuses them with its own message.
    /// A joint origin on gear 1, the driving one, as joint.create takes it: it turns about its z.
    /// Its round face or bore: {"circle": [x, y, z]}.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PartAxisArg")]
    pub gear1: Option<PartAxisArg>,
    /// A joint origin on gear 2, as `gear1`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PartAxisArg")]
    pub gear2: Option<PartAxisArg>,
    /// Gear 1's pitch radius (or tooth count), in mm, an expression, or the round face.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "CouplingSize")]
    pub ra: Option<CouplingSize>,
    /// Gear 2's, as `ra`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "CouplingSize")]
    pub rb: Option<CouplingSize>,
    /// The occurrence both gears turn in, by id or name, such as a housing or a carrier. Default:
    /// the design itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OccurrenceKey")]
    pub frame: Option<OccurrenceKey>,
    /// One is a ring gear: both turn the same way. Default: false (they turn opposite ways).
    #[serde(default)]
    pub internal: Option<bool>,
    /// Turn gear 2 the other way round. Default: false.
    #[serde(default)]
    pub reverse: Option<bool>,
    /// The angle gear 2 starts turned by: degrees or an expression. Default: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointValue")]
    pub phase: Option<JointValue>,
    /// The limits of gear 1's turn: one [min, max] pair in a list. Default: none.
    #[serde(default)]
    pub limits: Option<JointLimits>,
    /// The pair's name, which its joints' names start with. Default: Gear Pair and a number.
    #[serde(default)]
    pub name: Option<String>,
    /// Leave out `dof` and `fixed` in the reply. Default: false.
    #[serde(default)]
    pub quiet: Option<bool>,
}

fn gear_pair_required(schema: &mut Schema) {
    for key in ["gear1", "gear2", "ra", "rb"] {
        require(schema, key);
    }
}

impl<'de> Deserialize<'de> for GearPairParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let m = keys(d)?;
        Ok(GearPairParams {
            gear1: given(&m, "gear1", PartAxisArg::read)?,
            gear2: given(&m, "gear2", PartAxisArg::read)?,
            ra: size(&m, "ra")?,
            rb: size(&m, "rb")?,
            frame: given(&m, "frame", OccurrenceKey::read)?,
            internal: flag(&m, "internal")?,
            reverse: flag(&m, "reverse")?,
            phase: given(&m, "phase", JointValue::read)?,
            limits: listed(&m, "limits", JointLimits::read)?,
            name: text(&m, "name")?,
            quiet: flag(&m, "quiet")?,
        })
    }
}

/// Couple a turning joint to a sliding one as a rack and pinion: the rack travels the pinion's
/// radius times the turn in radians. b is driven by a, in either order of turning and sliding, and
/// keeps where it is, so the teeth mesh at the pose they are in.
#[derive(Debug, JsonSchema)]
#[schemars(deny_unknown_fields, transform = rack_pinion_required)]
pub struct RackPinionParams {
    // `a`, `b` and `radius` are optional in the type and required in the schema: left out, the
    // handler refuses them with its own message.
    /// The driving joint by id or name: a revolute one (the pinion) or a slider (the rack).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointKey")]
    pub a: Option<JointKey>,
    /// The driven joint, the other kind from `a`, by id or name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointKey")]
    pub b: Option<JointKey>,
    /// The pinion's pitch radius: mm, an expression, or the round face.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "CouplingSize")]
    pub radius: Option<CouplingSize>,
    /// Move the rack the other way round. Default: false.
    #[serde(default)]
    pub reverse: Option<bool>,
    /// Replace that motion link (its index in `joint.list`'s `links`) instead of adding one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "u64")]
    pub link: Option<u64>,
    /// Leave out `dof` and `fixed` in the reply. Default: false.
    #[serde(default)]
    pub quiet: Option<bool>,
}

fn rack_pinion_required(schema: &mut Schema) {
    for key in ["a", "b", "radius"] {
        require(schema, key);
    }
}

impl<'de> Deserialize<'de> for RackPinionParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let m = keys(d)?;
        let (a, b) = joint_pair(&m)?;
        let radius = size(&m, "radius")?;
        Ok(RackPinionParams { a, b, radius, reverse: flag(&m, "reverse")?, link: link_index(&m, "link")?, quiet: flag(&m, "quiet")? })
    }
}

/// Put a pinion and its rack on joints of their own and link them, in one step: the pinion turns
/// and the rack slides, where they stand, about and along the axes picked on them, and the rack
/// travels the pinion's pitch radius times its turn, the way the teeth push it. One undo step.
#[derive(Debug, JsonSchema)]
#[schemars(deny_unknown_fields, transform = rack_and_pinion_required)]
pub struct RackAndPinionParams {
    // `pinion`, `rack` and `radius` are optional in the type and required in the schema: left out,
    // the handler refuses them with its own message.
    /// A joint origin on the pinion, the driving part, as joint.create takes it: it turns about its
    /// z. Its round face or bore: {"circle": [x, y, z]}.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PartAxisArg")]
    pub pinion: Option<PartAxisArg>,
    /// A joint origin on the rack, as `pinion`: it slides along its z, such as an end face's normal
    /// or a straight edge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PartAxisArg")]
    pub rack: Option<PartAxisArg>,
    /// The pinion's pitch radius: mm, an expression, or the round face.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "CouplingSize")]
    pub radius: Option<CouplingSize>,
    /// The occurrence both move in, by id or name, such as a housing. Default: the design itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OccurrenceKey")]
    pub frame: Option<OccurrenceKey>,
    /// Move the rack the other way. Default: false (the way the teeth push it).
    #[serde(default)]
    pub reverse: Option<bool>,
    /// The angle the pinion starts turned by: degrees or an expression. Default: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointValue")]
    pub angle: Option<JointValue>,
    /// The distance the rack starts moved by along its axis: mm or an expression. Default: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointValue")]
    pub position: Option<JointValue>,
    /// The limits of the pinion's turn: one [min, max] pair in a list. Default: none.
    #[serde(default)]
    pub limits: Option<JointLimits>,
    /// The limits of the rack's travel, as `limits`. Default: none.
    #[serde(default)]
    pub rack_limits: Option<JointLimits>,
    /// The mechanism's name, which its joints' names start with. Default: Rack and Pinion and a
    /// number.
    #[serde(default)]
    pub name: Option<String>,
    /// Leave out `dof` and `fixed` in the reply. Default: false.
    #[serde(default)]
    pub quiet: Option<bool>,
}

fn rack_and_pinion_required(schema: &mut Schema) {
    for key in ["pinion", "rack", "radius"] {
        require(schema, key);
    }
}

impl<'de> Deserialize<'de> for RackAndPinionParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let m = keys(d)?;
        Ok(RackAndPinionParams {
            pinion: given(&m, "pinion", PartAxisArg::read)?,
            rack: given(&m, "rack", PartAxisArg::read)?,
            radius: size(&m, "radius")?,
            frame: given(&m, "frame", OccurrenceKey::read)?,
            reverse: flag(&m, "reverse")?,
            angle: given(&m, "angle", JointValue::read)?,
            position: given(&m, "position", JointValue::read)?,
            limits: listed(&m, "limits", JointLimits::read)?,
            rack_limits: listed(&m, "rack_limits", JointLimits::read)?,
            name: text(&m, "name")?,
            quiet: flag(&m, "quiet")?,
        })
    }
}

/// Couple a turn to a travel as a screw: one cylindrical joint whose turn drives its travel, or a
/// joint that turns and one that slides, b driven by a. The travel is the pitch for each turn, and
/// b keeps where it is.
#[derive(Debug, JsonSchema)]
#[schemars(deny_unknown_fields, transform = screw_required)]
pub struct ScrewParams {
    // `pitch`, and `joint` or `a` and `b`, are optional in the type and required in the schema:
    // left out, the handler refuses them with its own message.
    /// A cylindrical joint, by id or name, whose turn drives its travel. When given, `a` and `b` are
    /// not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointKey")]
    pub joint: Option<JointKey>,
    /// The driving joint, by id or name: one that turns or one that slides. Read without `joint`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointKey")]
    pub a: Option<JointKey>,
    /// The driven joint, the other kind from `a`. Read without `joint`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointKey")]
    pub b: Option<JointKey>,
    /// The travel for each turn: mm, or an expression, or the round face (its radius).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "CouplingSize")]
    pub pitch: Option<CouplingSize>,
    /// A left-hand thread. Default: false.
    #[serde(default)]
    pub reverse: Option<bool>,
    /// Replace that motion link (its index in `joint.list`'s `links`) instead of adding one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "u64")]
    pub link: Option<u64>,
    /// Leave out `dof` and `fixed` in the reply. Default: false.
    #[serde(default)]
    pub quiet: Option<bool>,
}

fn screw_required(schema: &mut Schema) {
    require(schema, "pitch");
    // The handler refuses a call with neither form.
    schema.insert("anyOf".into(), json!([{"required": ["joint"]}, {"required": ["a", "b"]}]));
}

impl<'de> Deserialize<'de> for ScrewParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let m = keys(d)?;
        // `joint`, once given (`null` included), is the form; `a` and `b` are not read then.
        let (joint, a, b) = match m.get("joint") {
            Some(v) => (Some(JointKey::read(v).map_err(|e| D::Error::custom(whole(e)))?), None, None),
            None => {
                let (a, b) = joint_pair(&m)?;
                (None, a, b)
            }
        };
        let pitch = size(&m, "pitch")?;
        Ok(ScrewParams { joint, a, b, pitch, reverse: flag(&m, "reverse")?, link: link_index(&m, "link")?, quiet: flag(&m, "quiet")? })
    }
}

/// Screw a part into or onto another in one step: a cylindrical joint, where the part stands, about
/// the axis picked on it, whose turn carries it along by the pitch. One undo step.
#[derive(Debug, JsonSchema)]
#[schemars(deny_unknown_fields, transform = threaded_required)]
pub struct ThreadedParams {
    // `part` and `pitch` are optional in the type and required in the schema: left out, the handler
    // refuses them with its own message.
    /// A joint origin on the part that moves, as joint.create takes it: its z is the thread's axis.
    /// Its round face or bore: {"circle": [x, y, z]}.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PartAxisArg")]
    pub part: Option<PartAxisArg>,
    /// The travel for each turn: mm, or an expression, or the round face (its radius).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "CouplingSize")]
    pub pitch: Option<CouplingSize>,
    /// The occurrence it screws into or onto, by id or name. Default: the design itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "OccurrenceKey")]
    pub frame: Option<OccurrenceKey>,
    /// A left-hand thread. Default: false.
    #[serde(default)]
    pub reverse: Option<bool>,
    /// The angle the part starts turned by: degrees or an expression. Default: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointValue")]
    pub angle: Option<JointValue>,
    /// The distance the part starts moved by along the axis: mm or an expression. Default: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointValue")]
    pub position: Option<JointValue>,
    /// The limits of the turn, then of the travel: a [min, max] pair for each, or null for none.
    #[serde(default)]
    pub limits: Option<JointLimits>,
    /// The joint's name. Default: Threaded Joint and a number.
    #[serde(default)]
    pub name: Option<String>,
    /// Leave out `dof` and `fixed` in the reply. Default: false.
    #[serde(default)]
    pub quiet: Option<bool>,
}

fn threaded_required(schema: &mut Schema) {
    for key in ["part", "pitch"] {
        require(schema, key);
    }
}

impl<'de> Deserialize<'de> for ThreadedParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let m = keys(d)?;
        Ok(ThreadedParams {
            part: given(&m, "part", PartAxisArg::read)?,
            pitch: size(&m, "pitch")?,
            frame: given(&m, "frame", OccurrenceKey::read)?,
            reverse: flag(&m, "reverse")?,
            angle: given(&m, "angle", JointValue::read)?,
            position: given(&m, "position", JointValue::read)?,
            limits: listed(&m, "limits", JointLimits::read)?,
            name: text(&m, "name")?,
            quiet: flag(&m, "quiet")?,
        })
    }
}

/// Drive a follower from a cam: the cam's turn sets the follower's travel (a slider, a translating
/// follower) or turn (a revolute, an oscillating one) from the cam's outline, and the follower
/// keeps where it is. The link is read again whenever the design changes.
#[derive(Debug, JsonSchema)]
#[schemars(deny_unknown_fields, transform = cam_required)]
pub struct CamParams {
    // `a`, `b` and `profile` are optional in the type and required in the schema: left out, the
    // handler refuses them with its own message.
    /// The cam's joint, a revolute one, by id or name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointKey")]
    pub a: Option<JointKey>,
    /// The follower's joint, by id or name: a slider (a translating follower) or a revolute (an
    /// oscillating one). Driven by `a`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointKey")]
    pub b: Option<JointKey>,
    /// The cam's outline: {sketch, index?} or {edges, occurrence?}.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "CamProfileParam")]
    pub profile: Option<CamProfileParam>,
    /// The follower's kind: knife, roller or flat (a face square to a slider's line). Default:
    /// knife.
    #[serde(default)]
    pub follower: Option<CamFollower>,
    /// The roller's radius: mm, an expression, or the roller's round face (which is its tip too).
    /// Read only for a roller, which needs it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "CouplingSize")]
    pub radius: Option<CouplingSize>,
    /// A joint origin where the follower touches: its knife's point or its roller's centre, such as
    /// {circle: [x, y, z]} on the roller. An oscillating follower needs it (unless its roller's
    /// `radius` is a round face); a translating follower's line runs through it, by default along
    /// its slider's axis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "JointOriginArg")]
    pub tip: Option<JointOriginArg>,
    /// Ride the cam from the other side than the one the follower is on now. Default: false.
    #[serde(default)]
    pub flip: Option<bool>,
    /// Replace that motion link (its index in `joint.list`'s `links`) instead of adding one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "u64")]
    pub link: Option<u64>,
    /// Leave out `dof` and `fixed` in the reply. Default: false.
    #[serde(default)]
    pub quiet: Option<bool>,
}

fn cam_required(schema: &mut Schema) {
    for key in ["a", "b", "profile"] {
        require(schema, key);
    }
    // A roller needs its radius.
    schema.insert("if".into(), json!({"properties": {"follower": {"const": "roller"}}, "required": ["follower"]}));
    schema.insert("then".into(), json!({"required": ["radius"]}));
}

impl<'de> Deserialize<'de> for CamParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let m = keys(d)?;
        // In the handler's order: the joints, the follower and its radius, the tip, the profile.
        let (a, b) = joint_pair(&m)?;
        let follower = match text(&m, "follower")?.as_deref() {
            None => None,
            Some("knife") => Some(CamFollower::Knife),
            Some("roller") => Some(CamFollower::Roller),
            Some("flat") => Some(CamFollower::Flat),
            Some(_) => return Err(D::Error::custom(whole("`follower` is knife, roller or flat"))),
        };
        // Only a roller reads its radius.
        let radius = if follower == Some(CamFollower::Roller) { size(&m, "radius")? } else { None };
        let tip = given(&m, "tip", origin_arg)?;
        let profile = given(&m, "profile", CamProfileParam::read)?;
        Ok(CamParams { a, b, profile, follower, radius, tip, flip: flag(&m, "flip")?, link: link_index(&m, "link")?, quiet: flag(&m, "quiet")? })
    }
}

/// What `joint.cam` returns: the solve, then the motion link made and the follower's travel.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CamResult {
    #[serde(flatten)]
    pub solved: SolveReport,
    /// The motion link made (or replaced), by its index in `joint.list`'s `links`.
    pub link: usize,
    /// The follower's travel over one turn of the cam; `null` when the link's table is not whole.
    pub lift: Option<CamLift>,
    /// Whether the follower rides the cam from the side `flip` chose, which the cam's direction of
    /// turn decides.
    pub reverse: bool,
    /// For a translating follower: how far its line passes from the cam's axis, in mm. Left out for
    /// an oscillating one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follower_offset: Option<f64>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Set or clear what a simulator reads for one value of a joint. URDF export writes these; the
/// joint solver does not use them. Give none of the four to clear the value's dynamics.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct JointDynamicsParams {
    /// The joint, by id or name.
    pub joint: IdOrName,
    /// Which of the joint's values. Default: 0.
    #[serde(default)]
    pub index: Option<usize>,
    /// The most force or torque, in N or N m. Above 0.
    #[serde(default)]
    pub effort: Option<f64>,
    /// The highest speed, in m/s or rad/s. Above 0.
    #[serde(default)]
    pub velocity: Option<f64>,
    /// Damping, in N s/m or N m s/rad. 0 or more.
    #[serde(default)]
    pub damping: Option<f64>,
    /// Friction, in N or N m. 0 or more.
    #[serde(default)]
    pub friction: Option<f64>,
    /// The rotor inertia a motor adds at the joint through its gearing, in kg m² (a turning value)
    /// or kg (a sliding one). 0 or more.
    #[serde(default)]
    pub armature: Option<f64>,
    /// A position drive's stiffness, in N m/rad or N/m: a drive holds the value at
    /// `drive_target`, its output limited by `effort`. 0 or more. Default: no drive.
    #[serde(default)]
    pub drive_stiffness: Option<f64>,
    /// The drive's damping, in N m s/rad or N s/m. 0 or more; needs `drive_stiffness`. Default: 0.
    #[serde(default)]
    pub drive_damping: Option<f64>,
    /// The drive's target, in rad or m; needs `drive_stiffness`. Default: 0.
    #[serde(default)]
    pub drive_target: Option<f64>,
}

/// A position drive as `joint.dynamics` and `joint.list` return it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, JsonSchema)]
pub struct JointDriveResult {
    /// N m/rad or N/m.
    pub stiffness: f64,
    /// N m s/rad or N s/m.
    pub damping: f64,
    /// rad or m.
    pub target: f64,
}

/// What `joint.dynamics` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct JointDynamicsResult {
    /// The joint, by id.
    pub joint: u64,
    /// The value set.
    pub index: usize,
    /// The effort now saved.
    pub effort: Option<f64>,
    /// The velocity now saved.
    pub velocity: Option<f64>,
    /// The damping now saved.
    pub damping: Option<f64>,
    /// The friction now saved.
    pub friction: Option<f64>,
    /// The armature now saved.
    pub armature: Option<f64>,
    /// The drive now saved.
    pub drive: Option<JointDriveResult>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Mark a named joint origin as a frame of its own in robot exports (a tool tip, a sensor mount),
/// or stop marking it.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct OriginFrameParams {
    /// The named joint origin.
    pub origin: String,
    /// Whether robot exports write it.
    pub frame: bool,
}

/// What `joint.origin_frame` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct OriginFrameResult {
    /// The joint origin.
    pub origin: String,
    /// Whether robot exports now write it.
    pub frame: bool,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
