use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Availability, IconRef, NodeId, Text};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ActionRef {
    Command { id: String, params: Option<serde_json::Value> },
    Ui(UiAction),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum UiAction {
    /// Toggle the checked state of the addressed control.
    Toggle,
    /// Apply the addressed preset to module-owned UI state.
    ApplyPreset,
    ViewNavigation(NavigationAction),
    OpenMenu {
        target: NodeId,
    },
    OpenPanel {
        panel: String,
    },
    StartRename {
        node: NodeId,
    },
    ShowHelp {
        topic: String,
    },
    Dismiss {
        node: NodeId,
    },
    RespondToNotice {
        notice: NodeId,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Action {
    pub label: Text,
    pub icon: Option<IconRef>,
    pub action: ActionRef,
    pub availability: Availability,
    pub checked: Option<bool>,
    pub pressed: bool,
    #[serde(default)]
    pub busy: bool,
    pub help: Option<Text>,
    pub shortcut: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum NavigationAction {
    LookAtSelection,
    SetProjection { perspective: bool },
    StandardView { view: String },
    SavedView { name: String },
    SaveView,
    ToggleLineWidth,
    SheetActualSize,
    SheetFit,
    ResetBar,
    RemoveSlot { slot: NodeId },
}
