//! Contracts for local converter discovery and opening.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ConvertersParams {}
#[derive(Debug, Serialize, JsonSchema)]
pub struct ConvertersResult {
    pub converters: Vec<crate::converters::Converter>,
}
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct OpenConverterParams {
    pub path: String,
    pub converter: String,
}
#[derive(Debug, Serialize, JsonSchema)]
pub struct OpenConverterResult {
    pub opened: bool,
    pub warnings: Vec<String>,
    pub losses: Vec<String>,
    pub partial: bool,
}
