use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{NodeId, UndoClass};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum FocusReason {
    Auto,
    User,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Effect {
    FocusRequest { node: NodeId, reason: FocusReason },
    WakeAfter { ms: u64 },
    Close,
    OpenMenu { target: NodeId, context: serde_json::Value },
}

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Outcome {
    pub effects: Vec<Effect>,
    /// The module reports the kind of change it made while handling the intent.
    #[serde(default)]
    pub undo: UndoClass,
}
