use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Availability, IconRef, Node, NodeId, Text};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum CollectionShape {
    List,
    Tree,
    Table,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Column {
    pub id: String,
    pub label: Text,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Row {
    pub id: NodeId,
    pub depth: u16,
    pub label: Text,
    pub icon: Option<IconRef>,
    pub expanded: Option<bool>,
    pub selected: bool,
    pub cells: Vec<Text>,
    pub badges: Vec<Node>,
    /// Activate a row action by addressing its own immediate child id.
    #[serde(default)]
    pub actions: Vec<Node>,
    pub availability: Availability,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RowWindow {
    pub start: u32,
    pub rows: Vec<Row>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct DragPayloadKind(pub String);

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveRules {
    pub within: bool,
    pub into: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Collection {
    pub shape: CollectionShape,
    pub columns: Vec<Column>,
    pub total_rows: u32,
    pub window: RowWindow,
    /// Actions on the module's current selection, addressed by immediate child ids of the collection.
    pub selection_actions: Vec<Node>,
    pub reorder: Option<MoveRules>,
    pub drag: Option<DragPayloadKind>,
}
