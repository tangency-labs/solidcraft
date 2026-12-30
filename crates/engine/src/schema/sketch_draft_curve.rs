//! Contract and reply of `sketch.draft_curve` (`cmd/sketch_draft_curve.rs`): the curves along which
//! faces have a draft angle to a pull direction.
//!
//! Whether the faces exist and reach the angle are the handler's (and the design's) to check.

use schemars::{JsonSchema, Schema};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::motion::require;
use super::sketch_project::LinkMade;
use super::surface::FacePoints;
use super::types::AxisDir;

/// The most faces one curve is taken from.
pub(crate) const MAX_FACES: usize = 10_000;

fn some<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

/// Add the curves along which faces of one body have a draft angle to a pull direction to the active
/// sketch, as linked 3D curves that follow the body: the border Draft Analysis shows for the same
/// direction and angle. At 0 degrees they are where the faces turn from opening along the pull to
/// hanging over, so a parting line. Split Face and Trim take them like other 3D curves. One undo
/// step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = required)]
pub struct DraftCurveParams {
    /// A point [x, y, z] in mm on each face; it picks the body's face nearest it.
    #[serde(default, deserialize_with = "some", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "FacePoints")]
    pub faces: Option<FacePoints>,
    /// The faces' body, by name. Default: the body nearest the first point.
    #[serde(default)]
    pub body: Option<String>,
    /// The pull direction, not zero; its length does not count. Default: Z.
    #[serde(default)]
    pub pull: Option<AxisDir>,
    /// The draft angle in degrees, more than -90 and less than 90: 0 on a wall along the pull, more
    /// where a face looks along the pull, less where it hangs over. Default: 0.
    #[serde(default)]
    pub angle: Option<f64>,
    /// The id of a draft angle curve's link in the active sketch: change it to these values (one undo
    /// step; the link and its 3D curves keep their ids) instead of adding one.
    #[serde(default)]
    pub link: Option<String>,
}

fn required(schema: &mut Schema) {
    require(schema, "faces");
    if let Some(props) = schema.get_mut("properties").and_then(Value::as_object_mut) {
        if let Some(faces) = props.get_mut("faces").and_then(Value::as_object_mut) {
            faces.insert("minItems".into(), Value::from(1));
        }
        if let Some(angle) = props.get_mut("angle").and_then(Value::as_object_mut) {
            angle.insert("exclusiveMinimum".into(), Value::from(-90.0));
            angle.insert("exclusiveMaximum".into(), Value::from(90.0));
        }
    }
}

/// A face `sketch.draft_curve` was given that has no curve of its own.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FaceWithout {
    /// The point given for it, [x, y, z] in mm.
    pub at: [f64; 3],
    /// Its name.
    pub name: String,
}

/// What `sketch.draft_curve` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DraftCurveResult {
    #[serde(flatten)]
    pub made: LinkMade,
    /// The faces that have the angle everywhere (a flat wall, a cone), so have no single curve.
    pub everywhere: Vec<FaceWithout>,
    /// The faces that never reach the angle.
    pub nowhere: Vec<FaceWithout>,
    /// Places [x, y, z] in mm near which a curve may be missing: it could not be proved that there
    /// is none. Empty when every curve on the faces was found.
    pub unclear: Vec<[f64; 3]>,
    /// What the command added to the sketch, as every sketch command reports it (the engine adds
    /// it): `{points, curves, constraints, dimensions}`, and `wires` when there are any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<Value>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
