use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::NodeId;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Priority {
    Essential,
    Primary,
    Secondary,
    Overflow,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Emphasis {
    Normal,
    Accent,
    Danger,
}

/// A named colour token resolved by the host theme.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct AccentRamp(pub String);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct Tint(pub AccentRamp);

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Density {
    Compact,
    Regular,
    Comfortable,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Corner {
    TopLeading,
    TopTrailing,
    BottomLeading,
    BottomTrailing,
    TopCentre,
    BottomCentre,
    Centre,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Anchor {
    Screen,
    Viewport(Corner),
    World,
    Entity(NodeId),
    Hand,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Flow {
    Stack,
    Inline,
}

/// Whether a host should offer continuous input such as dragging.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct Continuous(pub bool);

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Hints {
    pub priority: Option<Priority>,
    pub emphasis: Option<Emphasis>,
    pub tint: Option<Tint>,
    pub density: Option<Density>,
    pub anchor: Option<Anchor>,
    pub flow: Option<Flow>,
    pub continuous: Option<Continuous>,
    /// The current selection supplies this action's inputs. A presenter may mark it without
    /// moving or hiding actions. This is independent of pressed/checked state and never grants
    /// activation permission. `None` means the node does not describe selection applicability.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection_applicable: Option<bool>,
}
