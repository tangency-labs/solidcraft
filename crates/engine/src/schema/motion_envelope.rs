//! Contracts for building and saving the swept space of a linear slider.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::TypedContract;

pub const PREVIEW: TypedContract<MotionEnvelopeInput> = TypedContract::new();
pub const SAVE: TypedContract<SaveMotionEnvelopeInput> = TypedContract::new();
pub const NAMED: TypedContract<NamedMotionEnvelopeInput> = TypedContract::new();
pub const LIST: TypedContract<MotionEnvelopeListInput> = TypedContract::new();

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MotionEnvelopeInput {
    /// The moving body's placed name.
    pub body: String,
    /// A slider joint to a fixed base, by name or encoded id.
    pub joint: String,
    /// Start position in millimetres. Defaults to the joint's enabled minimum.
    pub from: Option<f64>,
    /// End position in millimetres. Defaults to the joint's enabled maximum.
    pub to: Option<f64>,
    /// Placed names of fixed bodies to check against the swept space.
    #[serde(default)]
    pub against: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SaveMotionEnvelopeInput {
    /// Name of the analysis to save. An analysis with the same name is replaced.
    pub name: String,
    /// The moving body's placed name.
    pub body: String,
    /// A slider joint to a fixed base, by name or encoded id.
    pub joint: String,
    /// Start position in millimetres. Defaults to the joint's enabled minimum.
    pub from: Option<f64>,
    /// End position in millimetres. Defaults to the joint's enabled maximum.
    pub to: Option<f64>,
    /// Placed names of fixed bodies to check against the swept space.
    #[serde(default)]
    pub against: Vec<String>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NamedMotionEnvelopeInput {
    pub name: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MotionEnvelopeListInput {}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct MotionEnvelopeResult {
    /// Present when the analysis is saved or read back by name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub body: String,
    pub joint: String,
    pub from: f64,
    pub to: f64,
    pub volume_mm3: f64,
    pub mesh: MotionEnvelopeMesh,
    pub interferences: Vec<MotionEnvelopeInterference>,
}

/// Display tessellation of the swept solid, in world coordinates.
#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct MotionEnvelopeMesh {
    pub vertices: Vec<[f64; 3]>,
    pub triangles: Vec<[u32; 3]>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct MotionEnvelopeInterference {
    pub body: String,
    pub status: MotionEnvelopeInterferenceStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MotionEnvelopeInterferenceStatus {
    Intersects,
    Clear,
    Unchecked,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct MotionEnvelopeList {
    pub envelopes: Vec<MotionEnvelopeSummary>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
pub struct MotionEnvelopeSummary {
    pub name: String,
    pub body: String,
    /// The encoded id of the joint, including when it is missing.
    pub joint: String,
    pub from: f64,
    pub to: f64,
    pub against: Vec<String>,
    /// At least one saved body reference could not be resolved in the current model.
    #[serde(default)]
    pub has_missing_bodies: bool,
}
