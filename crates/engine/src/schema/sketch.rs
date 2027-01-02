//! Contracts and result types for sketch editing and completion in `cmd/sketch.rs`.
//!
//! The geometric constraints (`sketch.constraint.coincident`, `collinear`, `concentric`, `equal`,
//! `fix`, `horizontal_vertical`, `midpoint`, `parallel`, `perpendicular`, `symmetry` and
//! `tangent`, #12549) read their parameters from the raw JSON, in the forms and cases their
//! handlers do, so a key is read here only where its handler reads it (`line` of a Horizontal /
//! Vertical call that gives `points`, `a` and `b` of an Equal call that gives `curves`, `line` of
//! a Symmetry call that gives `point`, and so on): a call that works today gets no warning. Each
//! one is therefore read by hand, in the handler's order, and fails with the handler's message.
//! A key the handler refuses when it is left out is optional in the type and required in the
//! schema. Whether a curve or point exists, whether a model edge can be projected and whether
//! the constraint can be solved stay the handler's to check.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};

use super::check::whole;
use super::motion::require;
use super::types::{IdOrName, Point3, present};

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct EditParams {
    /// Open Model view to edit in; defaults to the focused or most recent Model view.
    #[serde(default)]
    #[schemars(range(min = 1, max = 9007199254740992_u64))]
    pub view: Option<u64>,
    pub sketch: IdOrName,
    /// A position (or null, the end of the timeline): temporarily roll to this sketch and
    /// restore that position when the edit ends. Left out, a sketch with features after it is
    /// rolled to and the current position restored, so those features rebuild once, when the
    /// edit ends (#14010). `false` leaves the timeline in place, rebuilding them after every
    /// sketch command.
    #[serde(default, deserialize_with = "present")]
    pub restore_marker: Option<EditMarker>,
}

/// `sketch.edit`'s `restore_marker`: where the timeline goes back to when the edit ends, or
/// `false` to edit with the timeline left in place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EditMarker {
    /// Roll to the sketch; restore this position (`None`: the end) when the edit ends.
    Restore(Option<usize>),
    /// Leave the timeline in place.
    InPlace,
}

impl EditMarker {
    pub(crate) fn read(v: &Value) -> Option<Self> {
        match v {
            Value::Null => Some(Self::Restore(None)),
            Value::Bool(false) => Some(Self::InPlace),
            Value::Number(n) => n.as_u64().and_then(|m| usize::try_from(m).ok()).map(|m| Self::Restore(Some(m))),
            _ => None,
        }
    }
}

impl<'de> Deserialize<'de> for EditMarker {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        Self::read(&v).ok_or_else(|| D::Error::custom("`restore_marker` must be a nonnegative timeline position, null or false"))
    }
}

impl JsonSchema for EditMarker {
    fn schema_name() -> Cow<'static, str> {
        "EditMarker".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A timeline position to restore when the edit ends (null: the end), or false to leave the timeline in place.",
            "anyOf": [{"type": "integer", "minimum": 0}, {"type": "null"}, {"const": false}]
        })
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ExitParams {
    /// Restore the temporary editor marker (default true). False transfers it directly to
    /// another editor without rebuilding the intermediate timeline.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub restore_marker: Option<bool>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct EditResult {
    pub sketching_view: u64,
    pub sketch: u64,
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct FinishResult {
    pub sketch: Option<u64>,
    pub profiles: usize,
    /// Features that worked when the sketch was opened and fail after finishing the edit.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failing: Vec<super::edit::FailingFeature>,
    /// The features whose warning the edit gave, changed or ended since the sketch was opened,
    /// such as a joined wall left floating. The entries that are a text are about the design: a
    /// body kept as it was saved, or the pieces of a body to check. Absent when there is nothing
    /// to say, and for a sketch just created.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<super::edit::ReplyWarning>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct CancelResult {
    pub sketch: u64,
    pub removed: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

// ---------------------------------------------------------------------------------------------
// The geometric constraints

type Fields = Map<String, Value>;
type Read<T> = Result<T, String>;

/// The handler's message, whole (the check puts no key in front of it).
fn refuse<T>(message: impl std::fmt::Display) -> Read<T> {
    Err(whole(message))
}

/// The sketch a command works in, as `sketch_store::target` reads `sketch`: a feature id (a whole
/// number) or a name. `null` is read as left out.
#[derive(Clone, Debug, PartialEq)]
pub enum SketchKey {
    Id(u64),
    Name(String),
}

impl JsonSchema for SketchKey {
    fn schema_name() -> Cow<'static, str> {
        "SketchKey".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "A sketch's feature id (a whole number, 0 or more) or its name.",
            "anyOf": [{"type": "integer", "minimum": 0}, {"type": "string"}]
        })
    }
}

fn sketch_of(m: &Fields) -> Read<Option<SketchKey>> {
    match m.get("sketch") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(name)) => Ok(Some(SketchKey::Name(name.clone()))),
        Some(Value::Number(n)) => match n.as_u64() {
            Some(id) => Ok(Some(SketchKey::Id(id))),
            None => refuse("`sketch` must be an id or a name"),
        },
        Some(_) => refuse("`sketch` must be an id or a name"),
    }
}

/// An optional text, as `str_` reads it (`null` is left out); anything else is refused, where
/// the handler would read it as left out.
fn text_of(m: &Fields, key: &str) -> Read<Option<String>> {
    match m.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(_) => refuse(format!("`{key}` must be text")),
    }
}

/// An optional flag, as `bool_` reads it (`null` is left out); anything else is refused, where
/// the handler would read it as left out.
fn flag_of(m: &Fields, key: &str) -> Read<Option<bool>> {
    match m.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => refuse(format!("`{key}` must be true or false")),
    }
}

/// `if_redundant`: `refuse` (in any case) turns a redundant constraint away instead of keeping
/// it; any other text keeps it.
fn if_redundant_of(m: &Fields) -> Read<Option<String>> {
    text_of(m, "if_redundant")
}

/// A model vertex `{vertex: [x, y, z], body?}` or another sketch's `{sketch, point}`, which
/// `project_point_array` projects into the sketch before `align_axis` reads its `points`.
pub(super) fn model_point_pick(v: &Value) -> bool {
    v.get("vertex").is_some() || (v.get("sketch").is_some() && v.get("point").is_some())
}

fn model_point_pick_schema(generator: &mut SchemaGenerator) -> Value {
    let point = generator.subschema_for::<Point3>();
    let sketch = generator.subschema_for::<SketchKey>();
    json!({
        "type": "object",
        "properties": {
            "vertex": point,
            "body": {"type": "string"},
            "sketch": sketch,
            "point": {"type": "string"}
        },
        "anyOf": [
            {"required": ["vertex"]},
            {"required": ["sketch", "point"]}
        ]
    })
}

/// A model edge `{edge: [x, y, z], body?}`, vertex `{vertex: [x, y, z], body?}`, another sketch's
/// `{sketch, curve}` or `{sketch, point}`, an origin axis `{axis: X|Y|Z}`, or a plane
/// `{plane: name or id}` for the line where it cuts the sketch (#7705), which
/// `project_operands` projects into the sketch before the handler reads its operands.
pub(super) fn model_pick(v: &Value) -> bool {
    v.get("edge").is_some()
        || model_point_pick(v)
        || (v.get("sketch").is_some() && v.get("curve").is_some())
        || v.get("axis").and_then(Value::as_str).is_some_and(|a| matches!(a, "X" | "Y" | "Z"))
        || v.get("plane").is_some_and(Value::is_string)
}

pub(super) fn model_pick_schema(generator: &mut SchemaGenerator) -> Value {
    let point = generator.subschema_for::<Point3>();
    let sketch = generator.subschema_for::<SketchKey>();
    json!({
        "type": "object",
        "properties": {
            "edge": point,
            "vertex": point,
            "body": {"type": "string"},
            "sketch": sketch,
            "curve": {"type": "string"},
            "point": {"type": "string"},
            "axis": {"type": "string", "enum": ["X", "Y", "Z"]},
            "plane": {"type": "string", "description": "An origin plane's name, or a construction plane's name or id: the line where it cuts the sketch."}
        },
        "anyOf": [
            {"required": ["edge"]},
            {"required": ["vertex"]},
            {"required": ["sketch", "curve"]},
            {"required": ["sketch", "point"]},
            {"required": ["axis"]},
            {"required": ["plane"]}
        ]
    })
}

/// A sketch entity a constraint is applied to: its id, or a model edge or vertex, which is
/// projected into the sketch first (the projected curve or point is then the operand, and is
/// reported in `created`). Whether the id names something and whether the model geometry can
/// be projected is the handler's to check.
#[derive(Clone, Debug, PartialEq)]
pub enum Operand {
    Id(String),
    Model(Value),
    /// A planar model face `{face: [x, y, z], body?}`, which only `sketch.constraint.parallel`
    /// takes: in a 3D sketch, the plane a drawn 3D line is held parallel to (#10616). Whether the
    /// point is on a planar face is the handler's to check.
    Face(Value),
}

impl JsonSchema for Operand {
    fn schema_name() -> Cow<'static, str> {
        "SketchOperand".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let model = model_pick_schema(generator);
        json_schema!({
            "description": "A sketch point or curve by its id, or a model edge {\"edge\": [x, y, z], \"body\"?} or vertex {\"vertex\": [x, y, z], \"body\"?}, projected into the sketch first.",
            "anyOf": [{"type": "string"}, model]
        })
    }
}

/// `key` as an operand; anything else is refused with `message`, the handler's. Left out is
/// the handler's to refuse.
fn operand_of(m: &Fields, key: &str, message: &str) -> Read<Option<Operand>> {
    match m.get(key) {
        None => Ok(None),
        Some(Value::String(id)) => Ok(Some(Operand::Id(id.clone()))),
        Some(v) if model_pick(v) => Ok(Some(Operand::Model(v.clone()))),
        Some(_) => refuse(message),
    }
}

/// An operand of `sketch.constraint.parallel`: an [`Operand`], or a planar model face, the plane
/// a drawn 3D line is held parallel to in a 3D sketch (#10616).
pub struct ParallelOperand;

impl JsonSchema for ParallelOperand {
    fn schema_name() -> Cow<'static, str> {
        "ParallelOperand".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let model = model_pick_schema(generator);
        let point = generator.subschema_for::<Point3>();
        json_schema!({
            "description": "A sketch line by its id, or a model edge {\"edge\": [x, y, z], \"body\"?} or vertex {\"vertex\": [x, y, z], \"body\"?}, projected into the sketch first. In a 3D sketch also an origin axis {\"axis\": \"X\"}, or a plane: xy, yz or xz, a construction plane's name, or a planar model face {\"face\": [x, y, z], \"body\"?}.",
            "anyOf": [
                {"type": "string"},
                model,
                {"type": "object", "properties": {"face": point, "body": {"type": "string"}}, "required": ["face"]}
            ]
        })
    }
}

/// `key` as an operand of `sketch.constraint.parallel`: [`operand_of`]'s forms, or an object with
/// `face`, which the 3D handler reads (and refuses itself when `face` is no point).
fn parallel_operand_of(m: &Fields, key: &str, message: &str) -> Read<Option<Operand>> {
    match m.get(key) {
        Some(v) if !model_pick(v) && v.get("face").is_some() => Ok(Some(Operand::Face(v.clone()))),
        _ => operand_of(m, key, message),
    }
}

/// A line's middle, as a point of a constraint: `{midpoint: line_id}`.
fn midpoint_schema() -> Value {
    json!({
        "type": "object",
        "properties": {"midpoint": {"type": "string"}},
        "required": ["midpoint"]
    })
}

/// A point of `sketch.constraint.coincident`: an id, a model edge or vertex, or a line's middle
/// as `{midpoint: line_id}`, which becomes a point tied there. A model edge's middle,
/// `{midpoint: {edge: [x,y,z], body?}}`, projects the edge and is its line's middle (#17920).
#[derive(Clone, Debug, PartialEq)]
pub enum PointOperand {
    Id(String),
    Model(Value),
    Midpoint(String),
    ModelMidpoint(Value),
}

fn external_curve_schema(generator: &mut SchemaGenerator) -> Value {
    let point = generator.subschema_for::<Point3>();
    let sketch = generator.subschema_for::<SketchKey>();
    json!({
        "type": "object",
        "properties": {"edge": point, "body": {"type": "string"}, "sketch": sketch, "curve": {"type": "string"}},
        "anyOf": [{"required": ["edge"]}, {"required": ["sketch", "curve"]}]
    })
}

impl JsonSchema for PointOperand {
    fn schema_name() -> Cow<'static, str> {
        "CoincidentOperand".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let model = model_pick_schema(generator);
        let edge = external_curve_schema(generator);
        json_schema!({
            "description": "A sketch point, curve or axis by its id, a model edge or vertex (projected into the sketch first), or a line's middle {\"midpoint\": line_id} or a model edge's middle {\"midpoint\": {\"edge\": [x, y, z], \"body\"?}}.",
            "anyOf": [{"type": "string"}, model, midpoint_schema(), {"type": "object", "properties": {"midpoint": edge}, "required": ["midpoint"]}]
        })
    }
}

/// Why a Coincident operand was refused: its `midpoint` is not a curve id, or it has no form.
enum Wrong {
    Midpoint,
    Form,
}

fn point_operand(v: Option<&Value>) -> Result<Option<PointOperand>, Wrong> {
    match v {
        None => Ok(None),
        Some(Value::String(id)) => Ok(Some(PointOperand::Id(id.clone()))),
        Some(v) if model_pick(v) => Ok(Some(PointOperand::Model(v.clone()))),
        Some(v) => match v.get("midpoint") {
            Some(Value::String(line)) => Ok(Some(PointOperand::Midpoint(line.clone()))),
            Some(edge) if (edge.get("edge").is_some() || edge.get("curve").is_some()) && model_pick(edge) => {
                Ok(Some(PointOperand::ModelMidpoint(edge.clone())))
            }
            Some(_) => Err(Wrong::Midpoint),
            None => Err(Wrong::Form),
        },
    }
}

/// One of the points of `sketch.constraint.horizontal_vertical`'s `points`: a point id, a
/// model/external reference projected into the sketch first, or a line's middle as
/// `{midpoint: line_id}` (or `{midpoint: {edge, body?}}`).
#[derive(Clone, Debug, PartialEq)]
pub enum AlignPoint {
    Id(String),
    Model(Value),
    Midpoint(String),
    ModelMidpoint(Value),
}

impl JsonSchema for AlignPoint {
    fn schema_name() -> Cow<'static, str> {
        "AlignPoint".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let model = model_point_pick_schema(generator);
        let edge = external_curve_schema(generator);
        json_schema!({
            "description": "A sketch point by its id, a model vertex or external sketch point (projected into the sketch first), or a line's middle {\"midpoint\": line_id} (it reuses the point a Midpoint constraint ties there, or makes one).",
            "anyOf": [{"type": "string"}, model, midpoint_schema(), {"type": "object", "properties": {"midpoint": edge}, "required": ["midpoint"]}]
        })
    }
}

fn align_point(v: &Value) -> Read<AlignPoint> {
    match v.get("midpoint") {
        Some(Value::String(line)) => Ok(AlignPoint::Midpoint(line.clone())),
        Some(edge) if (edge.get("edge").is_some() || edge.get("curve").is_some()) && model_pick(edge) => Ok(AlignPoint::ModelMidpoint(edge.clone())),
        Some(_) => refuse("`midpoint` must be a curve id"),
        None => match v {
            Value::String(id) => Ok(AlignPoint::Id(id.clone())),
            v if model_point_pick(v) => Ok(AlignPoint::Model(v.clone())),
            _ => refuse("`points` must be a point reference"),
        },
    }
}

/// Curve operands for `sketch.constraint.equal`'s `curves`: ids or external references projected
/// into the sketch first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EqualCurves(pub Vec<Operand>);

impl JsonSchema for EqualCurves {
    fn schema_name() -> Cow<'static, str> {
        "EqualCurves".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let item = generator.subschema_for::<Operand>();
        json_schema!({
            "description": "A list of curve ids or external edges/curves (projected into the sketch first).",
            "anyOf": [
                {"type": "string"},
                {"type": "array", "items": item, "maxItems": crate::params::MAX_STRING_LIST}
            ]
        })
    }
}

fn equal_curves_of(m: &Fields, key: &str) -> Read<Option<EqualCurves>> {
    match m.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(EqualCurves(vec![Operand::Id(s.clone())]))),
        Some(Value::Array(items)) => {
            if items.len() > crate::params::MAX_STRING_LIST {
                return refuse(format!("`{key}` may list at most {}", crate::params::MAX_STRING_LIST));
            }
            let mut out = Vec::with_capacity(items.len());
            for (i, item) in items.iter().enumerate() {
                match item {
                    Value::String(s) => out.push(Operand::Id(s.clone())),
                    v if model_pick(v) => out.push(Operand::Model(v.clone())),
                    other => return refuse(format!("`{key}` must list names; the entry {} is {other}", i + 1)),
                }
            }
            Ok(Some(EqualCurves(out)))
        }
        Some(other) => refuse(format!("`{key}` must be a list of names; it is {other}")),
    }
}

/// Names, as `params::string_list` reads them: one name or a list of names, `null` for none,
/// with its messages.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Names(pub Vec<String>);

impl JsonSchema for Names {
    fn schema_name() -> Cow<'static, str> {
        "SketchNames".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "An id, or a list of ids.",
            "anyOf": [
                {"type": "string"},
                {"type": "array", "items": {"type": "string"}, "maxItems": crate::params::MAX_STRING_LIST}
            ]
        })
    }
}

/// `key` as the handler's `string_list` reads it, with its message for anything else.
fn names_of(m: &Fields, key: &str) -> Read<Option<Names>> {
    if m.get(key).is_none_or(Value::is_null) {
        return Ok(None);
    }
    let one: Fields = m.iter().filter(|(k, _)| *k == key).map(|(k, v)| (k.clone(), v.clone())).collect();
    match crate::params::string_list("", &Value::Object(one), key) {
        Ok(names) => Ok(Some(Names(names))),
        Err(crate::EngineError::BadParams { msg, .. }) => refuse(msg),
        Err(e) => refuse(e),
    }
}

/// The fields of a call.
fn fields<'de, D: Deserializer<'de>>(d: D) -> Result<Fields, D::Error> {
    Fields::deserialize(d)
}

/// Adds a key the type has optional so that the handler refuses it when it is left out, as
/// `require`, for every one of `keys`.
fn require_all(schema: &mut Schema, keys: &[&str]) {
    for key in keys {
        require(schema, key);
    }
}

/// Requires one of two sets of keys, for the commands that take two forms.
fn require_either(schema: &mut Schema, first: &[&str], second: &[&str]) {
    schema.insert("anyOf".into(), json!([{"required": first}, {"required": second}]));
}

fn a_and_b_required(schema: &mut Schema) {
    require_all(schema, &["a", "b"]);
}

/// What a command that adds one constraint returns: the constraint, the sketch's solve and, when
/// the sketch already determined the constraint, what determines it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct Constrained {
    /// The new constraint's id.
    pub constraint: String,
    /// The sketch's solve: `{solved, dof}`.
    pub sketch: Value,
    /// `true` when other constraints already determined it: it is kept, shown as redundant (not
    /// when `if_redundant` is `refuse`, which refuses the call instead). Absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub redundant: Option<bool>,
    /// With `redundant`: the constraints that determine it, as "id (Name)".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub determined_by: Option<Vec<String>>,
}

/// What `sketch.constraint.parallel`, `perpendicular`, `collinear`,
/// `concentric` and `midpoint` return.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ConstraintResult {
    #[serde(flatten)]
    pub made: Constrained,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What Horizontal/Vertical, Horizontal and Vertical return. A list of more than two
/// points adds one constraint from the first point to each other point in one undo step.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AxisAlignResult {
    /// The first constraint's id and redundancy information; `sketch` is the final solve.
    #[serde(flatten)]
    pub made: Constrained,
    /// Every alignment constraint added, in selection order. Absent for a line or two points.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub constraints: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `sketch.constraint.tangent` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TangentResult {
    #[serde(flatten)]
    pub made: TangentMade,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What a Tangent call added.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum TangentMade {
    /// Two curves: one Tangent constraint.
    Curves(Constrained),
    /// A curve's end point for `a` or `b` (#12092): the end now lies on the other curve (a
    /// point-on-curve or, for two end points, a coincident constraint, left out when the end was
    /// already there) and its curve is tangent there.
    End {
        /// The Tangent constraint.
        constraint: String,
        /// Every constraint added, the Tangent last.
        constraints: Vec<String>,
        /// The sketch's solve: `{solved, dof}`.
        sketch: Value,
        /// `true` when they already held and other constraints already determined them: they are
        /// kept, shown as redundant (not when `if_redundant` is `refuse`, which refuses the call
        /// instead). Absent otherwise.
        #[serde(skip_serializing_if = "Option::is_none")]
        redundant: Option<bool>,
        /// With `redundant`: the constraints that determine the Tangent, as "id (Name)".
        #[serde(skip_serializing_if = "Option::is_none")]
        determined_by: Option<Vec<String>>,
    },
}

/// What `sketch.constraint.coincident` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct CoincidentResult {
    #[serde(flatten)]
    pub made: CoincidentMade,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What a Coincident call did.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum CoincidentMade {
    /// A coincident (or point-on-curve) constraint was added.
    Added(Constrained),
    /// Two plain points were merged into one shared sketch point (or already shared it).
    Merged {
        /// The surviving shared point id.
        point: String,
        /// `true` when the two points already shared the same point.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        existing: bool,
        /// The sketch's solve: `{solved, dof}`.
        sketch: Value,
    },
    /// The two points were already coincident, or the two lines already collinear: nothing was added.
    Existing {
        /// The constraint that already joins them.
        constraint: String,
        /// Always `true`.
        existing: bool,
        /// The sketch's solve: `{solved, dof}`.
        sketch: Value,
    },
    /// Two circles or arcs: the second now lies on the first (a Concentric and an Equal
    /// constraint; one of them is left out when it was already there).
    Circles {
        /// The first constraint added.
        constraint: String,
        /// Every constraint added.
        constraints: Vec<String>,
        /// The sketch's solve: `{solved, dof}`.
        sketch: Value,
    },
}

/// What `sketch.constraint.equal` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct EqualResult {
    #[serde(flatten)]
    pub made: EqualMade,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What an Equal call added.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum EqualMade {
    /// `a` and `b`: one Equal constraint.
    Pair(Constrained),
    /// `curves`: an Equal constraint from the first curve to each other one (a pair that was
    /// already equal is left out).
    Curves {
        /// The constraints added.
        constraints: Vec<String>,
        /// The sketch's solve: `{solved, dof}`.
        sketch: Value,
    },
}

/// What `sketch.constraint.symmetry` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SymmetryResult {
    /// The constraints added: one Symmetric for two points, two for two lines in endpoints mode,
    /// one SymmetricLines in lines mode (and when the mode was left out and the ends could not
    /// mirror), or a Symmetric and an Equal for two circles or arcs.
    /// About a point, one Midpoint constraint for each pair, on
    /// a new construction line (reported in `created`).
    pub constraints: Vec<String>,
    /// The sketch's solve: `{solved, dof}`.
    pub sketch: Value,
    /// Says so when the mode was left out and the lines were mirrored because their ends could not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What a Fix call did to the entities.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FixOutcome {
    /// Whether they are fixed now (`false`: released).
    pub fixed: bool,
    /// How many points and curves changed; those already as asked, the origin and projected
    /// geometry are not counted. A point placed by parameter expressions is released as plain
    /// numbers at its current place.
    pub changed: usize,
    /// Why nothing changed, when every entity picked is projected (it follows its source).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// What `sketch.constraint.fix` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FixResult {
    /// What the call did.
    pub result: FixOutcome,
    /// The sketch's solve: `{solved, dof}`.
    pub sketch: Value,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A command that takes two operands, `a` and `b`, in one form: the same keys, read with the
/// handler's message for each. `operand` and `read` name the schema and the reader of one operand
/// when the command takes more than an [`Operand`] (`sketch.constraint.parallel` a model face too).
macro_rules! two_operands {
    (
        $(#[$meta:meta])* $name:ident,
        a: $a_doc:literal, b: $b_doc:literal, what: $what:literal
    ) => {
        two_operands! { $(#[$meta])* $name, a: $a_doc, b: $b_doc, what: $what, operand: "Operand", read: operand_of }
    };
    (
        $(#[$meta:meta])* $name:ident,
        a: $a_doc:literal, b: $b_doc:literal, what: $what:literal, operand: $operand:literal, read: $read:ident
    ) => {
        $(#[$meta])*
        #[derive(Debug, JsonSchema)]
        #[schemars(deny_unknown_fields, transform = a_and_b_required)]
        pub struct $name {
            #[doc = $a_doc]
            #[serde(default, skip_serializing_if = "Option::is_none")]
            #[schemars(with = $operand)]
            pub a: Option<Operand>,
            #[doc = $b_doc]
            #[serde(default, skip_serializing_if = "Option::is_none")]
            #[schemars(with = $operand)]
            pub b: Option<Operand>,
            /// `refuse` (in any case) refuses the call when the sketch already determines the new
            /// constraint, instead of keeping it as a redundant one (any other text keeps it).
            /// Read only when the constraint turns out redundant.
            #[serde(default)]
            pub if_redundant: Option<String>,
            /// The sketch (default: the one being edited).
            #[serde(default)]
            pub sketch: Option<SketchKey>,
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let m = fields(d)?;
                let read = || -> Read<Self> {
                    let sketch = sketch_of(&m)?;
                    let a = $read(&m, "a", &format!("`a` must be {}", $what))?;
                    let b = $read(&m, "b", &format!("`b` must be {}", $what))?;
                    Ok(Self { a, b, if_redundant: if_redundant_of(&m)?, sketch })
                };
                read().map_err(D::Error::custom)
            }
        }
    };
}

two_operands! {
    /// Make two curves, a curve and a sketch axis, or a curve's end point and another curve,
    /// tangent. Two different curves are needed. In a 3D sketch, also a drawn 3D curve and a
    /// 2D curve, a model edge, or a plane.
    TangentParams,
    a: "A curve's id, or `x` / `y` for the sketch's own axis (a curve with that id wins; an axis becomes a linked construction line, reported in `created`), or a model edge, or the end point of a line or an arc (such as `l1.end`): that end then lies on the other curve, and its curve is tangent there (`constraints` lists both). In a 3D sketch also a plane: `xy`, `yz` or `xz`, a construction plane's name, or a planar model face `{face: [x, y, z], body?}`.",
    b: "The other curve, end point or plane, as `a`.",
    what: "a curve id, or x / y for a sketch axis",
    operand: "ParallelOperand",
    read: parallel_operand_of
}

two_operands! {
    /// Make two lines, or a line and a sketch axis, parallel. Two different lines are needed. In
    /// a 3D sketch, also a drawn 3D line and a plane.
    ParallelParams,
    a: "A line's id, or `x` / `y` for the sketch's own axis (a curve with that id wins; an axis becomes a linked construction line, reported in `created`), or a model edge. In a 3D sketch also a plane: `xy`, `yz` or `xz`, a construction plane's name, or a planar model face `{face: [x, y, z], body?}`.",
    b: "The other line or plane, as `a`.",
    what: "a curve id, or x / y for a sketch axis",
    operand: "ParallelOperand",
    read: parallel_operand_of
}

two_operands! {
    /// Make two lines, or a line and a sketch axis, perpendicular. Two different lines are
    /// needed. In a 3D sketch, also a drawn 3D line and a plane.
    PerpendicularParams,
    a: "A line's id, or `x` / `y` for the sketch's own axis (a curve with that id wins; an axis becomes a linked construction line, reported in `created`), or a model edge. In a 3D sketch also a plane: `xy`, `yz` or `xz`, a construction plane's name, or a planar model face `{face: [x, y, z], body?}`.",
    b: "The other line or plane, as `a`.",
    what: "a curve id, or x / y for a sketch axis",
    operand: "ParallelOperand",
    read: parallel_operand_of
}

two_operands! {
    /// Make two lines, or a line and a sketch axis, lie on one line. Two different lines are
    /// needed.
    CollinearParams,
    a: "A line's id, or `x` / `y` for the sketch's own axis (a curve with that id wins; an axis becomes a linked construction line, reported in `created`), or a model edge.",
    b: "The other line, as `a`.",
    what: "a curve id, or x / y for a sketch axis"
}

two_operands! {
    /// Give two circles or arcs one centre, or put a circle's or an arc's centre on a sketch point
    /// (the origin too), in either order.
    ConcentricParams,
    a: "A circle's or arc's id, or a sketch point's id, or a model edge or vertex.",
    b: "The other circle or arc, or the sketch point, as `a`.",
    what: "a curve id"
}

/// Match lengths for two lines or a 2D line and circular arc, radii for circles and arcs,
/// or both half-axes for ellipses. A list matches each curve to the first in one undo step.
#[derive(Debug, JsonSchema)]
#[schemars(deny_unknown_fields, transform = equal_required)]
pub struct EqualParams {
    /// A line, circle, arc or ellipse, or a model edge. Read when `curves` is not given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Operand")]
    pub a: Option<Operand>,
    /// A curve of the same kind as `a`, a circle paired with an arc, or a line paired with
    /// a circular arc in a 2D sketch. The line matches the length along the arc in either
    /// pick order. Read when `curves` is not given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Operand")]
    pub b: Option<Operand>,
    /// 2 to 200 lines, circles or arcs, or ellipses (ids or external edges/curves projected into
    /// the sketch first), each made equal to the first. A pair can also be a 2D line and
    /// circular arc. When the key is given (`null` too), `a` and
    /// `b` are ignored, and so is `if_redundant`.
    #[serde(default)]
    pub curves: Option<EqualCurves>,
    /// `refuse` (in any case) refuses the call when the sketch already determines the new
    /// constraint, instead of keeping it as a redundant one (any other text keeps it). Read
    /// only with `a` and `b`, and when the constraint turns out redundant.
    #[serde(default)]
    pub if_redundant: Option<String>,
    /// The sketch (default: the one being edited).
    #[serde(default)]
    pub sketch: Option<SketchKey>,
}

fn equal_required(schema: &mut Schema) {
    require_either(schema, &["a", "b"], &["curves"]);
}

impl<'de> Deserialize<'de> for EqualParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let m = fields(d)?;
        let read = || -> Read<Self> {
            if m.contains_key("curves") {
                let curves = equal_curves_of(&m, "curves")?;
                if !(2..=200).contains(&curves.as_ref().map_or(0, |c| c.0.len())) {
                    return refuse("`curves` must list 2 to 200 lines, circles/arcs or ellipses");
                }
                return Ok(Self { a: None, b: None, curves, if_redundant: None, sketch: sketch_of(&m)? });
            }
            let sketch = sketch_of(&m)?;
            let a = operand_of(&m, "a", "`a` must be a curve id")?;
            let b = operand_of(&m, "b", "`b` must be a curve id")?;
            Ok(Self { a, b, curves: None, if_redundant: if_redundant_of(&m)?, sketch })
        };
        read().map_err(D::Error::custom)
    }
}

/// Make two points coincident, put a point on a curve or a sketch axis, make two lines collinear,
/// or put one circle or arc on another (concentric and equal).
#[derive(Debug, JsonSchema)]
#[schemars(deny_unknown_fields, transform = a_and_b_required)]
pub struct CoincidentParams {
    /// A point, a curve or axis (`x` / `y`: the sketch's own axes, unless a curve has that id; an
    /// axis becomes a linked construction line on it, reported in `created`), a line's middle
    /// `{midpoint: line_id}` or a model edge or vertex.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PointOperand")]
    pub a: Option<PointOperand>,
    /// The other one, as `a`. Two lines become collinear; two circles or arcs make the
    /// second lie on the first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "PointOperand")]
    pub b: Option<PointOperand>,
    /// `refuse` (in any case) refuses the call when the sketch already determines the new
    /// constraint, instead of keeping it as a redundant one (any other text keeps it). Read
    /// only when a constraint is added for a point and a point, a point and a curve or two
    /// lines, and it turns out redundant.
    #[serde(default)]
    pub if_redundant: Option<String>,
    /// The sketch (default: the one being edited).
    #[serde(default)]
    pub sketch: Option<SketchKey>,
}

impl<'de> Deserialize<'de> for CoincidentParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let m = fields(d)?;
        let read = || -> Read<Self> {
            let sketch = sketch_of(&m)?;
            let (a, b) = (point_operand(m.get("a")), point_operand(m.get("b")));
            // The handler looks at the middles first, then `b`, then `a`.
            if matches!(a, Err(Wrong::Midpoint)) || matches!(b, Err(Wrong::Midpoint)) {
                return refuse("`midpoint` must be a curve id");
            }
            let b = b.or_else(|_| refuse("`b` must be a point or curve"))?;
            // With no `b` the handler stops at `b` first, whatever `a` is.
            let a = a.or_else(|_| if b.is_none() { refuse("`b` must be a point or curve") } else { refuse("`a` must be a point reference") })?;
            Ok(Self { a, b, if_redundant: if_redundant_of(&m)?, sketch })
        };
        read().map_err(D::Error::custom)
    }
}

/// Make a line horizontal or vertical, or points level (same height) or plumb (one above the
/// other), by `line` or by `points`.
#[derive(Debug, JsonSchema)]
#[schemars(deny_unknown_fields, transform = horizontal_vertical_required)]
pub struct HorizontalVerticalParams {
    /// A line's id. Read when `points` is not a list; ignored when it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub line: Option<String>,
    /// Two to 200 distinct points: ids, or a line's middle as `{midpoint: line_id}`. When it is a list,
    /// `line` is ignored; anything else is ignored, as if the key were left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Vec<AlignPoint>", length(min = 2, max = 200))]
    pub points: Option<Vec<AlignPoint>>,
    /// `horizontal` or `vertical` (in any case). Default, and for any other text: horizontal when
    /// the line or the first two points are further apart across than up, else vertical.
    /// Every remaining point is aligned along that same direction.
    #[serde(default)]
    pub mode: Option<String>,
    /// `refuse` (in any case) refuses the call when the sketch already determines the new
    /// constraint, instead of keeping it as a redundant one (any other text keeps it). Read
    /// only when the constraint turns out redundant.
    #[serde(default)]
    pub if_redundant: Option<String>,
    /// The sketch (default: the one being edited).
    #[serde(default)]
    pub sketch: Option<SketchKey>,
}

fn horizontal_vertical_required(schema: &mut Schema) {
    require_either(schema, &["line"], &["points"]);
}

impl<'de> Deserialize<'de> for HorizontalVerticalParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let m = fields(d)?;
        horizontal_vertical_of(&m).map_err(D::Error::custom)
    }
}

/// The keys `sketch.constraint.horizontal_vertical`, `horizontal` and `vertical` share, read as
/// their handler reads them (`mode` only matters to the first).
fn horizontal_vertical_of(m: &Fields) -> Read<HorizontalVerticalParams> {
    let mode = text_of(m, "mode")?;
    let sketch = sketch_of(m)?;
    let if_redundant = if_redundant_of(m)?;
    if let Some(list) = m.get("points").and_then(Value::as_array) {
        if !(2..=200).contains(&list.len()) {
            return refuse("`points` needs 2 to 200 distinct point references");
        }
        let points = Some(list.iter().map(align_point).collect::<Read<Vec<_>>>()?);
        return Ok(HorizontalVerticalParams { line: None, points, mode, if_redundant, sketch });
    }
    let line = match m.get("line") {
        None => None,
        Some(Value::String(id)) => Some(id.clone()),
        Some(_) => return refuse("`line` must be a curve id"),
    };
    Ok(HorizontalVerticalParams { line, points: None, mode, if_redundant, sketch })
}

/// Make a line horizontal (`sketch.constraint.horizontal`) or vertical
/// (`sketch.constraint.vertical`), or points level (same height) or plumb (one above the
/// other), by `line` or by `points`: as `sketch.constraint.horizontal_vertical`, with the
/// direction set by the command instead of by `mode`.
#[derive(Debug, JsonSchema)]
#[schemars(deny_unknown_fields, transform = horizontal_vertical_required)]
pub struct AxisAlignParams {
    /// A line's id. Read when `points` is not a list; ignored when it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub line: Option<String>,
    /// Two to 200 distinct points: ids, or a line's middle as `{midpoint: line_id}`. When it is a list,
    /// `line` is ignored; anything else is ignored, as if the key were left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Vec<AlignPoint>", length(min = 2, max = 200))]
    pub points: Option<Vec<AlignPoint>>,
    /// `refuse` (in any case) refuses the call when the sketch already determines the new
    /// constraint, instead of keeping it as a redundant one (any other text keeps it). Read
    /// only when the constraint turns out redundant.
    #[serde(default)]
    pub if_redundant: Option<String>,
    /// The sketch (default: the one being edited).
    #[serde(default)]
    pub sketch: Option<SketchKey>,
}

impl<'de> Deserialize<'de> for AxisAlignParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let m = fields(d)?;
        let read = || -> Read<Self> {
            let HorizontalVerticalParams { line, points, if_redundant, sketch, .. } = horizontal_vertical_of(&m)?;
            Ok(Self { line, points, if_redundant, sketch })
        };
        read().map_err(D::Error::custom)
    }
}

/// Tie a point to the middle of a line or of an arc (halfway along the arc, not the middle of its
/// chord), or make two lines' middles meet (the first stays, the second moves), by `point` and
/// `line` or by `a` and `b`.
#[derive(Debug, JsonSchema)]
#[schemars(deny_unknown_fields, transform = midpoint_required)]
pub struct MidpointParams {
    /// A point or a line or arc, in pick order (a point and a line or arc either way round, or two lines). When
    /// `a` or `b` is given (`null` too), `point` and `line` are ignored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Operand")]
    pub a: Option<Operand>,
    /// The other one, as `a`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Operand")]
    pub b: Option<Operand>,
    /// The point. Read when neither `a` nor `b` is given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Operand")]
    pub point: Option<Operand>,
    /// The line or arc it goes to the middle of. Read when neither `a` nor `b` is given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Operand")]
    pub line: Option<Operand>,
    /// `refuse` (in any case) refuses the call when the sketch already determines the new
    /// constraint, instead of keeping it as a redundant one (any other text keeps it). Read
    /// only when the constraint turns out redundant.
    #[serde(default)]
    pub if_redundant: Option<String>,
    /// The sketch (default: the one being edited).
    #[serde(default)]
    pub sketch: Option<SketchKey>,
}

fn midpoint_required(schema: &mut Schema) {
    require_either(schema, &["a", "b"], &["point", "line"]);
}

impl<'de> Deserialize<'de> for MidpointParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let m = fields(d)?;
        let read = || -> Read<Self> {
            let sketch = sketch_of(&m)?;
            let none = Self { a: None, b: None, point: None, line: None, if_redundant: None, sketch };
            if m.contains_key("a") || m.contains_key("b") {
                // A `null` is a value here, which the handler refuses.
                let a = operand_of(&m, "a", "`a` must be a point or line id")?;
                let b = operand_of(&m, "b", "`b` must be a point or line id")?;
                return Ok(Self { a, b, if_redundant: if_redundant_of(&m)?, ..none });
            }
            let point = operand_of(&m, "point", "`point` must be a point reference")?;
            let line = operand_of(&m, "line", "`line` must be a curve id")?;
            Ok(Self { point, line, if_redundant: if_redundant_of(&m)?, ..none })
        };
        read().map_err(D::Error::custom)
    }
}

/// The geometry to mirror when the operands are lines.
#[derive(Clone, Copy, Debug, Default, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SymmetryMode {
    /// Mirror both endpoint pairs.
    #[default]
    Endpoints,
    /// Mirror the lines while leaving the endpoints free to slide along them.
    Lines,
}

impl SymmetryMode {
    pub(crate) fn read(value: Option<&Value>) -> Result<Self, &'static str> {
        match value {
            None => Ok(Self::Endpoints),
            Some(Value::String(mode)) if mode == "endpoints" => Ok(Self::Endpoints),
            Some(Value::String(mode)) if mode == "lines" => Ok(Self::Lines),
            _ => Err("`mode` must be endpoints or lines"),
        }
    }
}

/// Make two points, two lines or two circles or arcs mirror images about a line or a sketch axis
/// (`line`), or about a point (`point`): each pair then joined by a construction line that the
/// point is the middle of.
#[derive(Debug, JsonSchema)]
#[schemars(deny_unknown_fields, transform = symmetry_required)]
pub struct SymmetryParams {
    /// The first point or curve (circles and arcs mirror their centres). It stays; the second
    /// moves onto its mirror image. In 3D, either may move unless it is fixed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Operand")]
    pub a: Option<Operand>,
    /// The second point or curve, as `a`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Operand")]
    pub b: Option<Operand>,
    /// The symmetry line's id, or `x` / `y` for the sketch's own axis (a curve with that id wins;
    /// an axis becomes a linked construction line, reported in `created`). A point's id (or
    /// `origin`) instead makes the symmetry about that point. For 3D points and curves, the plane
    /// they mirror across. Read when `point` is not given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ParallelOperand")]
    pub line: Option<Operand>,
    /// The point the symmetry is about. When the key is given (`null` too), `line` is ignored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Operand")]
    pub point: Option<Operand>,
    /// Use `lines` with two lines and a symmetry line or sketch axis. Left out: `endpoints`,
    /// except that two lines whose ends cannot mirror (such as lines that keep different
    /// lengths) are tried as `lines` before the call is refused.
    #[serde(default)]
    pub mode: SymmetryMode,
    /// The sketch (default: the one being edited).
    #[serde(default)]
    pub sketch: Option<SketchKey>,
}

fn symmetry_required(schema: &mut Schema) {
    require_all(schema, &["a", "b"]);
    require_either(schema, &["line"], &["point"]);
}

impl<'de> Deserialize<'de> for SymmetryParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let m = fields(d)?;
        let read = || -> Read<Self> {
            let sketch = sketch_of(&m)?;
            let (mut point, mut line) = (None, None);
            if m.contains_key("point") {
                // A `null` is a value here, which the handler refuses.
                point = operand_of(&m, "point", "`point` must be a point reference")?;
            } else {
                line = parallel_operand_of(&m, "line", "`line` must be a curve id, or x / y for a sketch axis")?;
            }
            let a = operand_of(&m, "a", "`a` must be a point or curve")?;
            let b = operand_of(&m, "b", "`b` must be a point or curve")?;
            let mode = SymmetryMode::read(m.get("mode")).map_err(whole)?;
            Ok(Self { a, b, line, point, mode, sketch })
        };
        read().map_err(D::Error::custom)
    }
}

/// Fix points and curves where they are, or release them (a curve keeps its radius too; the
/// origin and projected geometry are left as they are; a point placed by parameter expressions
/// is released where they come to now, as plain numbers).
#[derive(Debug, JsonSchema)]
#[schemars(deny_unknown_fields, transform = fix_required)]
pub struct FixParams {
    /// One point or curve (an id). Goes first among `entities`.
    #[serde(default)]
    pub entity: Option<String>,
    /// Points and curves (ids): one, or a list of up to 10000. `entity` or `entities` must name
    /// at least one.
    #[serde(default)]
    pub entities: Option<Names>,
    /// `true` fixes them all, `false` releases them all. Default: fix them, unless all are
    /// fixed already, then release them.
    #[serde(default)]
    pub fixed: Option<bool>,
    /// The sketch (default: the one being edited).
    #[serde(default)]
    pub sketch: Option<SketchKey>,
}

fn fix_required(schema: &mut Schema) {
    require_either(schema, &["entity"], &["entities"]);
}

impl<'de> Deserialize<'de> for FixParams {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let m = fields(d)?;
        let read = || -> Read<Self> {
            let entities = names_of(&m, "entities")?;
            let fixed = flag_of(&m, "fixed")?;
            // The handler reads `entity` as text only; the refusal for none at all comes first.
            if entities.as_ref().is_none_or(|e| e.0.is_empty()) && !m.get("entity").is_some_and(Value::is_string) {
                return refuse("`entity` or `entities` must name sketch points or curves");
            }
            let entity = text_of(&m, "entity")?;
            Ok(Self { entity, entities, fixed, sketch: sketch_of(&m)? })
        };
        read().map_err(D::Error::custom)
    }
}
