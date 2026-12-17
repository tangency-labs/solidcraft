use std::borrow::Cow;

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

impl Node {
    /// Project a snapshot before serialization so older hosts never need to
    /// decode an unknown canvas kind. Keep the fallback's own IDs and hints.
    #[must_use]
    pub fn for_manipulation_version(&self, version: Option<u16>) -> Cow<'_, Self> {
        let supported = version == Some(crate::manipulation::VERSION);
        let mut pending = vec![self];
        while let Some(node) = pending.pop() {
            if node.needs_manipulation_fallback(supported) {
                let mut projected = self.clone();
                projected.project_manipulations(supported);
                return Cow::Owned(projected);
            }
            pending.extend(node.children());
        }
        Cow::Borrowed(self)
    }

    fn needs_manipulation_fallback(&self, supported: bool) -> bool {
        let NodeKind::Canvas { kind: CanvasKind::ManipulationSet, data, .. } = &self.kind else { return false };
        !supported || data.get("version").and_then(serde_json::Value::as_u64) != Some(u64::from(crate::manipulation::VERSION))
    }

    fn project_canvas(&mut self, supported: bool) {
        while self.needs_manipulation_fallback(supported) {
            let NodeKind::Canvas { fallback, .. } = std::mem::replace(&mut self.kind, NodeKind::Separator) else { break };
            *self = *fallback;
        }
    }

    fn project_manipulations(&mut self, supported: bool) {
        let mut pending = vec![self];
        while let Some(node) = pending.pop() {
            node.project_canvas(supported);
            match &mut node.kind {
                NodeKind::Canvas { fallback, .. } => pending.push(fallback.as_mut()),
                NodeKind::Group { children, .. }
                | NodeKind::FocusScope { children }
                | NodeKind::Modal { children, .. }
                | NodeKind::Menu { children, .. } => pending.extend(children),
                NodeKind::ActionSet { purpose, children, .. } => {
                    // A split must still name an immediate child after projection.
                    if let ActionSetPurpose::Split { default } = purpose
                        && let Some(child) = children.iter_mut().find(|child| child.id == *default)
                        && child.needs_manipulation_fallback(supported)
                    {
                        child.project_canvas(supported);
                        default.clone_from(&child.id);
                    }
                    pending.extend(children);
                }
                NodeKind::Feed { entries } => pending.extend(entries),
                NodeKind::Notice { actions, .. } => pending.extend(actions),
                NodeKind::Collection(collection) => {
                    pending.extend(&mut collection.selection_actions);
                    for row in &mut collection.window.rows {
                        pending.extend(&mut row.badges);
                        pending.extend(&mut row.actions);
                    }
                }
                NodeKind::Text { .. }
                | NodeKind::Readout { .. }
                | NodeKind::Action(_)
                | NodeKind::Separator
                | NodeKind::Value(_)
                | NodeKind::StatusItem { .. }
                | NodeKind::Progress { .. }
                | NodeKind::Attention { .. }
                | NodeKind::Deferred { .. } => {}
            }
        }
    }

    /// Includes actions, badges and canvas fallbacks alongside ordinary children.
    pub(crate) fn children(&self) -> impl DoubleEndedIterator<Item = &Node> {
        let mut rows = &[][..];
        let children: &[Node] = match &self.kind {
            NodeKind::Group { children, .. }
            | NodeKind::FocusScope { children }
            | NodeKind::Modal { children, .. }
            | NodeKind::ActionSet { children, .. }
            | NodeKind::Menu { children, .. } => children,
            NodeKind::Feed { entries } => entries,
            NodeKind::Notice { actions, .. } => actions,
            NodeKind::Canvas { fallback, .. } => std::slice::from_ref(fallback.as_ref()),
            NodeKind::Collection(collection) => {
                rows = &collection.window.rows;
                &collection.selection_actions
            }
            NodeKind::Text { .. }
            | NodeKind::Readout { .. }
            | NodeKind::Action(_)
            | NodeKind::Separator
            | NodeKind::Value(_)
            | NodeKind::StatusItem { .. }
            | NodeKind::Progress { .. }
            | NodeKind::Attention { .. }
            | NodeKind::Deferred { .. } => &[],
        };
        children.iter().chain(rows.iter().rev().flat_map(|row| row.badges.iter().chain(&row.actions)))
    }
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
