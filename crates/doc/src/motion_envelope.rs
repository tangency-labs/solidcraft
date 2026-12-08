//! Saved inputs for a motion envelope analysis. The computed envelope is a view result.

use serde::{Deserialize, Serialize};

/// Most motion envelopes a design keeps.
pub const MAX_SAVED_MOTION_ENVELOPES: usize = 100;
/// Longest name a saved motion envelope may have (characters).
pub const MAX_SAVED_MOTION_ENVELOPE_NAME_CHARS: usize = 128;

/// A body in its definition and the occurrence that places it in the assembly.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MotionEnvelopeBodyRef {
    /// Body name in the definition, including the output name for a multi-body feature.
    pub name: String,
    /// Stable ID of the feature that made the body.
    pub feature: u64,
    /// Placement IDs from the root to the body. Root bodies have no placement.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub path: Vec<u64>,
    /// The name of an absent body was given to another body. It must not resolve to the replacement.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub missing: bool,
}

/// A named motion envelope analysis that can be run again on the current design.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedMotionEnvelope {
    pub name: String,
    pub body: MotionEnvelopeBodyRef,
    /// Stable ID of the joint to drive.
    pub joint: u64,
    /// Bounds of the joint range in command units (degrees or millimetres).
    pub from: f64,
    pub to: f64,
    /// Fixed bodies to check for interference with the envelope.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub against: Vec<MotionEnvelopeBodyRef>,
}

impl SavedMotionEnvelope {
    /// Whether a trimmed name has the required length.
    pub fn name_is_valid(name: &str) -> bool {
        !name.is_empty() && name.chars().count() <= MAX_SAVED_MOTION_ENVELOPE_NAME_CHARS
    }
}
