//! Assemble mode's commands (`assemble.begin`, `assemble.finish`, `assemble.cancel`).

use schemars::JsonSchema;
use serde::Serialize;

/// What `assemble.begin`, `assemble.finish` and `assemble.cancel` return.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ModeResult {
    /// Whether Assemble mode is open now.
    pub assembling: bool,
    /// How many changes were made in the mode: kept as one undo step by Finish, dropped by
    /// Cancel; 0 from Begin.
    pub steps: usize,
}
