//! Search a STEP import's drawn annotations without adding them to the design.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct ReviewParams {
    /// Import feature returned by file.insert_step. STEP ids are local to that file.
    pub feature: u64,
    /// Top-level callouts or standalone occurrences. Omit for all in this file.
    pub items: Option<Vec<u64>>,
    /// Substring of the original text, name or kind hint. Ignores case.
    pub search: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct ReviewResult {
    pub feature: u64,
    pub readings: Vec<Reading>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Reading {
    /// STEP record numbers, never ids of authored annotations or of model faces.
    pub item: u64,
    pub name: String,
    pub occurrences: Vec<u64>,
    /// Names on the drawn items. Hints only.
    pub kinds: Vec<String>,
    pub texts: Vec<SourceText>,
    pub planes: Vec<u64>,
    pub faces: Vec<u64>,
    pub semantic: Vec<u64>,
    pub missing: Vec<u64>,
    pub state: ReviewState,
    pub reasons: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReviewState {
    /// Linked to existing data, even if SolidCraft did not import the requirement.
    Linked,
    /// Missing or ambiguous evidence.
    Unknown,
    /// Check the text, target and units before entering any values.
    Check,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct SourceText {
    /// The callout or occurrence that owns this text.
    pub owner: u64,
    pub record: u64,
    /// Literal placement in the STEP file, when supplied.
    pub placement: Option<u64>,
    /// literal or validation
    pub source: String,
    /// Decoded STEP string, including the original separators and signs.
    pub text: String,
}
