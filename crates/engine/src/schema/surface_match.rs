//! Contract for `surface.match` in `cmd/surface_match.rs` (#10981). It returns `add_feature`'s
//! reply, a [`super::features::FeatureResult`].

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer};
use serde_json::{Value, json};
use solidcraft_kernel::api::record::Vec3;
use solidcraft_kernel::{Construction, Continuity};

use super::check::whole;
use super::surface_mirror::is_mirror;
use super::types::{PlaneOrFace, Point3, StringList, present};
use crate::params;

/// Rebuild one face of a surface body so that its boundary nearest a picked edge chain of another
/// body lies on that chain and repeats that body's shape there up to `order`, while the opposite
/// boundary keeps its place; or, with `sides`, so that up to four of its sides do so together. The
/// body keeps its name: a match changes it rather than making one.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = target_unless_mirror)]
pub struct MatchSurfaceParams {
    /// The surface body whose face is rebuilt, by name.
    #[serde(deserialize_with = "body")]
    pub body: String,
    #[serde(default)]
    pub faces: Option<MatchFaces>,
    /// The body the seam must meet, by name. With `order` mirror it can be left out: the picked
    /// edges are then `body`'s own.
    #[serde(default, deserialize_with = "target")]
    #[schemars(with = "String")]
    pub target: Option<String>,
    /// Points on one edge chain of the target: the rebuilt boundary takes its place.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "MatchEdges")]
    pub edges: Option<MatchEdges>,
    /// How closely the seam follows the target: `g1` (tangent), `g2` (curvature, the default) or
    /// `g3`; or `mirror`: the picked edges lie in a mirror plane, which the rebuilt face leaves at a
    /// right angle, so that its mirror image carries on from it smoothly. In any case.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "MatchOrder")]
    pub order: Option<MatchOrder>,
    /// With `order` mirror: the mirror plane, or a planar face in it. Left out, it is found from the
    /// picked edges, which must then not be straight.
    #[serde(default)]
    pub plane: Option<PlaneOrFace>,
    /// In place of `target`, `edges` and `order`: one to four sides of the face, each with its own,
    /// matched together so that all of them hold, at the corners they share too. Each entry is for
    /// the side nearest its edges; the order of the entries does not matter. Sides matched one after
    /// another undo each other where they share a corner. The corner between two sides not listed
    /// stays; a side not listed follows a corner it shares with a listed one. One entry is the same
    /// match as its `target`, `edges` and `order` without `sides`.
    #[serde(default)]
    pub sides: Option<MatchSides>,
    /// Whether the body's other faces stay, joined to the rebuilt one. Default: true;
    /// `timeline.redefine` without it keeps what the match has. False leaves the rebuilt face alone in
    /// the body, and of several faces on one surface rebuilds the first, not the picked one, as
    /// matches saved before the others were kept do; several `sides` always keep them. With the others kept, a face whose curved far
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

/// One side of a match of several.
#[derive(Clone, Debug, PartialEq, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct MatchSideParams {
    /// The body this side must meet, by name.
    pub target: String,
    pub edges: MatchEdges,
    /// How closely the side follows its target: `g0` (position only), `g1` (tangent), `g2`
    /// (curvature, the default) or `g3`, in any case.
    #[serde(default)]
    pub order: Option<SideOrder>,
}

/// The sides of a match of several, 1 to 4.
#[derive(Clone, Debug, PartialEq)]
pub struct MatchSides(pub Vec<MatchSideParams>);

impl<'de> Deserialize<'de> for MatchSides {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let sides = Vec::<Value>::deserialize(d)?;
        if !(1..=4).contains(&sides.len()) {
            return Err(D::Error::custom(whole("`sides` must list 1 to 4 sides, each {target, edges, order}")));
        }
        let known = ["target", "edges", "order"];
        let mut out = Vec::new();
        for (i, side) in sides.into_iter().enumerate() {
            let n = i + 1;
            if let Some(key) = side.as_object().and_then(|o| o.keys().find(|k| !known.contains(&k.as_str()))) {
                return Err(D::Error::custom(whole(format!("side {n} of `sides` takes `target`, `edges` and `order`, not `{key}`"))));
            }
            let read = serde_json::from_value(side).map_err(|e| D::Error::custom(whole(format!("side {n} of `sides`: {}", plain(&e)))))?;
            out.push(read);
        }
        Ok(MatchSides(out))
    }
}

/// The words of an error a value of this file gave, without the mark that they are a whole message.
fn plain(e: &serde_json::Error) -> String {
    super::check::said(&e.to_string())
}

impl JsonSchema for MatchSides {
    fn schema_name() -> Cow<'static, str> {
        "MatchSides".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let side = generator.subschema_for::<MatchSideParams>();
        json_schema!({"type": "array", "items": side, "minItems": 1, "maxItems": 4})
    }
}

/// The continuity of one side of several: g0 to g3.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SideOrder(pub Continuity);

impl<'de> Deserialize<'de> for SideOrder {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        if is_mirror(Some(&v)) {
            return Err(D::Error::custom(whole("`order` mirror is not supported yet beside other sides: match the side in the mirror plane alone")));
        }
        v.as_str()
            .and_then(Continuity::parse)
            .filter(|g| g.order() <= Continuity::G3.order())
            .map(SideOrder)
            .ok_or_else(|| D::Error::custom(whole("`order` must be g0, g1, g2 or g3")))
    }
}

impl JsonSchema for SideOrder {
    fn schema_name() -> Cow<'static, str> {
        "SideOrder".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"type": "string", "pattern": "^[gG][0123]$"})
    }
}

/// The handler takes a match with no `target`, or with a `plane`, only with `order` mirror, and
/// `sides` only without any of the keys it stands for.
fn target_unless_mirror(schema: &mut Schema) {
    let mirror = json!({"properties": {"order": {"pattern": "^\\s*[mM][iI][rR][rR][oO][rR]\\s*$"}}, "required": ["order", "edges"]});
    let with_target = json!({"properties": {"plane": {"type": "null"}}, "required": ["target", "edges"]});
    let several = json!({
        "properties": {"sides": {"type": "array"}},
        "required": ["sides"],
        "not": {"anyOf": [{"required": ["target"]}, {"required": ["edges"]}, {"required": ["order"]}, {"required": ["plane"]}]}
    });
    let one = json!({"properties": {"sides": {"type": "null"}}, "anyOf": [with_target, mirror]});
    schema.insert("anyOf".into(), json!([one, several]));
    // Left out is not the same as `null`, which the handler refuses.
    for key in ["/properties/target", "/properties/edges"] {
        if let Some(property) = schema.pointer_mut(key).and_then(Value::as_object_mut) {
            property.remove("default");
        }
    }
}

/// A body name, with the handler's message for anything that isn't text.
fn body<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    match Value::deserialize(d)? {
        Value::String(s) => Ok(s),
        _ => Err(D::Error::custom(whole("`body` is required"))),
    }
}

/// The target's name, with the handler's message for anything that isn't text.
fn target<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Value::deserialize(d)? {
        Value::String(s) => Ok(Some(s)),
        _ => Err(D::Error::custom(whole("`target` is required"))),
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

/// A match's continuity, as `params::continuity` reads it for a match (g1 to g3), with its
/// messages, or `None` for `mirror`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MatchOrder(pub Option<Continuity>);

impl<'de> Deserialize<'de> for MatchOrder {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        if is_mirror(Some(&v)) {
            return Ok(MatchOrder(None));
        }
        params::continuity("surface.match", Some(&v), "`order`", Construction::Match).map(|g| MatchOrder(Some(g))).map_err(|e| match e {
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
        json_schema!({"type": "string", "pattern": "^([gG][123]|\\s*[mM][iI][rR][rR][oO][rR]\\s*)$"})
    }
}
