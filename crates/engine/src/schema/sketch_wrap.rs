//! Contract and reply of `sketch.wrap_to_face` (`cmd/sketch_wrap.rs`): the flat curves of a sketch
//! wrapped round a cylindrical or conical face at their true size, as linked 3D curves of the
//! active sketch.
//!
//! Whether the sketch, its curves and the face exist, whether the face is round, and whether the
//! curves stay clear of a cone's tip are the handler's (and the design's) to check.

use schemars::{JsonSchema, Schema};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::motion::require;
use super::sketch_project::LinkMade;
use super::types::{Point2, Point3, SketchRef};

fn some<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

/// Wrap the flat curves of a sketch round a cylindrical or conical face at their true size, as if
/// the sketch were printed on paper and the paper laid on the face: lengths and angles along the face
/// are those drawn. The curves are added to the active sketch as linked 3D curves, one for each chain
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
    /// must be a cylinder or a cone.
    #[serde(default, deserialize_with = "some", skip_serializing_if = "Option::is_none")]
    pub face: Option<Point3>,
    /// The face's body, by name. Default: the body nearest the `face` point.
    #[serde(default)]
    pub body: Option<String>,
    /// The point [x, y, z] in mm of the face that the sketch's `from` point lies at. Default: the
    /// `face` point.
    #[serde(default)]
    pub anchor: Option<Point3>,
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
    /// How far round the face's axis the curves reach together, in turns.
    pub turns: f64,
    /// At most how far a curve lies from the exact wrap of the drawn one, in mm.
    pub bound: f64,
    /// Whether the curves run past the face's edges; they go on round the same cylinder or cone.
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
