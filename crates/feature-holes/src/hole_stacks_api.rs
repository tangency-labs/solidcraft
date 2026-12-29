//! Hole stacks: the places a rivet, bolt or pin can pass through two or more touching bodies,
//! read from their records' exact faces. The options and the answer are plain data
//! (`crate::hole_stacks_data`); the refusal is [`HoleStacksRefused`].

pub use crate::hole_stacks_data::{Options, Stacks};

/// A hole-stack query refused, in the refusal's words: more holes than one call answers, a body
/// of too many faces, or too many nearly coaxial holes to compare.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct HoleStacksRefused(pub String);
