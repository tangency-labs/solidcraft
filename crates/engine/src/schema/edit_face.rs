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
use serde_json::Value;

use super::check::whole;
use super::control_net::Uv;
use super::features::FeatureResult;
use super::net_edits::{RebuildFace, rebuild_faces};
use super::types::{FeatureCommon, feature_common};
use crate::kernel::nets::{FieldLock, FieldLocks, PointMove};
use crate::params;

/// The most control points one Edit Face moves: a whole net of the largest a face's net is.
pub const MAX_MOVES: usize = 4096;

pub(crate) const FACE: &str = "`face` must be a point [x,y,z] on the face or {\"name\": its name}";
pub(crate) const MOVES: &str = "`moves` must list 1 to 4096 moves, each {\"at\": [i, j] (the point's u and v index in the face's net), \"by\": [x, y, z] (mm, in the body's frame)}";
pub(crate) const LOCKS: &str = "`locks` must be {\"u_min\"?, \"u_max\"?, \"v_min\"?, \"v_max\"?}, each \"free\", \"g0\", \"g1\" or \"g2\"";
pub(crate) const BODY: &str = super::net_edits::BODY;

/// `v` as the face to edit: one point on it or its name.
pub(crate) fn edit_face_pick(v: Option<&Value>) -> Option<RebuildFace> {
    let one = Value::Array(vec![v?.clone()]);
    rebuild_faces(Some(&one))?.into_iter().next()
}

/// `v` as one move: `{"at": [i, j], "by": [x, y, z]}`.
fn point_move(v: &Value) -> Option<PointMove> {
    let o = v.as_object().filter(|o| o.len() == 2)?;
    let at = o.get("at")?.as_array().filter(|a| a.len() == 2)?;
    let index = |k: usize| at.get(k)?.as_u64().and_then(|n| usize::try_from(n).ok());
    let by = params::vec3(o.get("by")?)?;
    Some(PointMove { at: [index(0)?, index(1)?], by: [by.x, by.y, by.z] })
}

/// `v` as the moves: 1 to [`MAX_MOVES`] of them.
pub(crate) fn point_moves(v: Option<&Value>) -> Option<Vec<PointMove>> {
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
pub struct EditMoves(pub Vec<PointMove>);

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
        let point = generator.subschema_for::<super::types::Point3>();
        json_schema!({
            "description": "The control points moved: each its u and v index in the face's net (inspect.control_net) and its displacement in mm, in the body's frame.",
            "type": "array",
            "minItems": 1,
            "maxItems": MAX_MOVES,
            "items": {
                "type": "object",
                "properties": {
                    "at": {"type": "array", "items": {"type": "integer", "minimum": 0}, "minItems": 2, "maxItems": 2},
                    "by": point
                },
                "required": ["at", "by"],
                "additionalProperties": false
            }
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
#[derive(Debug, Deserialize, JsonSchema)]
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
#[derive(Debug, Deserialize, JsonSchema)]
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
