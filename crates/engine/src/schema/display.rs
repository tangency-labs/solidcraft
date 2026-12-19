//! Contracts and result types for the commands in `cmd/display.rs`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Keep what is shown now, and how the bodies look, as a display state of the design. One undo
/// step. A state of the same name is replaced and keeps its place in the list. The camera is not
/// kept: named views do that.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct DisplaySaveParams {
    /// The state's name, at most 128 bytes once surrounding spaces are cut. Default: "Display
    /// State" and the first number no state's name has.
    #[serde(default)]
    pub name: Option<String>,
    /// Whose the new state is: `all` (every configuration's, the default) or `configuration` (the
    /// active configuration's own: it is offered and applied only while that configuration is
    /// active, and goes when the configuration is deleted). A state that exists keeps its scope
    /// when it is replaced; naming another one is refused.
    #[serde(default)]
    pub scope: Option<DisplayScopeParam>,
}

/// Whose a display state is (#5309).
#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DisplayScopeParam {
    /// Every configuration's.
    All,
    /// The active configuration's own.
    Configuration,
}

/// Move a display state between every configuration's and the active configuration's own. One
/// undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct DisplayScopeParams {
    /// The state to move, by name.
    pub state: String,
    /// `all`: every configuration offers it. `configuration`: only the active configuration does,
    /// and it goes when that configuration is deleted.
    pub scope: DisplayScopeParam,
}

/// What `display.scope` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DisplayScoped {
    /// The state moved.
    pub state: String,
    /// Whose it is now.
    pub scope: DisplayScopeParam,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// What `display.save` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DisplaySaved {
    /// The name the state was kept under.
    pub state: String,
    /// Whose the state is.
    pub scope: DisplayScopeParam,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Show what a display state shows and give the bodies the looks it kept, as one undo step
/// (what is hidden is undone like any `browser.visibility` change). Bodies the state does not
/// name are shown, and names of bodies that are gone are ignored. The camera does not move.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct DisplayApplyParams {
    /// The state to apply, by name.
    pub state: String,
}

/// What `display.apply` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DisplayApplied {
    /// The state that was applied.
    pub state: String,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Rename a display state. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct DisplayRenameParams {
    /// The state to rename, by name.
    pub state: String,
    /// The new name, 1 to 128 bytes once surrounding spaces are cut; no other state may have it.
    pub name: String,
}

/// What `display.rename` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DisplayRenamed {
    /// The state's name now.
    pub state: String,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Delete a display state. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct DisplayDeleteParams {
    /// The state to delete, by name.
    pub state: String,
}

/// What `display.delete` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DisplayDeleted {
    /// The name of the state that is gone.
    pub deleted: String,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// `display.list` takes no parameters.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct DisplayListParams {}

/// A display state, as `display.list` gives it. Only its outline is described here: the reply
/// carries the design's own [`solidcraft_doc::display_state::NamedDisplayState`] values.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DisplayStateEntry {
    /// The state's name.
    pub name: String,
    /// What is hidden or shown, as the design file's `visibility` lists.
    pub snapshot: serde_json::Value,
    /// How the bodies looked when it was saved; absent in a state that keeps no looks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearances: Option<serde_json::Value>,
}

/// What `display.list` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DisplayListResult {
    /// The design's display states of every configuration, in the order they were made.
    #[schemars(with = "Vec<DisplayStateEntry>")]
    pub states: Vec<solidcraft_doc::display_state::NamedDisplayState>,
    /// The name of the active configuration, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration: Option<String>,
    /// The active configuration's own display states, in the order they were made.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(with = "Vec<DisplayStateEntry>")]
    pub configuration_states: Vec<solidcraft_doc::display_state::NamedDisplayState>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
