//! Contracts for Solid Loft in `cmd/features.rs` and the surface commands in `cmd/surface.rs`
//! (#12627): Patch, Stitch, Unstitch, Reverse
//! Normal, Thicken, Offset Surface, Untrim, Fair Surface, Extend, Trim and Surface Loft. Each adds a feature and returns
//! `add_feature`'s reply, a [`super::features::FeatureResult`] (Patch adds its crown and continuity,
//! a [`PatchResult`]).
//!
//! The handlers read their parameters from the raw JSON, so each key here reads as its handler
//! reads it and fails with the handler's message. Whether a body or a face exists, and whether a
//! value evaluates and fits the surface, stay the handlers' to check. Where a handler ignores a
//! key of the wrong type (a `chain` that isn't true or false), the contract refuses it.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use solidcraft_geom::fill::{MAX_CROWN, MIN_CROWN};
use solidcraft_kernel::Construction;

use super::check::{truncate, whole};
use super::config::NameList;
use super::features::FeatureResult;
use super::motion::require;
use super::sizes::{sizes, sizes_schema};
use super::surface_boundary::message;
use super::types::{
    AngleExpr, Direction3, FeatureCommon, IdOrName, LengthExpr, OperationParam, PlaneParam, Point3, ProfilesParam, RailFitParam, RuledCornersParam,
    SketchRef, TouchingParam, edge_rails_problem, feature_common, present,
};
use crate::params::{self, MAX_STRING_LIST};

/// The most faces, or holes, one call may pick, as `cmd/surface.rs` reads them.
const MAX_PICKS: usize = 10_000;

/// A point's schema, as [`Point3`] publishes it: [x, y, z] or {x, y, z}, in mm.
fn point_schema(generator: &mut SchemaGenerator) -> Schema {
    generator.subschema_for::<Point3>()
}

/// `body` for Unstitch, Reverse Normal and Fair Surface: text, with the handler's message for
/// anything else (`body_faces` reads a body that isn't text as left out).
fn body_name<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    match Value::deserialize(d)? {
        Value::String(name) => Ok(name),
        _ => Err(D::Error::custom(whole("`body` is required"))),
    }
}

/// Points on faces of one body, at most 10 000: the faces Unstitch takes out, Reverse Normal turns
/// over or Fair Surface fairs. An item that isn't a point, or `faces` that isn't a list, is
/// refused.
#[derive(Clone, Debug, PartialEq)]
pub struct FacePoints(pub Vec<Value>);

impl<'de> Deserialize<'de> for FacePoints {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::Array(points) if points.len() > MAX_PICKS => Err(D::Error::custom(whole("too many faces"))),
            Value::Array(points) if points.iter().all(|p| params::vec3(p).is_some()) => Ok(FacePoints(points)),
            _ => Err(D::Error::custom("must list points [x, y, z] on the body's faces")),
        }
    }
}

impl JsonSchema for FacePoints {
    fn schema_name() -> Cow<'static, str> {
        "FacePoints".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        json_schema!({"type": "array", "items": point_schema(generator), "maxItems": MAX_PICKS})
    }
}

/// The handlers' message for `bodies` with no body in it.
const BODIES_MESSAGE: &str = "`bodies` must list bodies";

/// `bodies` for Stitch and Thicken: a name or a list of 1 to 10 000 names, read as
/// `params::string_list` reads it (through [`NameList`]), with its messages. `string_list` reads
/// `null` as no names, which the handlers then refuse; the contract refuses `null` and an empty
/// list with that message.
fn surface_bodies<'de, D: Deserializer<'de>>(d: D) -> Result<Option<NameList>, D::Error> {
    let v = Value::deserialize(d)?;
    let names = if v.is_null() { NameList::default() } else { NameList::deserialize(v).map_err(D::Error::custom)? };
    if names.0.is_empty() { Err(D::Error::custom(whole(BODIES_MESSAGE))) } else { Ok(Some(names)) }
}

/// The schema of [`surface_bodies`]. Not `NameList`'s own, which allows the empty list.
fn bodies_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "The surface bodies, by name: one, or a list of 1 to 10 000.",
        "anyOf": [
            {"type": "string"},
            {"type": "array", "items": {"type": "string"}, "minItems": 1, "maxItems": MAX_STRING_LIST}
        ]
    })
}

fn bodies_required(schema: &mut Schema) {
    schema.insert("anyOf".into(), json!([{"required": ["bodies"]}, {"required": ["body_features"]}]));
}

/// Thicken's sheets: surface bodies, faces of solids or features that make surfaces.
fn sheets_required(schema: &mut Schema) {
    schema.insert("anyOf".into(), json!([{"required": ["bodies"]}, {"required": ["faces"]}, {"required": ["body_features"]}]));
}

/// Thicken's `faces`, read by the handler's own reader ([`crate::cmd::face_picks`]), with its message.
fn picked_faces<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    let v = Value::deserialize(d)?;
    if v.is_null() {
        return Ok(None);
    }
    crate::cmd::face_picks(&v).map_err(|why| D::Error::custom(whole(why)))?;
    Ok(Some(v))
}

/// The schema of [`picked_faces`].
fn picked_faces_schema(generator: &mut SchemaGenerator) -> Schema {
    let point = point_schema(generator);
    json_schema!({
        "description": "Faces of solids: a point [x, y, z] in mm on each, or {face, body} with the name of its body where several meet.",
        "anyOf": [
            {"type": "null"},
            {
                "type": "array",
                "minItems": 1,
                "maxItems": crate::cmd::MAX_FACES,
                "items": {"anyOf": [
                    point,
                    {
                        "type": "object",
                        "properties": {"face": point, "body": {"type": ["string", "null"]}},
                        "required": ["face"],
                        "additionalProperties": false
                    }
                ]}
            }
        ]
    })
}

/// Sew surface bodies into the first one along the edges they share; a solid when they close,
/// unless `stays_surface`.
/// Keeps the first body's name unless `body_name` is given. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = bodies_required)]
pub struct StitchParams {
    // Optional in the type, required in the schema: left out, the handler refuses the call with
    // its own message ("`bodies` must list bodies"), which the contract gives `null` and `[]`.
    #[serde(default, deserialize_with = "surface_bodies")]
    #[schemars(schema_with = "bodies_schema")]
    pub bodies: Option<NameList>,
    /// Upstream features whose live created surface bodies are stitched.
    #[serde(default)]
    pub body_features: Option<super::types::FeatureRefList<true>>,
    /// How far apart two edges may be and still be sewn together. Default: 0, edges that meet.
    #[serde(default)]
    pub tolerance: Option<LengthExpr>,
    /// Suppress the open-boundary warning when an open sheet is intended. Default: false.
    #[serde(default)]
    pub allow_open: bool,
    /// A result whose shells close stays a closed surface body (no volume), until a Stitch
    /// without it makes it a solid. Default: false, a result that closes is a solid.
    #[serde(default)]
    pub stays_surface: Option<bool>,
    /// Default true: two sheets that run on into each other across a seam a third ends on are joined
    /// there, so they face the same way whatever the order they come in. False: sewn in that order,
    /// as features saved before it keep.
    #[serde(default)]
    pub faces_one_way: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Take faces out of a body, each a surface body of its own; the rest stay together under the
/// body's name. A solid comes apart into surfaces. Or, with `edges`, open the body along edges.
/// One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct UnstitchParams {
    /// The body, by name.
    #[serde(deserialize_with = "body_name")]
    pub body: String,
    /// Points on the faces to take out. Default: every face, each its own surface body.
    #[serde(default)]
    pub faces: Option<FacePoints>,
    /// Points on edges to open instead of faces to take out.
    #[serde(default, deserialize_with = "unstitch_edges", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "unstitch_edges_schema")]
    pub edges: Option<FacePoints>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Unstitch's `edges`: 1 to 10 000 points, with the handler's message for anything else.
fn unstitch_edges<'de, D: Deserializer<'de>>(d: D) -> Result<Option<FacePoints>, D::Error> {
    match Value::deserialize(d)? {
        Value::Array(points) if !points.is_empty() && points.len() <= MAX_PICKS && points.iter().all(|p| params::vec3(p).is_some()) => {
            Ok(Some(FacePoints(points)))
        }
        _ => Err(D::Error::custom(whole("`edges` must list points on the edges to open"))),
    }
}

fn unstitch_edges_schema(generator: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Points on edges to open, each shared by two or more faces: 1 to 10 000. Each becomes an open edge of every face it bounded; the faces stay one body unless the cuts separate them (each set cut off a surface body of its own). Not with `faces`.",
        "type": "array",
        "items": point_schema(generator),
        "minItems": 1,
        "maxItems": MAX_PICKS
    })
}

/// Turn faces of a surface body over, so their normals point the other way. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ReverseNormalParams {
    /// The surface body, by name.
    #[serde(deserialize_with = "body_name")]
    pub body: String,
    /// Points on the faces to turn over. Default: every face.
    #[serde(default)]
    pub faces: Option<FacePoints>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Give surface bodies a thickness, making solids, and combine them with other bodies. One undo
/// step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = sheets_required)]
pub struct ThickenParams {
    // One of these three is required in the schema (`sheets_required`), optional in the type, as
    // Stitch's.
    #[serde(default, deserialize_with = "surface_bodies")]
    #[schemars(schema_with = "bodies_schema")]
    pub bodies: Option<NameList>,
    // Kept as given: the handler reads its forms.
    /// Faces of solids to thicken, instead of `bodies` or beside them. The faces of one solid are
    /// copied as one hidden surface that follows them, and that is thickened.
    #[serde(default, deserialize_with = "picked_faces", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "picked_faces_schema")]
    pub faces: Option<Value>,
    /// Upstream features whose live created surface bodies are thickened.
    #[serde(default)]
    pub body_features: Option<super::types::FeatureRefList<true>>,
    // Kept as given: the handler reads its forms (one length, or one that varies across the sheet).
    #[serde(deserialize_with = "thicken_thickness")]
    #[schemars(schema_with = "thicken_thickness_schema")]
    pub thickness: Value,
    /// True: half the thickness each side of the surface. Default: false.
    #[serde(default)]
    pub symmetric: Option<bool>,
    /// How the thickened bodies combine with existing ones. Default: new.
    #[serde(default)]
    pub operation: Option<OperationParam>,
    /// A cut only: each body the cut takes material from also gives a new body of that
    /// material, the first named `body_name` where the command takes one. Default: false.
    #[serde(default)]
    pub keep_removed: Option<bool>,
    /// True: as `operation: new_component`. False, in `timeline.redefine`: take the feature out
    /// of the component it started.
    #[serde(default)]
    pub new_component: Option<bool>,
    /// With `new_component`: the component's name. Default: `Component1`, `Component2`…
    #[serde(default)]
    pub component_name: Option<String>,
    /// The bodies a join, cut or intersect works on, by name. Default: every body in the active
    /// component.
    #[serde(default)]
    pub targets: Option<NameList>,
    /// Upstream features whose live created bodies take part in a join, cut or intersect.
    #[serde(default)]
    pub target_features: Option<super::types::FeatureRefList>,
    /// True with no `targets`: a Join, Cut or Intersect takes every body it touches each time
    /// the model rebuilds, hidden or not, without a default of its own: the window's All.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub all_bodies_touched: Option<bool>,
    /// What a join makes of pieces that share no face. Default: separate.
    #[serde(default)]
    pub touching: Option<TouchingParam>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Surface Thicken's `thickness`: a length, or an object, one that varies across the sheet ([`sizes`]).
fn thicken_thickness<'de, D: Deserializer<'de>>(d: D) -> Result<Value, D::Error> {
    let v = Value::deserialize(d)?;
    match &v {
        Value::Object(o) => {
            sizes(o, solidcraft_doc::VARYING_THICKNESS_PLACES).map_err(|m| D::Error::custom(whole(format!("`thickness`: {m}"))))?;
        }
        length => {
            LengthExpr::deserialize(length.clone()).map_err(D::Error::custom)?;
        }
    }
    Ok(v)
}

fn thicken_thickness_schema(generator: &mut SchemaGenerator) -> Schema {
    let length = generator.subschema_for::<LengthExpr>();
    let varying = sizes_schema(
        generator,
        "A thickness that varies across the sheet: a size at each of two different places (world coordinates, in mm), changing evenly along the line through them and on at that rate past them. The places are put on the first sheet and stay on that sheet: they move with it when its part moves, and not with another sheet's part. Giving `bodies` another first sheet puts them on that one, where they are shown. The thickness must stay on one side of zero over the whole sheet. Flat sheets only for now.",
    );
    json_schema!({
        "description": "How thick, along each surface's normal; negative: against it. One length, or one that varies across the sheet.",
        "anyOf": [length, varying]
    })
}

/// Points on the faces to offset, 1 to 10 000, with the handler's message for anything else.
#[derive(Clone, Debug, PartialEq)]
pub struct OffsetFaces(pub Vec<Value>);

/// The handler's message for `faces` it can't use.
const OFFSET_FACES_MESSAGE: &str = "`faces` must list points on the faces to offset";

impl<'de> Deserialize<'de> for OffsetFaces {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::Array(points) if (1..=MAX_PICKS).contains(&points.len()) && points.iter().all(|p| params::vec3(p).is_some()) => {
                Ok(OffsetFaces(points))
            }
            _ => Err(D::Error::custom(whole(OFFSET_FACES_MESSAGE))),
        }
    }
}

impl JsonSchema for OffsetFaces {
    fn schema_name() -> Cow<'static, str> {
        "OffsetFaces".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Points on the faces to offset: 1 to 10 000.",
            "type": "array",
            "items": point_schema(generator),
            "minItems": 1,
            "maxItems": MAX_PICKS
        })
    }
}

fn faces_required(schema: &mut Schema) {
    require(schema, "faces");
}

/// Copy faces at a distance along their normals, as a new surface body (a solid where its faces
/// close). Every face moves to its exact offset, none is fitted; an offset that would fold a face
/// over is refused. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = faces_required)]
pub struct OffsetParams {
    // Optional in the type, required in the schema: left out, the handler refuses the call with
    // its own message, which the contract gives `null` and an empty list (`present`: a `null`
    // goes to `OffsetFaces`, which refuses it).
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "OffsetFaces")]
    pub faces: Option<OffsetFaces>,
    /// The body the faces are on, by name. Default: the body at the points.
    #[serde(default)]
    pub body: Option<String>,
    /// How far, along the faces' normals; negative: against them; 0 copies the faces.
    pub distance: LengthExpr,
    /// True: each point picks its face's whole chain of smoothly joined faces. Default: false.
    #[serde(default)]
    pub chain: Option<bool>,
    /// How far apart the offsets of two neighbouring faces may lie along their shared edge and
    /// still be joined into one edge. It does not change any face's shape. Default: 0.01 mm.
    #[serde(default)]
    pub tolerance: Option<LengthExpr>,
    /// A result whose shells close stays a surface body, which Stitch makes a solid. Default:
    /// true. False makes a solid of it, as features saved before it keep.
    #[serde(default)]
    pub stays_surface: Option<bool>,
    /// How picked faces that turn sharply across an edge they share move. "extended" (the
    /// default): as one sheet, each extended until the offsets meet or trimmed where they cross,
    /// joined exactly (the tolerance plays no part there); faces it cannot join move apart, with
    /// a warning naming them. "apart": each face on its own, so they
    /// come apart there, as features saved before it build.
    #[serde(default)]
    pub corners: Option<OffsetCornersParam>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Surface Offset's `corners`.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OffsetCornersParam {
    /// Faces across a sharp edge move as one sheet, extended or trimmed to meet.
    Extended,
    /// Each face moves on its own; across a sharp edge they come apart.
    Apart,
}

/// Untrim's `face`: `{body, point}`, a point on a face of a body, read as the handler reads it,
/// with its messages. Other keys in it are read past.
#[derive(Clone, Debug, PartialEq)]
pub struct UntrimFace(pub Value);

impl<'de> Deserialize<'de> for UntrimFace {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let face = Value::deserialize(d)?;
        if face.is_array() {
            return Err(D::Error::custom(whole(UNTRIM_FACE_LIST)));
        }
        if !face.get("body").is_some_and(Value::is_string) {
            return Err(D::Error::custom(whole("`face.body` must name a body")));
        }
        if face.get("point").and_then(params::vec3).is_none() {
            return Err(D::Error::custom(whole("`face.point` must be [x, y, z] on the face")));
        }
        Ok(UntrimFace(face))
    }
}

impl JsonSchema for UntrimFace {
    fn schema_name() -> Cow<'static, str> {
        "UntrimFace".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "The face to untrim: `body`, by name, and `point`, a point on the face.",
            "type": "object",
            "required": ["body", "point"],
            "properties": {"body": {"type": "string"}, "point": point_schema(generator)}
        })
    }
}

/// The handler's message for a list given as Untrim's `face`.
pub(crate) const UNTRIM_FACE_LIST: &str = "`face` takes one {body, point}: give several faces as `faces`";
/// The handler's message for Untrim's `faces` that isn't a list of 1 to [`MAX_UNTRIM_FACES`]
/// faces, each `{body, point}`.
pub(crate) const UNTRIM_FACES_FORM: &str = "`faces` must list 1 to 1000 faces, each {body, point}: a body's name and [x, y, z] on the face";
/// The most faces one Untrim takes.
pub(crate) const MAX_UNTRIM_FACES: usize = 1000;

/// Untrim's `faces` (#34052): 1 to 1000 faces, each `{body, point}`, read as the handler reads
/// them, with its message. Whether each body exists stays the handler's to check.
#[derive(Clone, Debug, PartialEq)]
pub struct UntrimFaces(pub Vec<Value>);

impl<'de> Deserialize<'de> for UntrimFaces {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            Value::Array(faces)
                if (1..=MAX_UNTRIM_FACES).contains(&faces.len())
                    && faces.iter().all(|f| f.get("body").is_some_and(Value::is_string) && f.get("point").and_then(params::vec3).is_some()) =>
            {
                Ok(UntrimFaces(faces))
            }
            _ => Err(D::Error::custom(whole(UNTRIM_FACES_FORM))),
        }
    }
}

impl JsonSchema for UntrimFaces {
    fn schema_name() -> Cow<'static, str> {
        "UntrimFaces".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "The faces to untrim alike in one feature, 1 to 1000, each `body`, by name, and `point`, a point on the face. Not with `face`.",
            "type": "array",
            "minItems": 1,
            "maxItems": MAX_UNTRIM_FACES,
            "items": {
                "type": "object",
                "required": ["body", "point"],
                "properties": {"body": {"type": "string"}, "point": point_schema(generator)}
            }
        })
    }
}

/// Untrim's `holes`: `"all"`, or points on the inner loops to remove, read as the handler reads
/// them, with its messages. `null` is left out (`Option`), as the handler reads it: every hole.
#[derive(Clone, Debug, PartialEq)]
pub struct UntrimHoles(pub Value);

impl<'de> Deserialize<'de> for UntrimHoles {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            v @ Value::String(_) if v == "all" => Ok(UntrimHoles(v)),
            Value::Array(points) if points.len() > MAX_PICKS => Err(D::Error::custom(whole("too many holes"))),
            Value::Array(points) if points.iter().all(|p| params::vec3(p).is_some()) => Ok(UntrimHoles(Value::Array(points))),
            Value::Array(_) => Err(D::Error::custom(whole("`holes` must list points [x, y, z] on the inner loops"))),
            _ => Err(D::Error::custom(whole("`holes` must be \"all\" or a list of points [x, y, z] on the inner loops"))),
        }
    }
}

impl JsonSchema for UntrimHoles {
    fn schema_name() -> Cow<'static, str> {
        "UntrimHoles".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "The holes to remove: \"all\" (the default), or points on their inner loops (at most 10 000). An empty list removes none, for `outer` alone.",
            "anyOf": [
                {"type": "string", "enum": ["all"]},
                {"type": "array", "items": point_schema(generator), "maxItems": MAX_PICKS},
                {"type": "null"}
            ]
        })
    }
}

/// Untrim's `outer`: `true`, `false` or `"full"` (#34053), read as the handler reads them.
#[derive(Clone, Debug, PartialEq)]
pub struct UntrimOuter(pub Value);

impl<'de> Deserialize<'de> for UntrimOuter {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        match Value::deserialize(d)? {
            v @ Value::Bool(_) => Ok(UntrimOuter(v)),
            v @ Value::String(_) if v == "full" => Ok(UntrimOuter(v)),
            _ => Err(D::Error::custom(whole("`outer` must be true, false or \"full\""))),
        }
    }
}

impl JsonSchema for UntrimOuter {
    fn schema_name() -> Cow<'static, str> {
        "UntrimOuter".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "True: restore the outer boundary to the surface's natural bounds (a free-form surface's own, an analytic surface's span of the face). \"full\": as true, and a cylinder, cone, sphere or torus goes on past the face's span to its full turn, a sphere to its poles; a cylinder or cone keeps its height. Default: false.",
            "anyOf": [
                {"type": "boolean"},
                {"type": "string", "enum": ["full"]}
            ]
        })
    }
}

fn face_or_faces_required(schema: &mut Schema) {
    schema.insert("anyOf".into(), json!([{"required": ["face"]}, {"required": ["faces"]}]));
}

/// Remove a face's holes, or restore its outer boundary, as a surface body; the face keeps its
/// name. A solid's face is copied out. Several faces (`faces`) are untrimmed alike in the one
/// feature, each as its own surface body, or each where it is. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = face_or_faces_required)]
pub struct UntrimParams {
    // Optional in the type, one of the two required in the schema: both left out, the handler
    // refuses the call with its own message ("`face` is required: …"), and both given ("give
    // `face` or `faces`, not both"). A `null` goes to `UntrimFace` or `UntrimFaces` (`present`),
    // which refuse it as the handler does.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "UntrimFace")]
    pub face: Option<UntrimFace>,
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "UntrimFaces")]
    pub faces: Option<UntrimFaces>,
    #[serde(default)]
    pub holes: Option<UntrimHoles>,
    #[serde(default)]
    pub outer: Option<UntrimOuter>,
    /// True: untrim a surface body's face where it is, not as a copy. A solid's face is always
    /// copied out. Default: false.
    #[serde(default)]
    pub in_place: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Fair Surface's `strength`: above 0 and at most 1, with the handler's message for a number out
/// of range. The handler ignores one that isn't a number; the contract refuses it.
fn fair_strength<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::Number(n) => n
            .as_f64()
            .filter(|x| *x > 0.0 && *x <= 1.0)
            .map(Some)
            .ok_or_else(|| D::Error::custom(whole("`strength` must be greater than 0 and at most 1 (the whole fairing step)"))),
        _ => Err(D::Error::custom("must be a number")),
    }
}

fn fair_strength_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "How much of the full fairing step each iteration takes: above 0, at most 1. Default: 1.",
        "type": ["number", "null"],
        "exclusiveMinimum": 0,
        "maximum": 1
    })
}

/// Fair Surface's `iterations`: 1 to 1000 (a fraction is cut to a whole number), with the
/// handler's message for a number out of range. The handler ignores one that isn't a number; the
/// contract refuses it.
fn fair_iterations<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::Number(n) => {
            n.as_f64().filter(|x| (1.0..=1000.0).contains(x)).map(Some).ok_or_else(|| D::Error::custom(whole("`iterations` must be 1 to 1000")))
        }
        _ => Err(D::Error::custom("must be a number")),
    }
}

fn fair_iterations_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "How many fairing steps: 1 to 1000. Default: 1.",
        "type": ["number", "null"],
        "minimum": 1,
        "maximum": 1000
    })
}

/// Fair a surface body's free-form faces: smooth their control points so curvature changes
/// evenly, staying within `tolerance` of where they are. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct FairParams {
    /// The surface body, by name.
    #[serde(deserialize_with = "body_name")]
    pub body: String,
    /// Points on the faces to fair. Default: every face.
    #[serde(default)]
    pub faces: Option<FacePoints>,
    #[serde(default, deserialize_with = "fair_strength")]
    #[schemars(schema_with = "fair_strength_schema")]
    pub strength: Option<f64>,
    #[serde(default, deserialize_with = "fair_iterations")]
    #[schemars(schema_with = "fair_iterations_schema")]
    pub iterations: Option<f64>,
    /// True: hold each face's boundary row of control points and the row next to it, so the face
    /// keeps meeting its neighbours in position and tangent. Default: true.
    #[serde(default)]
    pub keep_edges: Option<bool>,
    /// How far a control point may move. Default: a thousandth of the body's size.
    #[serde(default)]
    pub tolerance: Option<LengthExpr>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Surface Extend's `edges`: 1 to 10 000 points, all with the handler's message. The handler
/// and the contract both refuse an item that isn't a point.
fn extend_edges<'de, D: Deserializer<'de>>(d: D) -> Result<Option<FacePoints>, D::Error> {
    match Value::deserialize(d)? {
        Value::Array(points) if !points.is_empty() && points.len() <= MAX_PICKS && points.iter().all(|p| params::vec3(p).is_some()) => {
            Ok(Some(FacePoints(points)))
        }
        _ => Err(D::Error::custom(whole("`edges` must list points on the edges to extend"))),
    }
}

fn extend_edges_schema(generator: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Points on the boundary edges to push out (Angle, mode `law`: or on edges between two faces): 1 to 10 000.",
        "type": "array",
        "items": point_schema(generator),
        "minItems": 1,
        "maxItems": MAX_PICKS
    })
}

/// Surface Extend's `mode`, with the handler's message for an unknown one. The handler reads a
/// `mode` that isn't text as left out; the contract refuses it.
fn extend_mode<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::String(m) if ["natural", "tangent", "curvature", "law"].contains(&m.trim()) => Ok(Some(m)),
        Value::String(m) => Err(D::Error::custom(whole(format!("`mode` must be natural, tangent, curvature or law, not `{}`", m.trim())))),
        _ => Err(D::Error::custom("must be natural, tangent, curvature or law")),
    }
}

fn extend_mode_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "How the surface continues: natural, the surface itself continued; tangent, tangent to it across the edge (G1); curvature, keeping its curvature across the edge too (G2) (natural, tangent and curvature extend a trimmed edge of a curved face too, growing its trim across the surface); law, a ruled strip built from the picked edges themselves (one for each chain they form; trimmed edges too) leaving them at `angle` to the surface, or along `direction`. Default: natural.",
        "type": "string",
        "enum": ["natural", "tangent", "curvature", "law"]
    })
}

/// A face picked by a point on it, as `{body, point}`.
fn face_on_body(generator: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "type": "object",
        "properties": {
            "body": {"type": "string", "description": "The body, by name."},
            "point": point_schema(generator)
        },
        "required": ["body", "point"],
        "additionalProperties": false
    })
}

fn up_to_schema(generator: &mut SchemaGenerator) -> Schema {
    let face = face_on_body(generator);
    let whole = json_schema!({
        "type": "object",
        "properties": {"body": {"type": "string", "description": "The body, by name."}},
        "required": ["body"],
        "additionalProperties": false
    });
    let plane = generator.subschema_for::<PlaneParam>();
    json_schema!({
        "description": "Extend up to this instead of by `distance`: `bounds`, each picked edge's face back to its surface's own bounds (natural mode only; on a sheet of several faces each is sewn back to the faces it shared edges with; where its bounds no longer meet theirs, or would lie along an edge it was not sewn to, or where a face is held to the others by a corner alone, one face picked alone is left apart from them, with a warning, and several are refused); `each_other`, two faces extended at each other (`edges` picks exactly two edges, the end edge of each of two faces at a corner they share, such as two Angle strips off a base's two edges at its corner: each face is continued in its own surface past its edge until it reaches the other's surface, both are cut where they meet and sewn, the joint running from the corner up to the shorter face's top and the taller keeping its part above it; natural, tangent or curvature mode, not Angle mode, `law`; refused with the reason when they don't meet past their end edges); a face, its surface extended; a whole body, where the surface first runs into any of its faces (natural mode, or an Angle strip (mode `law`), which stops there; where the body is smaller than the extension, the surfaces of the faces it meets first are extended for the cut; where the extension passes a surface body beside its border, the surfaces of the faces it passes; the warning then names the end that stays open past the body, or says that the end could not be checked for it); or a plane.",
        "anyOf": [{"const": "bounds"}, {"const": "each_other"}, face, whole, plane]
    })
}

fn extend_required(schema: &mut Schema) {
    require(schema, "edges");
    schema.insert("anyOf".into(), json!([{"required": ["distance"]}, {"required": ["up_to"]}]));
}

/// Push boundary edges of a surface body out, or (Angle, mode `law`) build a strip off edges
/// between two faces of any body as a new surface body. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = extend_required)]
pub struct SurfaceExtendParams {
    /// The surface body, by name (Angle, mode `law`, off edges between two faces: any body).
    #[serde(deserialize_with = "body_name")]
    pub body: String,
    // Optional in the type, required in the schema: left out, the handler refuses the call with
    // its own message.
    #[serde(default, deserialize_with = "extend_edges", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "extend_edges_schema")]
    pub edges: Option<FacePoints>,
    /// How far the edges move: outward past them, or, negative, back into their face along its
    /// surface (the face trimmed along each edge's offset across it, its neighbouring edges cut
    /// there; not in Angle mode, `law`).
    #[serde(default)]
    pub distance: Option<LengthExpr>,
    #[serde(default, deserialize_with = "extend_mode", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "extend_mode_schema")]
    pub mode: Option<String>,
    /// Law mode only: the strip's angle to the surface at the edge, strictly between -90 and 90
    /// deg; 0 is tangent to the surface, positive turns toward the side the face's normal points
    /// to. Default: 0 deg.
    #[serde(default)]
    pub angle: Option<AngleExpr>,
    #[serde(default)]
    pub face: Option<ExtendFace>,
    /// Angle (mode `law`) only: how the strips meet at a sharp corner of a chain: mitre (the
    /// default; miter is an alias) or round. Inside corners are always cut back. Round is refused with
    /// `direction`: strips along one direction meet at every corner. Matching ignores case.
    #[serde(default)]
    pub corners: Option<RuledCornersParam>,
    #[serde(default)]
    pub direction: Option<ExtendDirection>,
    // Kept as given: the handler reads its forms, with its messages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "up_to_schema")]
    pub up_to: Option<Value>,
    /// True: the edges next to an extended edge are lengthened to meet it. False: the extension's
    /// sides run square to the edge. Default: true.
    #[serde(default)]
    pub neighbours: Option<bool>,
    /// A result whose shells close stays a surface body, which Stitch makes a solid. Default:
    /// true. False makes a solid of it, as features saved before it keep.
    #[serde(default)]
    pub stays_surface: Option<bool>,
    /// With `up_to` a whole body: the faces of that body the extension stops on grow too, their
    /// surfaces continued, so the two meet all along the extension's far end (a surface body's
    /// faces only). Default: false, the body left as it is.
    #[serde(default)]
    pub extend_target: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// Angle (mode `law`) only: a point on the face beside the edges that the strip leaves (#35407). The
/// handler says when it is given in another mode.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExtendFace(pub solidcraft_kernel::api::record::Vec3);

impl<'de> Deserialize<'de> for ExtendFace {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        params::vec3(&Value::deserialize(d)?)
            .map(ExtendFace)
            .ok_or_else(|| D::Error::custom(whole("`face` must be [x, y, z] on a face beside the edges")))
    }
}

impl JsonSchema for ExtendFace {
    fn schema_name() -> Cow<'static, str> {
        "ExtendFace".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let mut schema = generator.subschema_for::<Point3>();
        schema.insert(
            "description".into(),
            "Angle (mode `law`) only: a point in mm on the face beside the edges that the strip leaves, away from it, and whose surface the angle is measured from. It matters for edges between two faces (a solid's edges, a sheet's seams), whose strip is a new body. Default: the face beside the most picked edges; where two tie, as a single edge's two faces do, one of them is taken and the feature's warning says which, with a point on the other.".into(),
        );
        schema
    }
}

/// Angle (mode `law`) only: the direction the strips run along instead of at `angle` (#34043). The handler
/// says when it is given in another mode, or with `angle`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExtendDirection(pub solidcraft_kernel::api::record::Vec3);

impl<'de> Deserialize<'de> for ExtendDirection {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        // As Ruled Surface's direction is read: the same message, the same shortest length.
        super::surface_ruled::RuledDirection::deserialize(d).map(|v| ExtendDirection(v.0))
    }
}

impl JsonSchema for ExtendDirection {
    fn schema_name() -> Cow<'static, str> {
        "ExtendDirection".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let mut schema = generator.subschema_for::<Direction3>();
        schema.insert(
            "description".into(),
            "Angle (mode `law`) only, instead of `angle`: the strips run along this fixed direction from every edge, `distance` long (or up to `up_to`). Not zero. Refused where a strip would lie on the surface or, off its boundary, cross it or another strip.".into(),
        );
        schema
    }
}

/// A point or a list of points, as the handler's `keep_points` reads `key`, with its message.
/// `null` reads as left out.
fn keep_points<'de, D: Deserializer<'de>>(d: D, key: &str) -> Result<Option<Value>, D::Error> {
    let v = Value::deserialize(d)?;
    let fits = match &v {
        Value::Null => return Ok(None),
        v if params::vec3(v).is_some() => true,
        Value::Array(a) => !a.is_empty() && a.len() <= MAX_PICKS && a.iter().all(|p| params::vec3(p).is_some()),
        _ => false,
    };
    if fits { Ok(Some(v)) } else { Err(D::Error::custom(whole(format!("`{key}` must be [x, y, z] or a list of them")))) }
}

fn trim_keep<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    keep_points(d, "keep")
}

/// `keep_with`: as `keep`, or with a list in `with`, a list with a point or a list of points for
/// each surface.
fn trim_keep_with<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    let v = Value::deserialize(d)?;
    let points = |v: &Value| {
        params::vec3(v).is_some()
            || v.as_array().is_some_and(|a| !a.is_empty() && a.len() <= MAX_PICKS && a.iter().all(|p| params::vec3(p).is_some()))
    };
    let fits = match &v {
        Value::Null => return Ok(None),
        v if points(v) => true,
        Value::Array(a) => !a.is_empty() && a.len() <= MAX_PICKS && a.iter().all(points),
        _ => false,
    };
    if fits {
        Ok(Some(v))
    } else {
        Err(D::Error::custom(whole("`keep_with` must be [x, y, z] or a list of them, or with a list in `with`, one of those per surface")))
    }
}

fn keep_with_schema(generator: &mut SchemaGenerator) -> Schema {
    let point = point_schema(generator);
    let points = json!({"anyOf": [point.clone(), {"type": "array", "items": point.clone(), "minItems": 1, "maxItems": MAX_PICKS}]});
    json_schema!({
        "description": "What to keep of the other surface, as `keep` says of `body`: a point on the side to keep, or points on the regions to keep. With a list of surfaces in `with`, a list with one such entry (a point, or a list of points) per surface, in order.",
        "anyOf": [point, {"type": "array", "items": points, "minItems": 1, "maxItems": MAX_PICKS}]
    })
}

fn keep_points_schema(generator: &mut SchemaGenerator) -> Schema {
    let point = point_schema(generator);
    json_schema!({
        "description": "A point on the side to keep, or points on the regions to keep: the pieces that hang together once cut. Where the cut is by a sheet whose faces lie on several surfaces (a mutual trim or a whole-sheet tool), each point keeps the connected piece nearest it, and a point on the cut is refused. With a whole solid as the tool, one point keeps every piece on its side of the solid, inside or outside, and a list keeps the pieces nearest its points.",
        "anyOf": [point, {"type": "array", "items": point, "minItems": 1, "maxItems": MAX_PICKS}]
    })
}

/// A mutual trim's other surface, or a list of them, with the handler's message.
fn trim_with<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        v @ Value::String(_) => Ok(Some(v)),
        Value::Array(a) if !a.is_empty() && a.len() <= 64 && a.iter().all(Value::is_string) => Ok(Some(Value::Array(a))),
        _ => Err(D::Error::custom(whole("`with` must name a surface body, or list 1 to 64 of them"))),
    }
}

fn trim_with_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Mutual trim: another surface body; either or both may have several faces. Each is cut where the other meets it: by the other's surface (extended) when the other is one face or all its faces lie on one surface (coplanar stitched patches), else by the other's whole bounded sheet as it is, which must cut it through (a sheet that meets it only inside is refused). A surface whose edge or corner lies on the other ends on it and is kept whole; one that touches it only at a corner has no edge to sew, so `stitch` refuses it. `keep_with` says what to keep of it. Leave out `plane`, `tool` and `curves`. A list of surface bodies trims every surface, `body` included, by each of the others as two are (three sheets closing a corner, say), with `keep_with` one entry per surface.",
        "anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}, "minItems": 1, "maxItems": 64}]
    })
}

fn trim_tool_schema(generator: &mut SchemaGenerator) -> Schema {
    let mut face = face_on_body(generator);
    face.insert("description".into(), json!("The whole bounded cutting sheet or solid (`body`), or one extended face (`body` and `point`). A solid cuts where its boundary meets the surface; one point in `keep` then keeps every part inside the solid (a point inside it) or outside it (a point outside it)."));
    face.insert("required".into(), json!(["body"]));
    face
}

fn trim_curves_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Sketch curves to cut with.",
        "type": "object",
        "properties": {
            "sketch": {"description": "The sketch: its id or name.", "type": ["integer", "string"]},
            "curves": {"description": "Curve ids, chains meeting end to end. Default: every curve.", "type": "array", "items": {"type": "string"}, "maxItems": 1000},
            "direction": {"description": "`normal`, along the sketch's normal (the default), or a direction [x, y, z] to sweep the curves onto the surface along; or `face_normal`, to project them along the surface's own normal (each point of a curve to its nearest point of the surface)."}
        },
        "required": ["sketch"],
        "additionalProperties": false
    })
}

fn inset_keep_schema(generator: &mut SchemaGenerator) -> Schema {
    let point = point_schema(generator);
    json_schema!({
        "description": "A point on the part of the face to keep, at least the distance in from its edges, or points on several such parts (where the face is narrower than twice the distance somewhere, what is left comes apart).",
        "anyOf": [point, {"type": "array", "items": point, "minItems": 1, "maxItems": MAX_PICKS}]
    })
}

fn inset_required(schema: &mut Schema) {
    require(schema, "keep");
}

/// Trim a surface body of one face back from its edges by a distance measured along the face;
/// the surface itself is unchanged. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = inset_required)]
pub struct InsetParams {
    /// The surface body, by name: one face.
    #[serde(deserialize_with = "body_name")]
    pub body: String,
    /// How far in from the edges, along the face: more than 0.
    pub distance: LengthExpr,
    // Optional in the type, required in the schema: left out, the handler refuses the call with
    // its own message.
    #[serde(default, deserialize_with = "trim_keep", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "inset_keep_schema")]
    pub keep: Option<Value>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

fn trim_required(schema: &mut Schema) {
    require(schema, "keep");
    schema.insert("anyOf".into(), json!([{"required": ["plane"]}, {"required": ["tool"]}, {"required": ["curves"]}, {"required": ["with"]}]));
}

/// Cut a surface body with a plane, a face or sketch curves and keep the side or regions asked
/// for, or trim two surfaces against each other. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = trim_required)]
pub struct SurfaceTrimParams {
    /// The surface body, by name.
    #[serde(deserialize_with = "body_name")]
    pub body: String,
    // Optional in the type, required in the schema: left out, the handler refuses the call with
    // its own message.
    #[serde(default, deserialize_with = "trim_keep", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "keep_points_schema")]
    pub keep: Option<Value>,
    /// The plane to cut with.
    #[serde(default)]
    pub plane: Option<PlaneParam>,
    // `tool` and `curves` are kept as given: the handler reads them, with its messages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "trim_tool_schema")]
    pub tool: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "trim_curves_schema")]
    pub curves: Option<Value>,
    #[serde(default, deserialize_with = "trim_with", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "trim_with_schema")]
    pub with: Option<Value>,
    #[serde(default, deserialize_with = "trim_keep_with", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "keep_with_schema")]
    pub keep_with: Option<Value>,
    /// Mutual trim only (with `with`), default false: the side of a surface that stops short of
    /// the other, nearest the other, is continued naturally up to the other's surface, or up to
    /// its sheet as it is where its faces lie on several surfaces (refused where part of the
    /// extension would pass beside that sheet). Without it, a surface short of the other is
    /// refused.
    #[serde(default)]
    pub extend: Option<bool>,
    /// Mutual trim only (with `with`), default false: the kept pieces are sewn into `body`, and
    /// `with` is then gone, the body a Stitch of the kept pieces makes: an edge joins two faces, so
    /// where a piece ends on the middle or a seam of another the faces are not all joined there, and
    /// the warning says so. Refused where they meet along no edge.
    #[serde(default)]
    pub stitch: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// `surface_loft`'s name for itself, for the readers the contract shares with it.
const LOFT: &str = "surface.loft";

/// What `surface_loft` says about one section before it looks a sketch up: its message, or `None`.
/// The handler ignores a `body` that isn't text and a key a section doesn't take; the contract
/// refuses those too.
fn loft_section_problem(section: &Value, index: usize) -> Option<String> {
    let body = section.get("body");
    let known: &[&str] = if body.is_some_and(Value::is_string) {
        let edges = section.get("edges").and_then(Value::as_array);
        if !edges.is_some_and(|e| (1..=MAX_PICKS).contains(&e.len()) && e.iter().all(|p| params::vec3(p).is_some())) {
            return Some(whole("`sections.edges` must list 1 to 10000 points on the edges of a chain"));
        }
        if section.get("sketch").is_some() {
            return Some(whole("a section is either a sketch chain or a body edge chain"));
        }
        &["body", "edges"]
    } else {
        if crate::cmd::sketch_key(section.get("sketch")).is_none() {
            return Some(whole("`sections.sketch` must be a sketch id or name"));
        }
        match params::string_list(LOFT, section, "curves") {
            Ok(curves) if curves.len() > 1000 => return Some(whole("at most 1000 curves a section")),
            Ok(_) => {}
            Err(e) => return Some(whole(message(e))),
        }
        if let Some(Err(e)) = section.get("profiles").map(|v| ProfilesParam::deserialize(v.clone())) {
            return Some(e.to_string());
        }
        if body.is_some() {
            return Some("`sections.body` must name a body".to_string());
        }
        &["sketch", "curves", "profiles"]
    };
    let key = section.as_object()?.keys().find(|k| !known.contains(&k.as_str()))?;
    let key = truncate(key, 64);
    Some(whole(format!("unknown key `{key}` in `sections[{index}]`: a section takes {}", known.join(", "))))
}

/// A loft's `sections`, read as `surface_loft` reads them before it looks anything up, with its
/// messages. Kept as given, for the handler. Whether the sketches, curves and bodies exist, and
/// whether the sections make a loft, are the handler's to check.
#[derive(Clone, Debug, PartialEq)]
pub struct LoftSections(pub Value);

impl<'de> Deserialize<'de> for LoftSections {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        let Some(sections) = v.as_array() else {
            return Err(D::Error::custom(whole("`sections` must list the sections in order")));
        };
        if !(2..=50).contains(&sections.len()) {
            return Err(D::Error::custom(whole("a loft needs 2…50 sections")));
        }
        match sections.iter().enumerate().find_map(|(i, section)| loft_section_problem(section, i)) {
            Some(why) => Err(D::Error::custom(why)),
            None => Ok(LoftSections(v)),
        }
    }
}

impl JsonSchema for LoftSections {
    fn schema_name() -> Cow<'static, str> {
        "LoftSections".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let sketch = generator.subschema_for::<SketchRef>();
        let profiles = generator.subschema_for::<ProfilesParam>();
        let point = point_schema(generator);
        json_schema!({
            "description": "The sections in order, 2 to 50, all open or all closed. Each is one chain: {\"sketch\", \"curves\"?, \"profiles\"?} (a profile without holes, or curves meeting end to end; a planar sketch's open curves are taken only where `curves` lists them) or {\"body\", \"edges\"} (points on a chain of a body's edges; the face the chain bounds is the surface that end repeats).",
            "type": "array",
            "minItems": 2,
            "maxItems": 50,
            "items": {
                "anyOf": [
                    {
                        "type": "object",
                        "properties": {
                            "sketch": sketch,
                            "curves": {"anyOf": [{"type": "string"}, {"type": "array", "items": {"type": "string"}, "maxItems": 1000}, {"type": "null"}]},
                            "profiles": profiles
                        },
                        "required": ["sketch"],
                        "additionalProperties": false
                    },
                    {
                        "type": "object",
                        "properties": {
                            "body": {"type": "string"},
                            "edges": {"type": "array", "items": point, "minItems": 1, "maxItems": MAX_PICKS}
                        },
                        "required": ["body", "edges"],
                        "additionalProperties": false
                    }
                ]
            }
        })
    }
}

/// A loft's `continuity`: one word for each end, with the handler's messages.
fn loft_continuity<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    let v = Value::deserialize(d)?;
    let Some(words) = v.as_array().filter(|a| a.len() == 2) else {
        return Err(D::Error::custom(whole("`continuity` must be two words, one per end")));
    };
    for word in words {
        params::continuity(LOFT, Some(word), "a `continuity` entry", Construction::LoftEnds).map_err(|e| D::Error::custom(whole(message(e))))?;
    }
    Ok(Some(v))
}

fn loft_continuity_schema(_: &mut SchemaGenerator) -> Schema {
    let word = json!({"type": "string", "pattern": "^\\s*[gG][0-3]\\s*$"});
    json_schema!({
        "description": "How much of the surface at the first and at the last section the loft repeats: g0 (the default), g1 the tangent plane, g2 also the curvature, g3 also how that curvature changes.",
        "type": "array",
        "items": word,
        "minItems": 2,
        "maxItems": 2
    })
}

/// A loft's `crown`: one number for each end, with the handler's messages; `null` is 0.
fn loft_crown<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    let v = Value::deserialize(d)?;
    if v.is_null() {
        return Ok(None);
    }
    let Some(ends) = v.as_array().filter(|a| a.len() == 2) else {
        return Err(D::Error::custom(whole("`crown` must be two numbers, one per end")));
    };
    if ends.iter().all(|x| x.as_f64().is_some_and(|x| x.is_finite() && (MIN_CROWN..=MAX_CROWN).contains(&x))) {
        Ok(Some(v))
    } else {
        Err(D::Error::custom(whole("each `crown` entry must be between -0.9 (flattest) and 3 (fullest)")))
    }
}

fn loft_crown_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "How full each end leaves, -0.9 flattest to 3 fullest. Default: 0 at both.",
        "type": ["array", "null"],
        "items": {"type": "number", "minimum": MIN_CROWN, "maximum": MAX_CROWN},
        "minItems": 2,
        "maxItems": 2
    })
}

/// A loft's guide `rails`, as `features::guide_rails` reads them before it looks the sketches up,
/// with its messages: a list of `{sketch, curves}`. Kept as given, for the handler, which also
/// checks how many rails a loft takes.
#[derive(Clone, Debug, PartialEq)]
pub struct LoftRails(pub Value);

impl<'de> Deserialize<'de> for LoftRails {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        match edge_rails_problem(&v, None, false) {
            Some(why) => Err(D::Error::custom(why)),
            None => Ok(LoftRails(v)),
        }
    }
}

impl JsonSchema for LoftRails {
    fn schema_name() -> Cow<'static, str> {
        "LoftRails".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let sketch = generator.subschema_for::<SketchRef>();
        let curves = super::types::rail_pieces_schema();
        json_schema!({
            "description": "Guide rails (the command checks how many a loft takes), each {\"sketch\": the sketch its curves are in, \"curves\": its curve ids in order, 1 to 1000 (one id may be given as text)}. A piece of the rail drawn in another sketch is given as {\"sketch\": <sketch>, \"curve\": <id>}; the pieces must meet end to end. A piece on a body is {\"edge\": [x, y, z], \"body\"?: <name>}: the edge comes into a new 3D sketch as a linked curve, so the rail follows it; a rail of edges alone needs no sketch. Both ends g0.",
            "type": "array",
            "minItems": 1,
            "items": {
                "type": "object",
                "properties": {
                    "sketch": {"anyOf": [sketch, {"type": "null"}]},
                    "curves": curves
                },
                "required": ["curves"],
                "additionalProperties": false
            }
        })
    }
}

fn sections_required(schema: &mut Schema) {
    require(schema, "sections");
}

/// A loft's `connectors` (#16528), read as the handler reads them before it counts the sections,
/// with its messages; `null` is none. Kept as given, for the handler.
fn loft_connectors<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    let v = Value::deserialize(d)?;
    if v.is_null() {
        return Ok(None);
    }
    crate::cmd::loft_connectors_form(&v).map_err(|e| D::Error::custom(whole(e)))?;
    Ok(Some(v))
}

fn loft_connectors_schema(_: &mut SchemaGenerator) -> Schema {
    let point = json!({
        "type": "object",
        "properties": {
            "curve": {"description": "The id of a curve of the section's sketch.", "type": "string", "minLength": 1, "maxLength": 256},
            "at": {"description": "The fraction of the curve's own parameter in its drawn direction, 0 at its start and 1 at its end.", "type": "number", "minimum": 0, "maximum": 1}
        },
        "required": ["curve", "at"],
        "additionalProperties": false
    });
    json_schema!({
        "description": "Points the walls join (at most 64): each connector one point on every section, in the sections' order. The vertices between two connectors pair as the loft pairs them without connectors. Planar sketch sections, both ends g0; a surface loft without rails also takes them on open sections drawn in 3D sketches (not yet on closed ones, or on a body's edges).",
        "type": ["array", "null"],
        "maxItems": crate::cmd::MAX_LOFT_CONNECTORS,
        "items": {"type": "array", "items": point, "minItems": 2, "maxItems": 50}
    })
}

/// A loft's `leave` (#16528), read as the handler reads it, with its messages; `null` is none.
fn loft_leave<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    let v = Value::deserialize(d)?;
    if v.is_null() {
        return Ok(None);
    }
    crate::cmd::loft_leave_form(&v).map_err(|e| D::Error::custom(whole(e)))?;
    Ok(Some(v))
}

fn loft_leave_schema(_: &mut SchemaGenerator) -> Schema {
    let end = json!({
        "anyOf": [
            {"type": "null"},
            {
                "type": "object",
                "properties": {
                    "angle": {"description": "Degrees the direction the loft leaves the section in turns, positive outwards. Default 0.", "type": ["number", "null"], "minimum": -85, "maximum": 85},
                    "strength": {"description": "How strongly the loft holds that direction against the loft without it, above 0 and below 3. Default 1.", "type": ["number", "null"], "exclusiveMinimum": 0, "exclusiveMaximum": 3}
                },
                "additionalProperties": false
            }
        ]
    });
    json_schema!({
        "description": "How the loft leaves its first section and arrives at its last: two entries, each null (as without it) or {angle, strength}. Planar sketch sections, both ends g0, no rails; an end of solid.loft above g0 takes a strength and no angle.",
        "type": ["array", "null"],
        "items": end,
        "minItems": 2,
        "maxItems": 2
    })
}

/// A surface body through sections in order, ruled between two and smooth through three or more,
/// with no caps. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = sections_required)]
pub struct SurfaceLoftParams {
    // Optional in the type, required in the schema: left out, the handler refuses the call with
    // its own message, which the contract gives `null` (`present`: it goes to `LoftSections`).
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "LoftSections")]
    pub sections: Option<LoftSections>,
    #[serde(default, deserialize_with = "loft_continuity", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "loft_continuity_schema")]
    pub continuity: Option<Value>,
    #[serde(default, deserialize_with = "loft_crown", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "loft_crown_schema")]
    pub crown: Option<Value>,
    /// Rails apply to sketch sections only, with g0 at both ends.
    #[serde(default)]
    pub rails: Option<LoftRails>,
    /// How the rails reshape the sections. Default: scale. Used only with `rails`. A side whose
    /// edge lies in one plane in every section (within 1e-9 of the loft's size) stays in that
    /// plane when one of one or two rails lies in it: the sections are sized along and across the
    /// plane instead of turned. With one rail `rail_fit` still decides both ways (scale: the
    /// rail's size both ways; stretch: each way its share of the stretch toward the rail); with
    /// two rails each way is sized by the rails and `rail_fit` only decides a way they do not set.
    /// Where that sizing cannot keep every such plane and follow the rails, the sections turn
    /// as without the plane: a rail crossing a kept plane, two rails almost level (under 1/1000
    /// of their distance) along a way they move apart, two kept planes almost parallel
    /// (within 1e-6 rad) or crossing at under about 1e-3 rad (for a section the rails grow k
    /// times, under about 1e-3 times the square root of k) that the rails size differently
    /// across and along them, or a section whose sizing would round past 1e-9 of the loft's
    /// size (the loft within about 1e-6 rad of square to a kept plane; one rail running ahead
    /// of the other, along the line the kept planes run along, by more than about a million
    /// times the distance between the section's two guided points across that line; rails
    /// that grow the section about a million times or more).
    #[serde(default)]
    pub rail_fit: Option<RailFitParam>,
    /// Adapt the guide copy at planar G1/G2 ends. Default: false.
    #[serde(default)]
    pub adapt_guide: Option<bool>,
    /// Align the guide at [first, last] in section order. Overrides legacy planar adaptation.
    #[serde(default)]
    pub guide_alignment: Option<[bool; 2]>,
    /// The walls follow this chain between closed planar sketch sections, as `solid.loft`'s
    /// centerline: the walls of that solid loft without its two ends. Omit for rails, open or 3D
    /// sections, body edges, connectors, `keep_between` or ends above g0.
    #[serde(default, deserialize_with = "loft_centerline", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "loft_centerline_schema")]
    pub centerline: Option<Value>,
    /// Join tangent edges made by separately drawn planar section curves. Requires G0 ends and no guide.
    #[serde(default)]
    pub merge_tangent: Option<bool>,
    /// Through planar sketch sections, the walls face out of the region closed sections bound,
    /// as `solid.loft`'s faces do, and along an open section's direction crossed with its sketch
    /// normal, as `surface.extrude`'s. Default: true. False keeps each wall along its skinned
    /// surface's normal, as surface lofts saved before it build.
    #[serde(default)]
    pub faced: Option<bool>,
    /// Default true: a construction curve is not part of a section. False lofts one, as surface
    /// lofts saved before it keep.
    #[serde(default)]
    pub omit_construction: Option<bool>,
    /// Ends above g0 through planar sketch sections leave towards the next section's centre,
    /// sampled, as surface lofts saved before #20545 build them. Default: false, each such end
    /// square to its section's plane, meeting the straight extrusion of the section with the
    /// continuity asked, exactly, as `solid.loft`'s.
    #[serde(default)]
    pub sampled_ends: Option<bool>,
    /// Open sections drawn in a 3D sketch, with both ends g0 and no guide rails, are blended
    /// through points sampled along each section, which rounds their corners, as surface lofts
    /// saved before #32055 build them. Default: false, the loft runs through the sections' own
    /// curves, exactly, as it does with guide rails; where it cannot (a section of more than 4096
    /// pieces, or a strip with no area) it is blended, with a warning saying why. Where every
    /// section is a sketch's, closed ones are always lofted exactly, whatever this says, and so is
    /// a loft with `connectors`. A loft with a body's edges is blended through sampled points, open
    /// or closed, and may round its sections' corners, unless it follows guide rails with both
    /// ends g0.
    #[serde(default)]
    pub sampled_sections: Option<bool>,
    /// A result whose shells close stays a surface body, which Stitch makes a solid. Default:
    /// true. False makes a solid of it, as features saved before it keep.
    #[serde(default)]
    pub stays_surface: Option<bool>,
    #[serde(default, deserialize_with = "loft_connectors", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "loft_connectors_schema")]
    pub connectors: Option<Value>,
    #[serde(default, deserialize_with = "loft_leave", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "loft_leave_schema")]
    pub leave: Option<Value>,
    /// Two section indices, counted from 0 in `sections` order, the first before the second:
    /// the loft still runs through every section, shaped by all of them, but keeps only its
    /// part between these two, each wall cut back exactly to where they lie on it. Refused
    /// where the sections are blended through sampled points, and with a centerline. Default: the
    /// whole loft.
    #[serde(default)]
    pub keep_between: Option<[usize; 2]>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// The handler drops non-text ids from a raw list and only reads the outer loop.
/// Check every listed curve id, including a curve pick in a mixed selection.
fn loft_profile_ids_valid(pick: &Value) -> bool {
    let ids = |v: &Value| v.is_string() || v.as_array().is_some_and(|a| !a.is_empty() && a.iter().all(Value::is_string));
    if pick.is_array() {
        return ids(pick);
    }
    if let Some(curves) = pick.get("curves") {
        return ids(curves);
    }
    pick.get("loops").and_then(Value::as_array).is_none_or(|loops| loops.iter().all(|l| l.get("curves").is_some_and(ids)))
}

/// The three ways to give a solid section. The handler still looks up the sketch, profiles,
/// point or body, and checks whether those sections can make a loft together.
fn solid_loft_section(section: &Value, index: usize) -> Result<(), String> {
    // A flat 3D sketch loop (#32026) is a section of its own: a face or an apex point beside it
    // would drop it.
    let loop_3d = section.get("profiles_3d").filter(|v| !v.is_null());
    if loop_3d.is_some_and(|v| v.as_array().is_none_or(|a| !a.is_empty())) {
        for other in ["face", "point"] {
            if section.get(other).is_some_and(|v| !v.is_null()) {
                return Err(whole(format!("a section takes `{other}` or `profiles_3d`, not both")));
            }
        }
    }
    if let Some(v) = loop_3d
        && !v.as_array().is_some_and(|a| a.iter().all(|i| i.as_u64().is_some()))
    {
        return Err(whole(format!("`sections[{index}].profiles_3d` must be a list of indices")));
    }
    let face = crate::cmd::loft_face_form(section).map_err(|e| whole(message(e)))?.is_some();
    let tip = section.get("tip").filter(|v| !v.is_null());
    let keys: &[&str] = if face {
        if tip.is_some() {
            return Err(whole("`tip` goes with a section's `point`"));
        }
        &["face", "body", "sketch", "tip"]
    } else {
        if crate::cmd::sketch_key(section.get("sketch")).is_none() {
            return Err(whole("`sections[].sketch` must be a sketch id or name"));
        }
        if let Some(point) = section.get("point").filter(|v| !v.is_null()) {
            if !point.is_string() {
                return Err(whole("`sections[].point` must be a sketch point id"));
            }
            if let Some(tip) = tip {
                crate::cmd::loft_tip_form(tip).map_err(whole)?;
            }
            &["sketch", "point", "tip", "face"]
        } else {
            if tip.is_some() {
                return Err(whole("`tip` goes with a section's `point`"));
            }
            // Beside a 3D loop, `profiles` null says nothing, and beside a loop picked, an empty
            // list says nothing either (the handler refuses any profile there). Alone, an empty
            // list picks nothing and is refused.
            let picked = loop_3d.and_then(Value::as_array).is_some_and(|a| !a.is_empty());
            let says_nothing = |v: &Value| (v.is_null() && loop_3d.is_some()) || (picked && v.as_array().is_some_and(Vec::is_empty));
            if let Some(profiles) = section.get("profiles").filter(|v| !says_nothing(v)) {
                ProfilesParam::deserialize(profiles.clone()).map_err(|e| e.to_string())?;
                if let Some(i) = profiles.as_array().and_then(|picks| picks.iter().position(|pick| !loft_profile_ids_valid(pick))) {
                    return Err(whole(format!("`sections[{index}].profiles[{i}]` must list curve ids as text")));
                }
            }
            &["sketch", "profiles", "profiles_3d", "face", "point", "tip"]
        }
    };
    if let Some(key) = section.as_object().and_then(|o| o.keys().find(|k| !keys.contains(&k.as_str()))) {
        let key = truncate(key, 64);
        return Err(whole(format!("unknown key `{key}` in `sections[{index}]`")));
    }
    Ok(())
}

fn solid_loft_sections<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    let v = Value::deserialize(d)?;
    let sections = crate::cmd::loft_sections_form(Some(&v)).map_err(|e| D::Error::custom(whole(message(e))))?;
    for (i, section) in sections.iter().enumerate() {
        solid_loft_section(section, i).map_err(D::Error::custom)?;
    }
    Ok(Some(v))
}

fn solid_loft_sections_schema(generator: &mut SchemaGenerator) -> Schema {
    let sketch = generator.subschema_for::<SketchRef>();
    let profiles = generator.subschema_for::<ProfilesParam>();
    let face = point_schema(generator);
    let absent = json!({"type": "null"});
    json_schema!({
        "description": "Two to fifty sections in order. Match their hole counts. A sketch point closes an end to a tip and requires sections without holes.",
        "type": "array",
        "minItems": 2,
        "maxItems": 50,
        "items": {
            "anyOf": [
                {
                    "description": "Profiles of a sketch. By default a loop inside another loop makes a hole.",
                    "type": "object",
                    "properties": {"sketch": sketch, "profiles": profiles, "face": absent, "point": absent, "tip": absent},
                    "required": ["sketch"],
                    "additionalProperties": false
                },
                {
                    "description": "One flat loop of a 3D sketch, as `sketch.inspect` lists them under `profiles_3d`: the loop's own curves in its own plane, with the loops inside it as holes. A section on a sketch with no profile in its own plane and one flat 3D loop takes that loop without this. Not with connectors, end angles or an apex.",
                    "type": "object",
                    "properties": {
                        "sketch": sketch,
                        "profiles_3d": {"type": "array", "items": {"type": "integer", "minimum": 0}, "minItems": 1},
                        "profiles": {"anyOf": [{"type": "null"}, {"type": "array", "maxItems": 0}]},
                        "face": absent, "point": absent, "tip": absent
                    },
                    "required": ["sketch", "profiles_3d"],
                    "additionalProperties": false
                },
                {
                    "description": "A point of a sketch. The default pointed tip makes an apex. A tangent tip makes a dome and takes no rails.",
                    "type": "object",
                    "properties": {
                        "sketch": sketch, "point": {"type": "string"}, "face": absent,
                        "tip": {"type": ["string", "null"], "pattern": "^([pP][oO][iI][nN][tT][eE][dD]|[tT][aA][nN][gG][eE][nN][tT])$"}
                    },
                    "required": ["sketch", "point"],
                    "additionalProperties": false
                },
                {
                    "description": "A point in mm on a planar face. The section follows the face. Name the body if several meet there.",
                    "type": "object",
                    "properties": {"face": face, "body": {"type": ["string", "null"]}, "sketch": absent, "tip": absent},
                    "required": ["face"],
                    "additionalProperties": false
                }
            ]
        }
    })
}

/// A centerline has only one sketch. Unlike guide rails, it cannot name a second sketch
/// on an individual curve.
fn loft_centerline<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    let v = Value::deserialize(d)?;
    if v.is_null() {
        return Ok(None);
    }
    let Some(line) = v.as_object() else {
        return Err(D::Error::custom(whole("`centerline` must be one chain of curves: {sketch, curves: [ids]}")));
    };
    let edges = crate::cmd::centerline_of_edges(&v).map_err(|why| D::Error::custom(whole(why)))?;
    if !edges && line.get("sketch").is_none_or(Value::is_null) {
        return Err(D::Error::custom(whole("the centerline needs the `sketch` its curves are in")));
    }
    if line.get("sketch").is_some_and(|v| !v.is_null()) && crate::cmd::sketch_key(line.get("sketch")).is_none() {
        return Err(D::Error::custom(whole("`centerline.sketch` must be a sketch id or name")));
    }
    if !edges {
        crate::cmd::loft_centerline_curves("solid.loft", &v).map_err(|e| D::Error::custom(whole(message(e))))?;
    }
    if let Some(key) = line.keys().find(|k| !matches!(k.as_str(), "sketch" | "curves")) {
        let key = truncate(key, 64);
        return Err(D::Error::custom(whole(format!("unknown key `{key}` in `centerline`"))));
    }
    Ok(Some(v))
}

fn loft_centerline_schema(generator: &mut SchemaGenerator) -> Schema {
    let sketch = generator.subschema_for::<SketchRef>();
    let edge = super::types::rail_edge_schema();
    json_schema!({
        "description": "One chain of lines and tangent arcs meeting the section planes in order. The sections stay square to the chain. Its curves are all of one sketch, or all edges of a body, which come into a new 3D sketch as linked curves and need no `sketch`. Omit for rails, an apex or sections with holes.",
        "type": ["object", "null"],
        "properties": {
            "sketch": {"anyOf": [sketch, {"type": "null"}]},
            "curves": {"anyOf": [{"type": "string"}, {"type": "array", "items": {"anyOf": [{"type": "string"}, edge]}, "minItems": 1, "maxItems": 1000}]}
        },
        "required": ["curves"],
        "additionalProperties": false
    })
}

/// Build a solid through sketch profiles or planar faces in order. A sketch point can close
/// an end. The solid can be a new body or can join, cut or intersect existing bodies.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = sections_required)]
pub struct SolidLoftParams {
    // As in Surface Loft, a missing list goes to the handler for its own message.
    #[serde(default, deserialize_with = "solid_loft_sections", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "solid_loft_sections_schema")]
    pub sections: Option<Value>,
    /// Use the exact picked regions, as the dialog does. By default an index or point can
    /// take the whole drawn profile when reference geometry splits it into regions.
    #[serde(default)]
    pub exact_regions: Option<bool>,
    /// For placed bodies, the body whose placement a face point uses when its section names
    /// none. By default the frame mapping uses the body at the point.
    #[serde(default)]
    pub body: Option<String>,
    /// Another spelling for the placement hint `body`. Ignored when `body` is present.
    #[serde(default)]
    pub face_body: Option<String>,
    /// One to sixteen guide rails meeting each outline in order. Omit for a centerline.
    #[serde(default)]
    pub rails: Option<LoftRails>,
    /// How one or two rails reshape a section. Defaults to scale. With three or more rails
    /// each section fits the rails independently of this setting.
    #[serde(default)]
    pub rail_fit: Option<RailFitParam>,
    #[serde(default, deserialize_with = "loft_centerline", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "loft_centerline_schema")]
    pub centerline: Option<Value>,
    /// Pair points along the walls. Omit for sections with holes, an apex or a centerline.
    #[serde(default, deserialize_with = "loft_connectors", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "loft_connectors_schema")]
    pub connectors: Option<Value>,
    /// Set how the loft leaves each end. Omit for rails, an apex or a centerline.
    #[serde(default, deserialize_with = "loft_leave", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "loft_leave_schema")]
    pub leave: Option<Value>,
    /// Start each full circle where it was drawn from, so circles drawn from different angles
    /// twist the walls. By default a circle on a parallel plane starts in line with the one before.
    #[serde(default)]
    pub keep_circle_starts: Option<bool>,
    /// How the loft meets the straight extrusion of each end section. The default g0 meets it,
    /// g1 matches the tangent plane, g2 also the curvature and g3 also its rate of change.
    /// Use g0 with rails, an apex, a centerline, connectors or a change to an end's angle or strength.
    #[serde(default, deserialize_with = "loft_continuity", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "loft_continuity_schema")]
    pub continuity: Option<Value>,
    /// How the loft combines with bodies. Defaults to a new body.
    #[serde(default)]
    pub operation: Option<OperationParam>,
    /// True puts the loft in a new component, as `operation: new_component` does.
    /// False in `timeline.redefine` takes the loft out of the component it started.
    #[serde(default)]
    pub new_component: Option<bool>,
    /// The new component's name. By default the next available Component1, Component2, …
    #[serde(default)]
    pub component_name: Option<String>,
    /// Bodies to join, cut or intersect. These override `participants`. Without either, a join
    /// uses the first body a section lies on or the visible bodies in the active component.
    #[serde(default)]
    pub targets: Option<NameList>,
    /// With no targets, use every body the loft touches at each rebuild, hidden or visible.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub all_bodies_touched: Option<bool>,
    /// Whether a join keeps pieces that share no face separate (the default) or in one body.
    #[serde(default)]
    pub touching: Option<TouchingParam>,
    /// For a cut, keep the material removed from each body as a new body. Defaults to false.
    #[serde(default)]
    pub keep_removed: Option<bool>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// What `surface_patch` says about itself, for the readers the contract shares with it.
const PATCH: &str = "surface.patch";

/// The continuity word a patch takes: g0 … g4, what `Construction::Patch` builds.
fn patch_word() -> Value {
    json!({"type": "string", "pattern": "^\\s*[gG][0-4]\\s*$"})
}

/// The words a patch's `continuity` may be, as the handler spells them out when it is neither.
fn patch_continuity_words() -> String {
    let levels = solidcraft_kernel::continuity_levels(Construction::Patch);
    solidcraft_kernel::Continuity::words(levels.lowest, levels.highest)
}

/// One `{edge, g}` list of a patch's `continuity`, read as `patch_continuity` reads it, with its
/// messages.
fn patch_continuity_edges(list: &Value) -> Result<(), String> {
    let list = list.as_array().ok_or_else(|| whole("`continuity` edges must be a list of {edge: [x,y,z], g}"))?;
    if list.len() > MAX_PICKS {
        return Err(whole("`continuity` lists at most 10000 edges"));
    }
    for e in list {
        if e.get("edge").and_then(params::vec3).is_none() {
            return Err(whole("a `continuity` entry's `edge` must be a point [x,y,z]"));
        }
        if super::surface_mirror::mirror(e, "g", "a `continuity` entry").map_err(whole)? {
            continue;
        }
        params::continuity(PATCH, e.get("g"), "a patch's continuity", Construction::Patch).map_err(|e| whole(message(e)))?;
    }
    Ok(())
}

/// A patch's `continuity`: one word for every edge, a list of `{edge, g}` for some edges (the
/// rest g0), or `{all, edges}`. Read as `patch_continuity` reads it, with its messages; kept as
/// given, for the handler. That a word only applies to a patch on a loop of edges is the
/// handler's to check.
fn patch_continuity<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    let v = Value::deserialize(d)?;
    let word = |g: Option<&Value>| {
        params::continuity(PATCH, g, "a patch's continuity", Construction::Patch).map_err(|e| D::Error::custom(whole(message(e))))
    };
    match &v {
        Value::String(_) => {
            word(Some(&v))?;
        }
        Value::Array(_) => patch_continuity_edges(&v).map_err(D::Error::custom)?,
        Value::Object(fields) => {
            if let Some(all) = fields.get("all") {
                word(Some(all))?;
            }
            if let Some(edges) = fields.get("edges") {
                patch_continuity_edges(edges).map_err(D::Error::custom)?;
            }
        }
        _ => {
            return Err(D::Error::custom(whole(format!("`continuity` must be {}, or a list of {{edge, g}}", patch_continuity_words()))));
        }
    }
    Ok(Some(v))
}

fn patch_continuity_schema(generator: &mut SchemaGenerator) -> Schema {
    let word = patch_word();
    let entry = json!({
        "type": "object",
        "properties": {
            "edge": point_schema(generator),
            "g": {"type": "string", "pattern": "^\\s*([gG][0-4]|[mM][iI][rR][rR][oO][rR])\\s*$"},
            "plane": super::surface_mirror::plane_schema(generator)
        },
        "required": ["edge", "g"],
        "additionalProperties": false
    });
    json_schema!({
        "description": "How the patch meets the faces beside the loop (a patch on a loop of edges only): one word for every edge — g0 (the default), g1 their tangent planes, g2 also their curvature, g3 also its rate of change, g4 the change of that rate —, a list of {\"edge\": a point on it, \"g\": the word} for those edges (the rest g0), where g may also be mirror (the edge lies in a mirror plane, `plane`, which the patch leaves at a right angle, so that its mirror image carries on from it smoothly), or {\"all\": the word, \"edges\": that list}.",
        "anyOf": [
            word,
            {"type": "array", "items": entry.clone(), "maxItems": MAX_PICKS},
            {"type": "object", "properties": {"all": word, "edges": {"type": "array", "items": entry, "maxItems": MAX_PICKS}}, "additionalProperties": false}
        ]
    })
}

/// A patch's `points`: at most 64 finite points, with the handler's messages. The handler reads
/// a `points` that isn't a list (or `null`) as left out; the contract refuses it.
fn patch_points<'de, D: Deserializer<'de>>(d: D) -> Result<Option<FacePoints>, D::Error> {
    let v = Value::deserialize(d)?;
    let Some(list) = v.as_array().filter(|a| a.len() <= solidcraft_geom::fill_general::MAX_FILL_POINTS) else {
        return Err(D::Error::custom(whole(format!("`points` must list at most {} points [x,y,z]", solidcraft_geom::fill_general::MAX_FILL_POINTS))));
    };
    if list.iter().all(|q| params::vec3(q).is_some_and(|q| q.is_finite())) {
        Ok(Some(FacePoints(list.clone())))
    } else {
        Err(D::Error::custom(whole("a patch point must be a finite [x,y,z]")))
    }
}

fn patch_points_schema(generator: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Points the patch passes through: at most 64 (a patch on a loop of edges only).",
        "type": "array",
        "items": point_schema(generator),
        "maxItems": solidcraft_geom::fill_general::MAX_FILL_POINTS
    })
}

/// A patch's `crown`: a number between -0.9 and 3, with the handler's message; `null` is refused
/// as the handler refuses it.
fn patch_crown<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    match Value::deserialize(d)? {
        v if v.as_f64().is_some_and(|x| (MIN_CROWN..=MAX_CROWN).contains(&x)) => Ok(v.as_f64()),
        _ => Err(D::Error::custom(whole("`crown` must be a number between -0.9 and 3"))),
    }
}

fn patch_crown_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "How much fuller a fitted patch's middle is made, -0.9 flattest to 3 fullest (a patch on a loop of edges only). The bump vanishes on the loop. Default: 0.",
        "type": "number",
        "minimum": MIN_CROWN,
        "maximum": MAX_CROWN
    })
}

/// A patch's `edges`: points on closed loops of a body's edges, at most 10 000, with the
/// handler's message for too many. The handler refuses an item that isn't a point and reads an
/// `edges` that isn't a list as left out; the contract refuses both (`null` reads as left out,
/// as the handler reads it).
fn patch_edges<'de, D: Deserializer<'de>>(d: D) -> Result<Option<FacePoints>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::Array(list) if list.len() > MAX_PICKS => Err(D::Error::custom(whole("too many edges"))),
        Value::Array(list) if list.iter().all(|p| params::vec3(p).is_some()) => Ok(Some(FacePoints(list))),
        _ => Err(D::Error::custom("must list points [x, y, z] on a closed loop of a body's edges")),
    }
}

fn patch_edges_schema(generator: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Points on a closed loop of a body's edges: one face on them, planar when the loop is, else a smooth B-spline surface. Points on several loops apart from each other make a patch, and a body, for each. Up to 10 000. With `edges`, `sketch`, `profiles` and `profiles_3d` do nothing.",
        "anyOf": [
            {"type": "array", "items": point_schema(generator), "maxItems": MAX_PICKS},
            {"type": "null"}
        ]
    })
}

/// A patch's `profiles_3d`: 1 to 128 indices of the sketch's closed 3D loops, as listed by
/// `sketch.inspect`, read as `profiles_3d_param` reads it, with its messages.
fn patch_profiles_3d<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    let v = Value::deserialize(d)?;
    let Some(list) = v.as_array() else {
        return Err(D::Error::custom(whole("`profiles_3d` must be a list of indices")));
    };
    if list.is_empty() || list.len() > 128 {
        return Err(D::Error::custom(whole("`profiles_3d` needs 1 to 128 indices")));
    }
    for i in list {
        let n = i.as_u64().ok_or_else(|| D::Error::custom(whole("`profiles_3d` indices must be whole numbers")))?;
        usize::try_from(n).map_err(|_| D::Error::custom(whole(format!("there is no profile {n}"))))?;
    }
    Ok(Some(v))
}

fn patch_profiles_3d_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "Indices of the sketch's closed 3D-sketch loops to patch, as `sketch.inspect` lists them under `profiles_3d`: a planar loop in its own plane, one that lies in no plane (`planar: false`) with one smooth B-spline face on its curves. 1 to 128. Without `profiles`, the sketch's own-plane profiles stay untouched.",
        "type": "array",
        "items": {"type": "integer", "minimum": 0},
        "minItems": 1,
        "maxItems": 128
    })
}

/// A planar face on a sketch's regions or on its planar 3D-sketch loops, or one face on a closed
/// loop of a body's edges. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct PatchParams {
    /// The sketch to patch, by id or name. Default: the active sketch, else the last sketch.
    /// Ignored when `edges` is given.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "IdOrName")]
    pub sketch: Option<IdOrName>,
    /// Which of the sketch's planar regions to patch. Default: all of them — unless `profiles_3d`
    /// is given without `profiles`, which leaves the sketch's own-plane profiles untouched.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "ProfilesParam")]
    pub profiles: Option<ProfilesParam>,
    #[serde(default, deserialize_with = "patch_profiles_3d", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "patch_profiles_3d_schema")]
    pub profiles_3d: Option<Value>,
    #[serde(default, deserialize_with = "patch_edges", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "patch_edges_schema")]
    pub edges: Option<FacePoints>,
    /// The body whose edges `edges` picks. Default: the only body, else the last one.
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default, deserialize_with = "patch_continuity", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "patch_continuity_schema")]
    pub continuity: Option<Value>,
    #[serde(default, deserialize_with = "patch_points", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "patch_points_schema")]
    pub points: Option<FacePoints>,
    #[serde(default, deserialize_with = "patch_crown", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "patch_crown_schema")]
    pub crown: Option<f64>,
    #[serde(flatten, deserialize_with = "feature_common")]
    pub common: FeatureCommon,
}

/// What `surface.patch` returns: [`FeatureResult`]'s fields, plus the crown and continuity the
/// patch was built with.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PatchResult {
    #[serde(flatten)]
    pub feature: FeatureResult,
    /// How much fuller a fitted patch's middle was made (the call's `crown`, 0 by default).
    pub crown: f64,
    /// How the patch was asked to meet the faces beside its loop: `all` when it is not g0, and
    /// the edges picked with their own `g`, or in a `mirror` plane; `{}` when every edge is g0.
    #[schemars(schema_with = "patch_continuity_reply_schema")]
    pub continuity: solidcraft_doc::PatchContinuity,
    /// The corners near which the patch is only tangent (g1) although g2 or higher was asked:
    /// an edge asked only g0 curves differently there from the face beside the other edge. Left
    /// out when there are none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tangent_corners: Option<usize>,
}

fn patch_continuity_reply_schema(generator: &mut SchemaGenerator) -> Schema {
    let entry = json!({
        "type": "object",
        "properties": {
            "edge": point_schema(generator),
            "g": patch_word(),
            "mirror": {"description": "The edge lies in a mirror plane: the plane picked, or {} where it is the one the edge lies in.", "type": "object"}
        },
        "required": ["edge", "g"]
    });
    json_schema!({
        "description": "How the patch was asked to meet the faces beside its loop: `all` when it is not g0, and the edges picked with their own `g`, or in a `mirror` plane; `{}` when every edge is g0.",
        "type": "object",
        "properties": {"all": patch_word(), "edges": {"type": "array", "items": entry}}
    })
}
