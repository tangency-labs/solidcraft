use std::collections::BTreeSet;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Act, Effect, InstanceEpoch, IntentSink, ModuleId, Node, Role};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InputSource {
    Mouse,
    Pen,
    Finger,
    Ray,
    Hands,
    Keyboard,
    Agent,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PointerPrecision {
    Fine,
    Coarse,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TextEntry {
    Cheap,
    Costly,
    None,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ActKind {
    Activate,
    Set,
    Select,
    Pick,
    Move,
    Drop,
    Rename,
    Expand,
    Focus,
    Hover,
    Dismiss,
    Gesture,
    Canvas,
}

impl Act {
    pub fn kind(&self) -> ActKind {
        match self {
            Self::Activate => ActKind::Activate,
            Self::Set(_) | Self::SetAt { .. } => ActKind::Set,
            Self::Select { .. } => ActKind::Select,
            Self::Pick(_) => ActKind::Pick,
            Self::Move { .. } => ActKind::Move,
            Self::Drop { .. } => ActKind::Drop,
            Self::Rename(_) => ActKind::Rename,
            Self::Expand(_) => ActKind::Expand,
            Self::Focus => ActKind::Focus,
            Self::Hover(_) => ActKind::Hover,
            Self::Dismiss => ActKind::Dismiss,
            Self::Gesture(_) => ActKind::Gesture,
            Self::Canvas(_) => ActKind::Canvas,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Dimensions {
    Flat,
    Spatial,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Screen {
    Phone,
    Tablet,
    Desktop,
    Room,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HostCaps {
    pub inputs: BTreeSet<InputSource>,
    pub hover: bool,
    pub pointer_precision: PointerPrecision,
    pub text_entry: TextEntry,
    pub producible: BTreeSet<ActKind>,
    pub dimensions: Dimensions,
    pub screen: Screen,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Described {
    pub module: ModuleId,
    pub role: Role,
    pub instance: InstanceEpoch,
    pub root: Node,
}

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Frame {
    pub modules: Vec<Described>,
}

pub trait Host {
    fn caps(&self) -> HostCaps;
    fn present(&mut self, frame: &Frame, sink: &IntentSink);
    fn apply_effects(&mut self, effects: &[(ModuleId, Effect)]);
}
