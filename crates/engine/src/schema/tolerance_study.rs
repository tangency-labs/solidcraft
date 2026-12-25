//! Contract and reply types for `tolerance.study.evaluate` in `cmd/tolerance_study.rs` (#36586).

use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use solidcraft_doc::ids::ObjectId;

use super::drawing_view::DrawnJointResult;
use super::tolerance_stack::DrawingDimensionReference;
use super::tolerance_study_saved::StudyRowNamed;

/// One dimension of a part, with its limits.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyVariableInput {
    /// A permanent id: 1 to 64 letters, digits, `_` or `-`, unique in the study. Default: one made from
    /// the name when the study is saved.
    #[serde(default)]
    pub id: Option<String>,
    /// Unique name, by which equations and the reply refer to this variable (at most 200 characters).
    pub name: String,
    /// Nominal size in mm. Give exactly one of `nominal`, `expression` and `drawing_dimension`.
    #[serde(default)]
    pub nominal: Option<f64>,
    /// The nominal size as a length with its unit, a design parameter or a formula: `30 mm`, `span`,
    /// `span / 2 + 1 mm`. Parameters are read each time.
    #[serde(default)]
    pub expression: Option<String>,
    /// A drawing dimension whose current measurement is the nominal size, never its overridden text.
    #[serde(default)]
    pub drawing_dimension: Option<DrawingDimensionReference>,
    /// Symmetric tolerance `±t` in mm (non-negative). Cannot be combined with `plus` or `minus`.
    #[serde(default)]
    #[schemars(range(min = 0.0))]
    pub tolerance: Option<f64>,
    /// Upper deviation in mm, with its sign. Default: 0. Must not be below `minus`.
    #[serde(default)]
    pub plus: Option<f64>,
    /// Lower deviation in mm, with its sign (`-0.05`). Default: 0.
    #[serde(default)]
    pub minus: Option<f64>,
}

/// One term of a linear equation.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyTermInput {
    /// The name or id of one of the study's variables.
    pub variable: String,
    /// The factor the variable is taken with. Default: 1. Use -1 for a dimension that closes the
    /// gap. Must be finite and non-zero.
    #[serde(default)]
    pub coefficient: Option<f64>,
}

/// How variables make up a closing dimension.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum StudyEquationInput {
    /// The sum of the terms, each a variable times its coefficient.
    Linear {
        /// 1 to 256 terms. A variable named twice is one dimension: its coefficients add up.
        terms: Vec<StudyTermInput>,
    },
}

/// The values a closing dimension may take. Give `min`, `max` or both; reaching a limit meets it.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyRequirement {
    /// Smallest allowed value in mm. Default: no lower limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    /// Largest allowed value in mm. Default: no upper limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
}

/// A dimension that results from others, such as a gap.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyClosingInput {
    /// A permanent id, as a variable's. Default: one made from the name when the study is saved.
    #[serde(default)]
    pub id: Option<String>,
    /// Unique name of this closing dimension (at most 200 characters).
    pub name: String,
    /// How it is made up of the variables.
    pub equation: StudyEquationInput,
    /// What it must keep to. Default: nothing; it is then evaluated and not checked.
    #[serde(default)]
    pub requirement: Option<StudyRequirement>,
}

/// `tolerance.study.evaluate`: nominal value and worst case of closing dimensions, checked against
/// both limits of their requirements. Give a saved `study`, or `variables` and `closing_dimensions`.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ToleranceStudyParams {
    /// A saved study, by id (a number) or name.
    #[serde(default)]
    #[schemars(schema_with = "study_schema")]
    pub study: Option<Value>,
    /// 1 to 256 input dimensions.
    #[serde(default)]
    pub variables: Option<Vec<StudyVariableInput>>,
    /// 1 to 64 dimensions to evaluate.
    #[serde(default)]
    pub closing_dimensions: Option<Vec<StudyClosingInput>>,
    /// A case of the saved `study`, by id or name. Default: the study itself, with the design as it is.
    #[serde(default)]
    pub case: Option<String>,
}

/// A saved study as parameters name it.
pub(super) fn study_schema(_: &mut SchemaGenerator) -> Schema {
    schemars::json_schema!({"description": "A saved study, by id (a number) or name.", "type": ["number", "string"]})
}

/// One of a dimension's two limits.
#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyVariableLimit {
    /// Nominal plus `minus`.
    Lower,
    /// Nominal plus `plus`.
    Upper,
}

/// A limit of a requirement.
#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyRequirementLimit {
    /// The requirement's `min`.
    Min,
    /// The requirement's `max`.
    Max,
}

/// What one variable adds to a closing dimension.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyContribution {
    /// The variable's name.
    pub variable: String,
    /// How far the closing dimension moves for each mm of the variable.
    pub sensitivity: f64,
    /// How far the variable moves it from nominal to its minimum, in mm.
    pub to_min: f64,
    /// How far the variable moves it from nominal to its maximum, in mm.
    pub to_max: f64,
}

/// One variable behind a violated limit.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyCause {
    /// The variable's name.
    pub variable: String,
    /// Which of its own limits the variable is at in this worst case.
    pub at: StudyVariableLimit,
    /// The variable's size there, in mm.
    pub size: f64,
    /// How far it moves the closing dimension from nominal, in mm, with its sign.
    pub shift: f64,
}

/// A limit of the requirement that the worst case passes.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyViolation {
    /// Which limit.
    pub limit: StudyRequirementLimit,
    /// The limit's value in mm.
    pub required: f64,
    /// The worst value on that side in mm.
    pub actual: f64,
    /// How far `actual` is past `required`, in mm, above 0.
    pub by: f64,
    /// Whether the nominal value is past the limit too, so that tighter tolerances alone cannot
    /// meet it.
    pub nominal_outside: bool,
    /// The variables whose tolerance moves the closing dimension towards this limit, the largest
    /// move first. Empty when only the nominal value is wrong.
    pub causes: Vec<StudyCause>,
}

/// One evaluated closing dimension.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyClosingReport {
    /// Its name.
    pub name: String,
    /// Its value in mm with every variable at nominal.
    pub nominal: f64,
    /// Its smallest value in mm with every variable within its limits.
    pub min: f64,
    /// Its largest value in mm with every variable within its limits.
    pub max: f64,
    /// The requirement it was checked against. Absent when the request gave none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requirement: Option<StudyRequirement>,
    /// Whether the worst case keeps to the requirement. Absent without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub satisfied: Option<bool>,
    /// The violated limits, `min` before `max`.
    pub violations: Vec<StudyViolation>,
    /// What each variable of the equation adds, in the equation's order.
    pub contributions: Vec<StudyContribution>,
}

/// A variable with the values it was evaluated with.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct StudyInputUsed {
    /// Its id. Absent when the request held the study and gave none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The variable's name.
    pub variable: String,
    /// Its nominal size in mm, as its source gives it now.
    pub nominal: f64,
    /// Upper deviation in mm, with its sign.
    pub plus: f64,
    /// Lower deviation in mm, with its sign.
    pub minus: f64,
    /// The expression it was read from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expression: Option<String>,
    /// The drawing dimension it was read from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drawing_dimension: Option<DrawingDimensionReference>,
}

/// A row of the design's configuration table.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct StudyConfiguration {
    /// The row's id.
    pub id: u64,
    /// The row's name.
    pub name: String,
}

/// How a study was evaluated.
#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyMethod {
    /// Every variable free between its limits.
    WorstCase,
}

/// `tolerance.study.evaluate`'s reply.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToleranceStudyReply {
    /// The saved study's id. Absent when the request held the study.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<u64>")]
    pub study: Option<ObjectId>,
    /// The saved study's name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The case. Absent for the study itself.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub case: Option<StudyRowNamed>,
    /// The joints the case's pose sets, at the values they took, in degrees and mm. A value past a
    /// joint's limit is read at the limit. Absent when the parts are where the design places them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub joints: Option<Vec<DrawnJointResult>>,
    /// The features that fail in the case's configuration and not in the design, each as `name: error`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
    /// The configuration of the design it was read in. Absent when the design matches no row of its
    /// configuration table.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub configuration: Option<StudyConfiguration>,
    /// How it was evaluated.
    pub method: StudyMethod,
    /// The version of the calculation: another one may give other numbers for the same inputs.
    pub calculation_version: u32,
    /// SHA-256 of the calculation's version and method, the sizes, limits, equations and requirements
    /// it used, with their ids. Equal: a repeated evaluation would give the same result.
    pub input_checksum: String,
    /// The variables with the values used, in their order.
    pub inputs: Vec<StudyInputUsed>,
    /// Whether every requirement of the request is met. True when there is none.
    pub satisfied: bool,
    /// The closing dimensions in the request's order.
    pub closing_dimensions: Vec<StudyClosingReport>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
