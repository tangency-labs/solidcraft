use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Deserialize, JsonSchema)]
pub struct SaveDisplayState {
    pub name: Option<String>,
}

#[derive(Deserialize, JsonSchema)]
pub struct DisplayStateName {
    pub name: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct RenameDisplayState {
    pub name: String,
    pub to: String,
}

#[derive(Deserialize, JsonSchema)]
pub struct ListDisplayStates {}

#[derive(Serialize, JsonSchema)]
pub struct DisplayStateResult {
    pub name: String,
}

#[derive(Serialize, JsonSchema)]
pub struct DisplayStatesResult {
    pub names: Vec<String>,
}
