//! Assemble mode's commands (`assemble.begin`, `assemble.finish`).

use schemars::JsonSchema;
use serde::Serialize;

/// What `assemble.begin` and `assemble.finish` return.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ModeResult {
    /// Whether Assemble mode is open now.
    pub assembling: bool,
}
