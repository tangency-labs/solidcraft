use crate::{Effect, Intent, Node};
use schemars::{Schema, schema_for};

pub fn node_schema() -> Schema {
    schema_for!(Node)
}

pub fn intent_schema() -> Schema {
    schema_for!(Intent)
}

pub fn effect_schema() -> Schema {
    schema_for!(Effect)
}
