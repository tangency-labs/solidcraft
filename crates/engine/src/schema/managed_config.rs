//! Contracts for managed configuration signing.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeygenParams {
    pub out: String,
}
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SignParams {
    pub key: String,
    pub document: String,
}
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VerifyParams {
    pub public_key: String,
    pub document: String,
}
#[derive(Debug, Serialize, JsonSchema)]
pub struct ConfigReply {
    pub path: String,
    pub public_key: Option<String>,
}
