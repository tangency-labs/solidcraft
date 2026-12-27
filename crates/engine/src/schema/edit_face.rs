//! Contract and result for Edit Face (`surface.edit_face`, `cmd/edit_face.rs`): control points of
//! one B-spline face moved, kept as an offset field over the face that is added again on every
//! evaluation.
//!
//! The handler reads its parameters with the same functions as the contract ([`edit_face_pick`],
//! [`point_moves`], [`field_locks`]), so a key fails with one message either way. Whether the face
//! is a spline face that takes the edit stays the handler's to say.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use super::check::whole;
use super::control_net::Uv;
use super::features::FeatureResult;
use super::net_edits::{RebuildFace, rebuild_faces};
use super::types::{FeatureCommon, PointExpr3, feature_common};
use crate::doc::Expr;
use crate::forms_prototype::NetPick;
use crate::kernel::nets::{Falloff, FalloffShape, FieldLock, FieldLocks};
use crate::params;

/// The most moves one Edit Face is given, each a point, a line or a region of points.
pub const MAX_MOVES: usize = 4096;
/// The most steps a falloff reaches: across the largest net.
pub(crate) const MAX_FALLOFF: u32 = 4096;
/// The most points those moves name, a point counted in each move that names it.
pub(crate) const MAX_MOVED_POINTS: usize = 1 << 20;

pub(crate) const FACE: &str = "`face` must be a point [x,y,z] on the face or {\"name\": its name}";
pub(crate) const MOVES: &str = "`moves` must list 1 to 4096 moves, each {\"at\": [i, j] (the point's u and v index in the face's net) or \"row\": i, \"column\": j or \"region\": [[i, j], [i, j]] (every point between two corners), \"by\": [x, y, z] (each a number in mm or a length expression, in the body's frame), \"falloff\"?: {\"radius\": 0 to 4096 steps on the net, \"shape\"?: \"smooth\" or \"linear\"}}";
pub(crate) const LOCKS: &str = "`locks` must be {\"u_min\"?, \"u_max\"?, \"v_min\"?, \"v_max\"?}, each \"free\", \"g0\", \"g1\" or \"g2\"";
pub(crate) const BODY: &str = super::net_edits::BODY;

/// `v` as the face to edit: one point on it or its name.
pub(crate) fn edit_face_pick(v: Option<&Value>) -> Option<RebuildFace> {
    let one = Value::Array(vec![v?.clone()]);
    rebuild_faces(Some(&one))?.into_iter().next()
}

/// One move, as given.
#[derive(Clone, Debug, PartialEq)]
pub struct EditMove {
    /// The points of the face's net that move.
    pub pick: NetPick,
    pub by: MoveBy,
    /// The points around them that move less and less.
    pub falloff: Option<Falloff>,
}

/// How far a control point moves.
#[derive(Clone, Debug, PartialEq)]
pub enum MoveBy {
    /// Three numbers, in mm.
    Fixed([f64; 3]),
    /// Length expressions (at least one was given as text), which the feature keeps.
    Driven([Expr; 3]),
}

/// `v` as a displacement `[x, y, z]`: three numbers in mm, or expressions where one is text.
fn move_by(v: &Value) -> Option<MoveBy> {
    if let Some(by) = params::vec3(v) {
        return Some(MoveBy::Fixed([by.x, by.y, by.z]));
    }
    // A number beside an expression is still in mm, whatever unit the design is in.
    let mm = |v: &Value| match v.as_f64() {
        Some(n) if n != 0.0 => Value::String(format!("{n} mm")),
        _ => v.clone(),
    };
    let written = match v {
        Value::Array(a) => Value::Array(a.iter().map(mm).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), mm(v))).collect()),
        _ => return None,
    };
    PointExpr3::deserialize(&written).ok().map(|by| MoveBy::Driven(by.0))
}

impl MoveBy {
    /// The displacement as length expressions, text without a unit in the design's.
    pub(crate) fn exprs(self, document: &crate::doc::Document) -> [Expr; 3] {
        match self {
            Self::Fixed(by) => by.map(|n| if n == 0.0 { "0".into() } else { format!("{n} mm").into() }),
            Self::Driven(by) => by.map(|e| document.with_design_unit(&e, crate::doc::expr::Kind::Length).into()),
        }
    }
}

impl<'de> Deserialize<'de> for MoveBy {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        move_by(&v).ok_or_else(|| D::Error::custom("must be [x, y, z], each a number in mm or a length expression"))
    }
}

impl JsonSchema for MoveBy {
    fn schema_name() -> Cow<'static, str> {
        PointExpr3::schema_name()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        PointExpr3::json_schema(generator)
    }
}

/// `v` as a move's falloff: `{"radius": steps, "shape"?: "smooth" | "linear"}`.
fn move_falloff(v: &Value) -> Option<Falloff> {
    let o = v.as_object()?;
    if o.keys().any(|k| !["radius", "shape"].contains(&k.as_str())) {
        return None;
    }
    let radius = o.get("radius")?.as_u64().and_then(|n| u32::try_from(n).ok()).filter(|n| *n <= MAX_FALLOFF)?;
    let shape = match o.get("shape") {
        None | Some(Value::Null) => FalloffShape::default(),
        Some(v) => match v.as_str()? {
            "smooth" => FalloffShape::Smooth,
            "linear" => FalloffShape::Linear,
            _ => return None,
        },
    };
    Some(Falloff { radius, shape })
}

/// `v` as one move: the points (`at`, `row`, `column` or `region`), `by` and maybe a `falloff`.
fn point_move(v: &Value) -> Option<EditMove> {
    let o = v.as_object()?;
    let falloff = match o.get("falloff") {
        None => None,
        Some(Value::Null) => None,
        Some(v) => Some(move_falloff(v)?),
    };
    if o.keys().filter(|key| key.as_str() != "falloff").count() != 2 {
        return None;
    }
    let by = move_by(o.get("by")?)?;
    let index = |v: &Value| v.as_u64().and_then(|n| usize::try_from(n).ok());
    let point = |v: &Value| match v.as_array()?.as_slice() {
        [i, j] => Some([index(i)?, index(j)?]),
        _ => None,
    };
    let (key, picked) = o.iter().find(|(key, _)| !["by", "falloff"].contains(&key.as_str()))?;
    let pick = match key.as_str() {
        "at" => NetPick::Point(point(picked)?),
        "row" => NetPick::Row(index(picked)?),
        "column" => NetPick::Column(index(picked)?),
        "region" => match picked.as_array()?.as_slice() {
            [a, b] => NetPick::Region([point(a)?, point(b)?]),
            _ => return None,
        },
        _ => return None,
    };
    Some(EditMove { pick, by, falloff })
}

/// `v` as the moves: 1 to [`MAX_MOVES`] of them.
pub(crate) fn point_moves(v: Option<&Value>) -> Option<Vec<EditMove>> {
    let a = v?.as_array().filter(|a| !a.is_empty() && a.len() <= MAX_MOVES)?;
    a.iter().map(point_move).collect()
}

/// `v` as one side's lock.
fn field_lock(v: Option<&Value>) -> Option<FieldLock> {
    match v {
        None | Some(Value::Null) => Some(FieldLock::Free),
        Some(v) => match v.as_str()? {
            "free" => Some(FieldLock::Free),
            "g0" => Some(FieldLock::G0),
            "g1" => Some(FieldLock::G1),
            "g2" => Some(FieldLock::G2),
            _ => None,
        },
    }
}

/// `v` as the locks on the four sides (left out or null: every side free).
pub(crate) fn field_locks(v: Option<&Value>) -> Option<FieldLocks> {
    let Some(v) = v.filter(|v| !v.is_null()) else { return Some(FieldLocks::default()) };
    let o = v.as_object()?;
    const SIDES: [&str; 4] = ["u_min", "u_max", "v_min", "v_max"];
    if o.keys().any(|k| !SIDES.contains(&k.as_str())) {
        return None;
    }
    Some(FieldLocks {
        u_min: field_lock(o.get("u_min"))?,
        u_max: field_lock(o.get("u_max"))?,
        v_min: field_lock(o.get("v_min"))?,
        v_max: field_lock(o.get("v_max"))?,
    })
}

/// The face of an Edit Face, as the contract reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct EditFacePick(pub RebuildFace);

impl<'de> Deserialize<'de> for EditFacePick {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        edit_face_pick(Some(&v)).map(EditFacePick).ok_or_else(|| D::Error::custom(whole(FACE)))
    }
}

impl JsonSchema for EditFacePick {
    fn schema_name() -> Cow<'static, str> {
        "EditFacePick".into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<super::types::Point3>();
        json_schema!({
            "description": "The face to edit: a point on it, or {\"name\": face name} (model.faces).",
            "oneOf": [
                point,
                {"type": "object", "properties": {"name": {"type": "string", "minLength": 1}}, "required": ["name"], "additionalProperties": false}
            ]
        })
    }
}

/// The moves of an Edit Face, as the contract reads them.
#[derive(Clone, Debug, PartialEq)]
pub struct EditMoves(pub Vec<EditMove>);

impl<'de> Deserialize<'de> for EditMoves {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        point_moves(Some(&v)).map(EditMoves).ok_or_else(|| D::Error::custom(whole(MOVES)))
    }
}

impl JsonSchema for EditMoves {
    fn schema_name() -> Cow<'static, str> {
        "EditMoves".into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let by = generator.subschema_for::<PointExpr3>();
        let index_pair = json!({"type": "array", "items": {"type": "integer", "minimum": 0}, "minItems": 2, "maxItems": 2});
        let falloff = json!({
            "type": ["object", "null"],
            "description": "The points around the picked ones move too, less at each step on the net, to none past `radius` steps. A side held by a lock stays.",
            "properties": {
                "radius": {"type": "integer", "minimum": 0, "maximum": MAX_FALLOFF, "description": "The most steps from a picked point."},
                "shape": {"enum": ["smooth", "linear", null], "description": "smooth (default) is flat at the picked points and at the end, linear goes straight down."}
            },
            "required": ["radius"],
            "additionalProperties": false
        });
        let one = |key: &str, pick: Value, what: &str| {
            json!({
                "type": "object",
                "description": what,
                "properties": {key: pick, "by": &by, "falloff": &falloff},
                "required": [key, "by"],
                "additionalProperties": false
            })
        };
        json_schema!({
            "description": "The control points moved: one point, a whole row or column, or a region of the face's net (inspect.control_net), and its displacement, in the body's frame. A point in two moves takes both. A displacement given as text is kept as length expressions and follows the design's parameters.",
            "type": "array",
            "minItems": 1,
            "maxItems": MAX_MOVES,
            "items": {"oneOf": [
                one("at", index_pair.clone(), "One point: its u and v index."),
                one("row", json!({"type": "integer", "minimum": 0}), "Every point of one u index."),
                one("column", json!({"type": "integer", "minimum": 0}), "Every point of one v index."),
                one("region", json!({"type": "array", "items": index_pair, "minItems": 2, "maxItems": 2}), "Every point between two corners, both included, by index: it does not go on over a closed face's seam.")
            ]}
        })
    }
}

/// The locks of an Edit Face, as the contract reads them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EditLocks(pub FieldLocks);

impl<'de> Deserialize<'de> for EditLocks {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        field_locks(Some(&v)).map(EditLocks).ok_or_else(|| D::Error::custom(whole(LOCKS)))
    }
}

impl JsonSchema for EditLocks {
    fn schema_name() -> Cow<'static, str> {
        "EditLocks".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let lock = json_schema!({"enum": ["free", "g0", "g1", "g2", null], "default": "free"});
        json_schema!({
            "description": "What each side of the face keeps: free (moves with the edit), g0 (its edge stays), g1 (and the tangent across it), g2 (and the curvature). u_min is the side at net row 0.",
            "type": ["object", "null"],
            "properties": {"u_min": lock, "u_max": lock, "v_min": lock, "v_max": lock},
            "additionalProperties": false
        })
    }
}

fn body<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let v = Value::deserialize(d)?;
    super::control_net::body_name(Some(&v)).map(|n| n.map(str::to_owned)).ok_or_else(|| D::Error::custom(whole(BODY)))
}

fn body_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"type": ["string", "null"], "minLength": 1})
}

/// Edit one B-spline face of a body in place: the control points `moves` names moved, kept as an
/// offset field over the face and added again whenever the design is evaluated, so the edit
/// follows the face through upstream changes. Analytic faces are refused (not supported yet). One
/// undo step.
#[derive(Debug, solidcraft_derive::DeserializePath, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct EditFaceParams {
    /// The body the face is on; else the body the pick finds.
    #[serde(default, deserialize_with = "body")]
    #[schemars(schema_with = "body_schema")]
    pub body: Option<String>,
    pub face: EditFacePick,
    pub moves: EditMoves,
    #[serde(default)]
    pub locks: Option<EditLocks>,
    /// Convert to freeform: edit an analytic face (plane, cylinder, cone, sphere, torus) on its
    /// exact NURBS form, which the face then keeps. Without it such a face is refused.
    #[serde(default)]
    pub freeform: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// `form.edit_face`'s parameters: the face whose control net Form mode opens as its cage, and
/// what its sides keep when Finish adds the Edit Face.
#[derive(Debug, solidcraft_derive::DeserializePath, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct EditFaceInFormParams {
    /// The body the face is on; else the body the pick finds.
    #[serde(default, deserialize_with = "body")]
    #[schemars(schema_with = "body_schema")]
    pub body: Option<String>,
    pub face: EditFacePick,
    #[serde(default)]
    pub locks: Option<EditLocks>,
    /// Convert to freeform: an analytic face opens on its exact NURBS form.
    #[serde(default)]
    pub freeform: Option<bool>,
}

/// `form.edit_face.move`'s parameters: points of the open Edit Face moved by length expressions.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MoveInFormParams {
    /// The points moved, by their number in the Form.
    #[schemars(length(min = 1))]
    pub vertices: Vec<usize>,
    /// How much of the displacement each point takes, 0 to 1. Default: all of it.
    #[serde(default)]
    pub weights: Option<Vec<f64>>,
    /// The displacement along `axes`: numbers in mm or length expressions, kept as given.
    pub by: MoveBy,
    /// Three unit directions at right angles, in the world. Default: X, Y and Z.
    #[serde(default)]
    pub axes: Option<[[f64; 3]; 3]>,
    /// `surface` (default) moves the points on the surface, as a drag does; `control` the cage's own.
    #[serde(default)]
    pub points: Option<MovedPoints>,
    /// Where each point goes before the move, in the world: a turn or scale made in the same step.
    #[serde(default)]
    pub positions: Option<Vec<[f64; 3]>>,
}

/// Which points a move in Form mode is given for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MovedPoints {
    #[default]
    Surface,
    Control,
}

/// What `surface.edit_face` returns: [`FeatureResult`]'s fields, plus the face edited and the
/// field kept.
#[derive(Debug, Serialize, JsonSchema)]
pub struct EditFaceResult {
    #[serde(flatten)]
    pub feature: FeatureResult,
    /// The body edited.
    pub body: String,
    /// The face's index in the body (the same before and after).
    pub face: usize,
    /// The face's persistent name (`model.faces`), when it has one.
    pub face_name: Option<String>,
    /// The field's degree and number of points along u and v: the face's net when it was made.
    pub degree: Uv<usize>,
    pub count: Uv<usize>,
    /// The largest displacement of a field point, in mm.
    pub largest_move_mm: f64,
}
