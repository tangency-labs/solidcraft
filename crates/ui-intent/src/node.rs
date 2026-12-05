use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Action, CanvasKind, Collection, Hints, IconRef, MoveRules, NodeId, Text, ValueNode};

pub const NODE_KIND_COUNT: usize = 18;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum GroupPurpose {
    Section,
    Steps,
    Tabs,
    Disclosure,
    Toolbar,
    Inline,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum TextRole {
    Heading,
    Body,
    Note,
    Hint,
    Caption,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ActionSetPurpose {
    Plain,
    Split { default: NodeId },
    Gallery,
    Exit,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Severity {
    Info,
    Warning,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Lifetime {
    Persistent,
    Timed { ms: u64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum AttentionKind {
    Pulse,
    Reveal,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub id: NodeId,
    pub kind: NodeKind,
    #[serde(default)]
    pub hints: Hints,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum NodeKind {
    Group { purpose: GroupPurpose, label: Option<Text>, children: Vec<Node> },
    FocusScope { children: Vec<Node> },
    Modal { title: Text, children: Vec<Node> },
    Text { role: TextRole, text: Text },
    Readout { label: Text, value: Text },
    Action(Action),
    ActionSet { purpose: ActionSetPurpose, label: Option<Text>, children: Vec<Node>, reorder: Option<MoveRules> },
    Menu { label: Text, icon: Option<IconRef>, children: Vec<Node> },
    Separator,
    Value(ValueNode),
    Collection(Collection),
    Feed { entries: Vec<Node> },
    Notice { severity: Severity, text: Text, actions: Vec<Node>, lifetime: Lifetime },
    StatusItem { label: Text, value: Text, severity: Severity },
    Progress { label: Text, fraction: Option<f32> },
    Attention { target: NodeId, kind: AttentionKind },
    Deferred { key: String, placeholder: Option<Text> },
    Canvas { kind: CanvasKind, data: serde_json::Value, fallback: Box<Node> },
}
