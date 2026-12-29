//! Contract and reply of `sketch.wrap_to_face` (`cmd/sketch_wrap.rs`): the flat curves of a sketch
//! wrapped at their true size round a cylindrical or conical face, or a spline face that unrolls, as
//! linked 3D curves of the active sketch.
//!
//! Whether the sketch, its curves and the face exist, whether the face unrolls, and whether the curves stay
//! on it and clear of a cone's tip are the handler's (and the design's) to check.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::check::whole;
use super::motion::require;
use super::sketch_project::LinkMade;
use super::types::{Point2, Point3, SketchRef};
use crate::cmd::{RefForm, ref_form};

fn some<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

/// The handler's message for `anchor`.
pub(crate) const ANCHOR_MESSAGE: &str = "`anchor` must be {vertex: [x,y,z]}, {edge: [x,y,z]}, {sketch, point} or a point [x,y,z] on one of these";

/// `sketch.wrap_to_face`'s `anchor`: a corner, an edge or a sketch point, or a point on one.
#[derive(Clone, Debug, PartialEq)]
pub struct WrapAnchor(pub Value);

impl<'de> Deserialize<'de> for WrapAnchor {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        let point = crate::params::vec3(&v).is_some();
        match ref_form(&v) {
            _ if point => Ok(WrapAnchor(v)),
            Ok(RefForm::Vertex { .. } | RefForm::Edge { .. } | RefForm::Sketch { point: Some(_), .. }) => Ok(WrapAnchor(v)),
            _ => Err(D::Error::custom(whole(ANCHOR_MESSAGE))),
        }
    }
}

impl JsonSchema for WrapAnchor {
    fn schema_name() -> Cow<'static, str> {
        "WrapAnchor".into()
    }
    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let point = generator.subschema_for::<Point3>();
        json_schema!({
            "description": "Where the sketch lies: {vertex: [x, y, z], body?} (at that corner), {edge: [x, y, z], body?} (an edge that runs round the face gives how far along it, one that runs along the face how far round; the sketch's own position gives the rest; on a spline face only an edge along it says a place), {sketch: id or name, point: id} (at a point of another sketch, earlier in the timeline than the active one), or a bare point [x, y, z] in mm on one of these: a corner is taken first, then a sketch point, then an edge. A point that meets none of them, such as a spot on a face, is refused.",
            "anyOf": [
                {"type": "object", "properties": {"vertex": point, "body": {"type": "string", "description": "The body the corner belongs to. Default: the face's body where it has one there, else the nearest."}}, "required": ["vertex"]},
                {"type": "object", "properties": {"edge": point, "body": {"type": "string", "description": "The body the edge belongs to. Default: the face's body where it has one there, else the nearest."}}, "required": ["edge"]},
                {"type": "object", "properties": {"sketch": {"type": ["string", "integer"]}, "point": {"type": "string"}}, "required": ["sketch", "point"]},
                point
            ]
        })
    }
}

/// Wrap the flat curves of a sketch round a cylindrical or conical face, or a spline face with straight
/// lines along it such as the side of an extruded curve, at their true size, as if the sketch were printed on
/// paper and the paper laid on the face: lengths and angles along the face are those drawn. A face that is
/// curved both ways stretches when it is laid flat, and is refused. The curves are added to the active sketch as linked 3D curves, one for each chain
/// of curves that meet, and follow the sketch and the face. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = required)]
pub struct WrapParams {
    /// The flat sketch to wrap, by id or name: an earlier one than the active sketch.
    #[serde(default, deserialize_with = "some", skip_serializing_if = "Option::is_none")]
    pub source: Option<SketchRef>,
    /// The ids of its curves to wrap; one listed twice is wrapped once. Default: every curve that is not construction, text included,
    /// and those drawn later.
    #[serde(default)]
    pub curves: Option<Vec<String>>,
    /// A point [x, y, z] in mm on the face: it picks the face (the body's face nearest it), which
    /// must be a cylinder, a cone or a spline that unrolls. The wrap keeps the face by name, not by this point.
    #[serde(default, deserialize_with = "some", skip_serializing_if = "Option::is_none")]
    pub face: Option<Point3>,
    /// The face's body, by name. Default: the body nearest the `face` point.
    #[serde(default)]
    pub body: Option<String>,
    /// What places the sketch's `from` point on the face, kept by name so it follows the model.
    /// Default: the sketch lies on the side it faces, level with its origin. A spline face has no such side:
    /// there it is needed.
    #[serde(default)]
    pub anchor: Option<WrapAnchor>,
    /// The point [x, y] in mm of the wrapped sketch that lies at the anchor. Default: its origin.
    #[serde(default)]
    pub from: Option<Point2>,
    /// The turn of the sketch's X axis from the way round the face, in degrees, counter-clockwise as
    /// the sketch is read. Default 0: the sketch's Y runs along the face, up where it can.
    #[serde(default)]
    pub angle: Option<f64>,
    /// Turn the sketch over, to read right from behind the face. Default false: it reads right
    /// from the face's outside (from within, in a hole).
    #[serde(default)]
    pub flip: Option<bool>,
    /// The id of a wrapped sketch's link in the active sketch: change it to these values (one undo
    /// step; the link and its 3D curves keep their ids) instead of adding one.
    #[serde(default)]
    pub link: Option<String>,
}

fn required(schema: &mut Schema) {
    require(schema, "source");
    require(schema, "face");
    if let Some(curves) = schema.get_mut("properties").and_then(|p| p.get_mut("curves")).and_then(Value::as_object_mut) {
        curves.insert("minItems".into(), Value::from(1));
    }
}

/// What `sketch.wrap_to_face` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WrapResult {
    #[serde(flatten)]
    pub made: LinkMade,
    /// How far round the face the curves reach together, in turns. Left out for a spline face that doesn't
    /// close on itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turns: Option<f64>,
    /// At most how far a curve lies from the exact wrap of the drawn one, in mm.
    pub bound: f64,
    /// Whether the curves run past the face's edges; they go on along the same surface.
    pub past_face: bool,
    /// The curves of the sketch that were not wrapped: construction and 3D curves.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_out: Vec<String>,
    /// What to know of the curves: that they reach a whole turn or more, and can lie over each other.
    /// The sketch says it again whenever it is rebuilt.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// What the command added to the sketch, as every sketch command reports it (the engine adds
    /// it): `{points, curves, constraints, dimensions}`, and `wires` when there are any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<Value>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
