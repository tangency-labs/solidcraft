use crate::{Effect, Intent, Node};
use schemars::{Schema, schema_for};

pub fn node_schema() -> Schema {
    schema_for!(Node)
}

/// Schema for the versioned payload in a manipulation canvas's data field.
pub fn manipulation_schema() -> Schema {
    schema_for!(crate::manipulation::ManipulationSet)
}

/// Payload of Act::Canvas targeting a manipulation set.
pub fn manipulation_edit_schema() -> Schema {
    schema_for!(crate::manipulation::Edit)
}

pub fn intent_schema() -> Schema {
    schema_for!(Intent)
}

pub fn effect_schema() -> Schema {
    schema_for!(Effect)
}
