use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::Text;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Availability {
    Enabled,
    Disabled(Text),
    Hidden,
}
