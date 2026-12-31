//! Contract for `surface.match` in `cmd/surface_match.rs` (#10981). It returns `add_feature`'s
//! reply, a [`super::features::FeatureResult`].

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer};
use serde_json::Value;
use solidcraft_geom::Vec3Geom;
use solidcraft_kernel::api::record::Vec3;
use solidcraft_kernel::{Construction, Continuity, MAX_CHAIN_CURVES};

use super::check::whole;
use super::types::{IdOrName, Point3, StringList, present};
use crate::params;

/// Rebuild one face of a surface body so that its boundary nearest a picked edge chain of another
/// body lies on that chain and repeats that body's shape there up to `order`, or nearest a sketch's
/// curves runs along them, while the opposite boundary keeps its place. The body keeps its name: a match changes it rather than making one.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MatchSurfaceParams {
    /// The surface body whose face is rebuilt, by name.
    #[serde(deserialize_with = "body")]
    pub body: String,
    #[serde(default)]
    pub faces: Option<MatchFaces>,
    /// What the seam must meet: a body, by name (with `edges`), or a sketch's curves.
    #[serde(deserialize_with = "target")]
    pub target: MatchTarget,
    /// Points on one edge chain of the target body: the rebuilt boundary takes its place. Needed
    /// with a body as the target, and only then.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "MatchEdges")]
    pub edges: Option<MatchEdges>,
    /// How closely the seam follows the target: `g1` (tangent), `g2` (curvature, the default) or
    /// `g3`, in any case. A curve as the target sets it: `g0` (position) alone, `g1` with a
    /// `direction` or a `surface`.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "MatchOrder")]
    pub order: Option<MatchOrder>,
    /// Whether the body's other faces stay, joined to the rebuilt one. Default: true;
    /// `timeline.redefine` without it keeps what the match has. False leaves the rebuilt face alone in
    /// the body, and of several faces on one surface rebuilds the first, not the picked one, as
    /// matches saved before the others were kept do. With the others kept, a face whose curved far
    /// side one of them shares can have more control points: an Edit Face made on it before then keeps
    /// its shape on the new net and says so, or is refused and asks to be edited again. Where the target
    /// faces against the sheet, the faces joined to the rebuilt one are turned over with it; where the
    /// match closes the sheet, all its faces face outwards, whichever way the target faces. The warning
    /// says both.
    #[serde(default)]
    pub keep_other_faces: Option<bool>,
    // Not `FeatureCommon`: a match makes no body, so `body_name` and `body_names` would do
    // nothing. `participants` stays because `timeline.redefine` passes a feature's own back.
    /// The feature's name in the timeline.
    #[serde(default)]
    pub name: Option<String>,
    /// The bodies taking part, which every feature records; each an existing body or `*`. A match
    /// changes only `body`, whatever this lists.
    #[serde(default)]
    pub participants: Option<StringList>,
}

/// A body name, with the handler's message for anything that isn't text.
fn body<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    match Value::deserialize(d)? {
        Value::String(s) => Ok(s),
        _ => Err(D::Error::custom(whole("`body` is required"))),
    }
}

/// The target, with the handler's message for anything it doesn't take.
fn target<'de, D: Deserializer<'de>>(d: D) -> Result<MatchTarget, D::Error> {
    MatchTarget::read(&Value::deserialize(d)?).map_err(|why| D::Error::custom(whole(why)))
}

/// What a match's seam must meet.
#[derive(Clone, Debug, PartialEq)]
pub enum MatchTarget {
    /// A body, by name: its edges at `edges`.
    Body(String),
    /// A sketch's curves.
    Curve(MatchCurveTarget),
}

/// The curves of a sketch a match runs a boundary along, and what it leaves them tangent to.
#[derive(Clone, Debug, PartialEq)]
pub struct MatchCurveTarget {
    /// The sketch, by id or name.
    pub sketch: Value,
    pub curves: Vec<String>,
    pub direction: Option<Vec3>,
    pub surface: Option<String>,
    /// A point on the face of `surface` to be tangent to.
    pub surface_face: Option<Vec3>,
}

impl MatchTarget {
    /// A body's name, or `{sketch, curves, direction?, surface?, surface_face?}`; the refusal's words otherwise.
    /// The command's handler and its contract both read a target here.
    pub fn read(v: &Value) -> Result<MatchTarget, String> {
        let given = match v {
            Value::String(name) => return Ok(MatchTarget::Body(name.clone())),
            Value::Object(given) => given,
            _ => return Err("`target` is required".into()),
        };
        if let Some(key) = given.keys().find(|k| !["sketch", "curves", "direction", "surface", "surface_face"].contains(&k.as_str())) {
            return Err(format!("`target` has no `{key}`: a curve target is {{sketch, curves, direction?, surface?, surface_face?}}"));
        }
        let key = |k: &str| given.get(k).filter(|v| !v.is_null());
        let sketch = key("sketch").ok_or("`target.sketch` must be a sketch id or name")?.clone();
        let curves: Vec<String> = match key("curves") {
            Some(Value::String(id)) => vec![id.clone()],
            Some(Value::Array(ids)) => ids.iter().filter_map(|id| id.as_str().map(str::to_string)).collect(),
            _ => Vec::new(),
        };
        let listed = key("curves").and_then(Value::as_array).map_or(curves.len(), Vec::len);
        if curves.is_empty() || curves.len() != listed || curves.len() > MAX_CHAIN_CURVES {
            return Err(format!("`target.curves` must list 1 to {MAX_CHAIN_CURVES} curves of its sketch, meeting end to end"));
        }
        let direction = match key("direction") {
            None => None,
            Some(d) => Some(params::direction3(d).filter(|d| d.len() > 1e-12).ok_or("`target.direction` must be a non-zero [x, y, z]")?),
        };
        let surface = match key("surface") {
            None => None,
            Some(name) => Some(name.as_str().ok_or("`target.surface` must name a surface body")?.to_string()),
        };
        if direction.is_some() && surface.is_some() {
            return Err("give `target.direction` or `target.surface`, not both".into());
        }
        let surface_face = match key("surface_face") {
            None => None,
            Some(_) if surface.is_none() => return Err("`target.surface_face` needs `target.surface`, the body the face is on".into()),
            Some(p) => Some(params::vec3(p).ok_or("`target.surface_face` must be a point [x, y, z] on the surface")?),
        };
        Ok(MatchTarget::Curve(MatchCurveTarget { sketch, curves, direction, surface, surface_face }))
    }
}

impl JsonSchema for MatchTarget {
    fn schema_name() -> Cow<'static, str> {
        "MatchTarget".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let sketch = generator.subschema_for::<IdOrName>();
        let direction = generator.subschema_for::<Option<Point3>>();
        let surface_face = direction.clone();
        json_schema!({
            "description": "What the seam must meet: a body, by name (with `edges`), or a sketch's curves.",
            "anyOf": [
                {"type": "string"},
                {
                    "type": "object",
                    "description": "Curves of a sketch, planar or 3D, meeting end to end without corners: the rebuilt boundary runs along them, the face leaving them as it left the boundary it moves (g0), or tangent to a direction or a surface (g1).",
                    "properties": {
                        "sketch": sketch,
                        "curves": {
                            "description": "The curves' ids.",
                            "anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}, "minItems": 1, "maxItems": MAX_CHAIN_CURVES}]
                        },
                        "direction": {
                            "description": "The face meets the curves tangent to this direction, as if it met the curves extruded along it.",
                            "anyOf": [direction]
                        },
                        "surface": {
                            "description": "The face meets the curves tangent to this body's surface, which they lie on.",
                            "type": ["string", "null"]
                        },
                        "surface_face": {
                            "description": "A point on the face of `surface` to be tangent to. By default the one face, all along the curves, that the rebuilt face runs on from best.",
                            "anyOf": [surface_face]
                        }
                    },
                    "required": ["sketch", "curves"],
                    "additionalProperties": false
                }
            ]
        })
    }
}

/// Points `params::vec3` reads, or none if any isn't one.
fn points(v: &[Value]) -> Option<Vec<Vec3>> {
    v.iter().map(params::vec3).collect()
}

/// Points on the face to rebuild, at most 64 (default: the body's first face).
#[derive(Clone, Debug, PartialEq)]
pub struct MatchFaces(pub Vec<Vec3>);

impl<'de> Deserialize<'de> for MatchFaces {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let faces =
            Value::deserialize(d)?.as_array().and_then(|a| points(a)).ok_or_else(|| D::Error::custom("must be a list of points [x, y, z]"))?;
        if faces.len() > 64 {
            return Err(D::Error::custom(whole("too many points on the face to rebuild")));
        }
        Ok(MatchFaces(faces))
    }
}

impl JsonSchema for MatchFaces {
    fn schema_name() -> Cow<'static, str> {
        "MatchFaces".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<Point3>();
        json_schema!({
            "description": "Points on the face to rebuild, at most 64 (default: the body's first face).",
            "type": "array",
            "items": point,
            "maxItems": 64
        })
    }
}

/// Points on one edge chain of the target: the rebuilt boundary takes its place. 1 to 10 000,
/// with the handler's message for anything else.
#[derive(Clone, Debug, PartialEq)]
pub struct MatchEdges(pub Vec<Vec3>);

impl<'de> Deserialize<'de> for MatchEdges {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Value::deserialize(d)?
            .as_array()
            .and_then(|a| points(a))
            .filter(|edges| !edges.is_empty() && edges.len() <= 10_000)
            .map(MatchEdges)
            .ok_or_else(|| D::Error::custom(whole("`edges` must list 1 to 10000 points on the target's edge chain")))
    }
}

impl JsonSchema for MatchEdges {
    fn schema_name() -> Cow<'static, str> {
        "MatchEdges".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<Point3>();
        json_schema!({
            "description": "Points on one edge chain of the target: the rebuilt boundary takes its place.",
            "type": "array",
            "items": point,
            "minItems": 1,
            "maxItems": 10000
        })
    }
}

/// A match's continuity, as `params::continuity` reads it for a match (g1 to g3), with its messages.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MatchOrder(pub Continuity);

impl<'de> Deserialize<'de> for MatchOrder {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        // What a curve as the target sets: the handler refuses it with a body.
        if v.as_str().and_then(Continuity::parse) == Some(Continuity::G0) {
            return Ok(MatchOrder(Continuity::G0));
        }
        params::continuity("surface.match", Some(&v), "`order`", Construction::Match).map(MatchOrder).map_err(|e| match e {
            crate::EngineError::BadParams { msg, .. } => D::Error::custom(whole(msg)),
            other => D::Error::custom(whole(other.to_string())),
        })
    }
}

impl JsonSchema for MatchOrder {
    fn schema_name() -> Cow<'static, str> {
        "MatchOrder".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"type": "string", "pattern": "^[gG][0123]$"})
    }
}
