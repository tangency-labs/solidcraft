//! Contract and reply of `sketch.helix` (`cmd/sketch_helix.rs`): a helix wound on a cylindrical or
//! conical face, added to the active sketch as a linked 3D curve.
//!
//! Whether the face exists and is round, and whether the asked helix fits it, are the handler's
//! (and the design's) to check.

use schemars::{JsonSchema, Schema};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::motion::require;
use super::sketch_project::LinkMade;
use super::types::Point3;

fn some<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

/// What the helix is given besides where it starts and ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HelixInputParam {
    /// The turns (`turns`): the helix runs the face's height, or to the end point; the pitch follows.
    Turns,
    /// The pitch (`pitch`): the helix runs the face's height, or to the end point; the turns follow.
    Pitch,
    /// Both (`turns` and `pitch`): the height is their product. The end must be an angle.
    TurnsAndPitch,
}

/// Which way the helix winds, seen from its start looking along the face's axis toward its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HelixDirectionParam {
    /// Clockwise: a right-hand helix.
    Clockwise,
    /// Counter-clockwise: a left-hand helix.
    Counterclockwise,
}

/// Where the helix starts or ends: exactly one of `angle` and `point`.
#[derive(Clone, Debug, PartialEq, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct HelixEndParam {
    /// An angle in degrees about the face's axis, from the world axis X, Y or Z least aligned
    /// with it. A start at an angle is on the face's end along the axis; an end at an angle is
    /// where the turns or the pitch put it.
    #[serde(default)]
    pub angle: Option<f64>,
    /// A point [x, y, z] in mm on the face: its angle about the axis and its height along it.
    #[serde(default)]
    pub point: Option<Point3>,
}

/// Add a helix wound on a cylindrical or conical face to the active sketch, as a linked 3D curve
/// that follows the face. It starts at an angle or a point and ends at an angle or a point; it is
/// given its turns, its pitch or both; it winds clockwise or counter-clockwise. The turns are a
/// target: the helix makes the nearest number of turns that ends at the end angle (the reply
/// gives the turns and pitch made). One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = required)]
pub struct HelixParams {
    /// A point [x, y, z] in mm on the face: it picks the face (the body's face nearest it), which
    /// must be a cylinder or a cone.
    #[serde(default, deserialize_with = "some", skip_serializing_if = "Option::is_none")]
    pub face: Option<Point3>,
    /// The face's body, by name. Default: the body nearest the `face` point.
    #[serde(default)]
    pub body: Option<String>,
    /// Which of `turns` and `pitch` are given. Default: turns.
    #[serde(default)]
    pub input: Option<HelixInputParam>,
    /// The turns (more than 0, at most 124), with input turns or turns_and_pitch.
    #[serde(default)]
    pub turns: Option<f64>,
    /// The pitch in mm per turn (more than 0), with input pitch or turns_and_pitch.
    #[serde(default)]
    pub pitch: Option<f64>,
    /// Where the helix starts. Default: angle 0.
    #[serde(default)]
    pub start: Option<HelixEndParam>,
    /// Where the helix ends. Default: angle 0.
    #[serde(default)]
    pub end: Option<HelixEndParam>,
    /// Which way it winds. Default: clockwise.
    #[serde(default)]
    pub direction: Option<HelixDirectionParam>,
    /// The id of a helix's link in the active sketch: change that helix to these values (one undo
    /// step; the link and its 3D curve keep their ids) instead of adding one.
    #[serde(default)]
    pub link: Option<String>,
}

fn required(schema: &mut Schema) {
    require(schema, "face");
    if let Some(props) = schema.get_mut("properties").and_then(Value::as_object_mut) {
        for key in ["turns", "pitch"] {
            if let Some(p) = props.get_mut(key).and_then(Value::as_object_mut) {
                p.insert("exclusiveMinimum".into(), Value::from(0.0));
            }
        }
        // The most turns a helix curve has (`solidcraft_kernel::HELIX_CURVE_MAX_TURNS`); the handler refuses more.
        if let Some(p) = props.get_mut("turns").and_then(Value::as_object_mut) {
            p.insert("maximum".into(), Value::from(124.0));
        }
    }
}

/// What `sketch.helix` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct HelixResult {
    #[serde(flatten)]
    pub made: LinkMade,
    /// The turns the helix makes.
    pub turns: f64,
    /// The pitch it makes, in mm per turn.
    pub pitch: f64,
    /// Its rise along the face's axis, in mm.
    pub height: f64,
    /// Where it starts, [x, y, z] in mm.
    pub start: [f64; 3],
    /// Where it ends, [x, y, z] in mm.
    pub end: [f64; 3],
    /// What the command added to the sketch, as every sketch command reports it (the engine adds
    /// it): `{points, curves, constraints, dimensions}`, and `wires` when there are any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<Value>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
