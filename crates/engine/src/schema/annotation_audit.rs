//! An independent checklist and a first set of observations for one model annotation plane.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AuditParams {
    pub catalog: Catalog,
    pub report: Report,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    pub scope: Scope,
    /// The entire expected set, including rules with no implementation.
    pub obligations: Vec<Obligation>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub scope: Scope,
    pub checks: Vec<Check>,
}

/// Both producers identify the same document revision, checklist version and model plane.
#[derive(Debug, Eq, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Scope {
    /// Caller-assigned document and revision identifier.
    pub document: String,
    pub plane: u64,
    pub edition: Edition,
    pub catalog_version: String,
}

/// Exactly the editions supported by the model's GD&T settings.
#[derive(Debug, Eq, PartialEq, Deserialize, Serialize, JsonSchema)]
pub enum Edition {
    #[serde(rename = "iso1101_2017_iso5459_2024")]
    Iso,
    #[serde(rename = "asme_y14_5_2018")]
    Asme,
}

#[derive(Debug, Clone, Eq, PartialEq, Ord, PartialOrd, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Target {
    Dimension(String),
    Datum(u64),
    Frame(u64),
}

#[derive(Debug, Clone, Eq, PartialEq, Ord, PartialOrd, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Key {
    pub rule: String,
    pub target: Target,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    NormativeRequirement,
    ExchangeRecommendation,
    InternalAdvice,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Applicability {
    Applicable,
    Uncertain(String),
    NotApplicable(String),
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Review {
    pub implementation: String,
    pub positive_test: String,
    pub negative_test: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Waiver {
    pub accepted_by: String,
    pub reason: String,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Obligation {
    pub key: Key,
    pub source: Source,
    /// Reference or rationale supplied by the catalog author.
    pub basis: String,
    pub applicability: Applicability,
    /// Additional model references needed for this check, on the same plane.
    #[serde(default)]
    pub dependencies: Vec<Target>,
    pub review: Option<Review>,
    pub waiver: Option<Waiver>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Passed,
    Finding,
    MissingGeometry,
    Uncertain,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub key: Key,
    pub implementation: String,
    pub outcome: Outcome,
    /// Observation, finding or reason the checker could not decide.
    pub evidence: String,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Assessment {
    MissingCheck,
    UnknownApplicability,
    MissingGeometry,
    Inconclusive,
    Passed,
    Finding,
    NotApplicable,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct Row {
    pub obligation: Obligation,
    pub check: Option<Check>,
    pub assessment: Assessment,
    /// Whether the supplied test references cover the reported implementation version.
    pub review_matches: bool,
    /// Model targets that could not be resolved now.
    pub unavailable: Vec<Target>,
}

#[derive(Debug, Serialize, JsonSchema)]
pub struct AuditResult {
    pub scope: Scope,
    pub component: u64,
    pub explicit_standard: bool,
    pub declared: usize,
    pub applicable: usize,
    pub evaluated: usize,
    pub violations: usize,
    pub missing_checks: usize,
    pub rows: Vec<Row>,
    pub unmapped: Vec<Check>,
}
