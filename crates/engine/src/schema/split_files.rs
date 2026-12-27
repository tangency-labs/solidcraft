//! Contracts of the commands that split a Unified design into a Linked design
//! (`cmd/split_files.rs`): a component saved as a part file, and every component at the top of
//! the design split into part files.

use schemars::JsonSchema;
use serde::Deserialize;

use super::component_link::ComponentRef;

/// Move a component's history to a part file (`.scprt`) and link the component to it, as
/// `component.extract` does. One undo step; the file written stays.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct SavePartParams {
    /// The component, by id or name.
    pub component: ComponentRef,
    /// The part file to write (default: the component's name with `.scprt`, in the design's folder).
    #[serde(default)]
    pub path: Option<String>,
}

/// Every component at the top of the design that isn't linked yet to a part file of its own.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct SplitAllParams {
    /// Where the part files go (default: the design's folder).
    #[serde(default)]
    pub folder: Option<String>,
    /// Replace part files that are already there (default false: refused, nothing written).
    #[serde(default)]
    pub overwrite: Option<bool>,
}

/// A component saved as a part file.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct SplitPart {
    /// The component, by id: linked to its part file now.
    pub component: u64,
    pub name: String,
    /// The part file written.
    pub path: String,
}

/// A component that stays in the design, and why.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct KeptComponent {
    pub component: u64,
    pub name: String,
    pub why: String,
}

/// What `component.split_all` returns.
#[derive(Debug, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct SplitAllResult {
    pub parts: Vec<SplitPart>,
    pub kept: Vec<KeptComponent>,
    /// The `.scasm` file to save this design as (`file.save_as`).
    pub assembly: String,
    /// Joints to check, each after its component's name.
    pub warnings: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
