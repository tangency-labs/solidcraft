//! Contract and reply of `weld.along` (#24180 W59).
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Copy the welds that lie wholly between parts along with those parts.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct WeldAlongParams {
    /// The parts copied, each with its copy.
    pub copies: Vec<CopiedPlacement>,
}

/// One placement and its copy.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct CopiedPlacement {
    /// The placement copied, as occurrence ids from the top.
    pub from: Vec<u64>,
    /// Its copy's, the same way.
    pub to: Vec<u64>,
}

/// The welds made along with the copies.
#[derive(Debug, Default, Serialize, JsonSchema)]
pub struct WeldsAlong {
    /// Their numbers, W3, W4, etc.
    pub welds: Vec<String>,
    /// What was told while they were built, and each weld left out with why.
    pub notes: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
