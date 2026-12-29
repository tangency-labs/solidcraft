//! Contract and reply of `sketch.flatten_surface` (`cmd/sketch_flatten.rs`): a face laid flat into
//! the active sketch.
//!
//! Whether the face exists and lies flat without stretch is the handler's (and the design's) to
//! check.

use schemars::{JsonSchema, Schema};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::motion::require;
use super::sketch_project::LinkMade;
use super::types::{Direction3, Point3};

fn some<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

/// Lay a face flat into the active sketch, as linked curves that follow the face, without stretch: a
/// flat, cylindrical or conical face, or another face that is straight one way (an extruded curve).
/// Lengths, angles and areas are the face's own. A full round of a cylinder or a cone is cut open at
/// its seam; a face that curves both ways is refused, or with `stretch`
/// laid flat with the least stretch. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields, transform = face_required)]
pub struct FlattenSurfaceParams {
    /// A point [x, y, z] in mm on the face: it picks the face (the body's face nearest it), and its
    /// image is the point of the sketch plane nearest it.
    #[serde(default, deserialize_with = "some", skip_serializing_if = "Option::is_none")]
    pub face: Option<Point3>,
    /// The face's body, by name. Default: the body nearest the `face` point.
    #[serde(default)]
    pub body: Option<String>,
    /// A direction along the face at the point, which becomes the sketch's x direction: a vector
    /// [x, y, z] of any length. Default: the sketch's own x direction stays where it is.
    #[serde(default)]
    pub direction: Option<Direction3>,
    /// True lays the face as seen from inside the body, false as seen from outside. Default: false.
    #[serde(default)]
    pub inside: Option<bool>,
    /// True lays a face that curves both ways, which has no flat of its own size, flat with as little
    /// stretch as it takes, spread evenly; false refuses it. A face that lies flat as it is does so
    /// either way. Default: false.
    #[serde(default)]
    pub stretch: Option<bool>,
}

fn face_required(schema: &mut Schema) {
    require(schema, "face");
}

/// How much a face was stretched to lie flat, as ratios of flat to face: 1.02 is 2 % more in the flat.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FaceStretch {
    /// The least ratio of lengths anywhere on the face.
    pub least: f64,
    /// The largest ratio of lengths.
    pub most: f64,
    /// The ratio of the whole areas.
    pub area: f64,
}

/// What `sketch.flatten_surface` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct FlattenSurfaceResult {
    #[serde(flatten)]
    pub made: LinkMade,
    /// The stretch the flat took; left out for a face that lies flat as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stretch: Option<FaceStretch>,
    /// What the command added to the sketch, as every sketch command reports it (the engine adds
    /// it): `{points, curves, constraints, dimensions}`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<Value>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
