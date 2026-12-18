use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{DragPayloadKind, NodeId, ValueData};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InstanceEpoch {
    pub module: String,
    pub instance: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Phase {
    Live,
    Commit,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum SelectMode {
    Replace,
    Toggle,
    Range,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum DropTarget {
    Before(NodeId),
    After(NodeId),
    Into(NodeId),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DragPayload {
    pub kind: DragPayloadKind,
    pub items: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum GesturePhase {
    Start,
    Update { dt_ms: u64 },
    End,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Act {
    Activate,
    Set(ValueData),
    /// A manipulation field observed at the start of this edit attempt.
    SetAt {
        revision: u64,
        value: ValueData,
    },
    Select {
        ids: Vec<NodeId>,
        mode: SelectMode,
    },
    Pick(Vec<String>),
    Move {
        items: Vec<NodeId>,
        to: DropTarget,
    },
    Drop {
        payload: DragPayload,
        to: DropTarget,
    },
    Rename(String),
    Expand(bool),
    Focus,
    Hover(bool),
    Dismiss,
    Gesture(GesturePhase),
    Canvas(serde_json::Value),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Intent {
    pub node: NodeId,
    pub instance: InstanceEpoch,
    pub act: Act,
    pub phase: Phase,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum UndoClass {
    Document,
    Ui,
    #[default]
    None,
}
