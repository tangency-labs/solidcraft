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

#[cfg(test)]
mod tests {
    use super::*;

    /// A batch of renames may hand one body's old name to the next. Each saved reference moves one
    /// step along it, and a reference to an absent body must not land on the body that takes its name.
    #[test]
    fn saved_envelopes_follow_a_chained_batch_of_body_renames() {
        let body = |name: &str| MotionEnvelopeBodyRef { name: name.into(), feature: 1, path: Vec::new(), missing: false };
        let mut doc = crate::Document::default();
        doc.saved_motion_envelopes.push(SavedMotionEnvelope {
            name: "Travel".into(),
            body: body("A"),
            joint: 1,
            from: 0.0,
            to: 10.0,
            against: vec![body("B"), body("C"), body("Other")],
        });
        doc.rename_body_keys_batch(&[("B".into(), "C".into()), ("A".into(), "B".into())]);

        let saved = &doc.saved_motion_envelopes[0];
        let refs: Vec<_> = std::iter::once(&saved.body).chain(&saved.against).map(|b| (b.name.as_str(), b.missing)).collect();
        assert_eq!(refs, [("B", false), ("C", false), ("C", true), ("Other", false)]);
    }
}
