//! Contract and reply types for `tolerance.study.evaluate` in `cmd/tolerance_study.rs` (#36586).

use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use solidcraft_doc::ids::ObjectId;

use super::drawing_view::{ConfigurationParam, DrawnJointResult, PoseParam};
use super::tolerance_stack::DrawingDimensionReference;

/// One dimension of a part, with its limits.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyVariableInput {
    /// Unique name, by which equations and the reply refer to this variable (at most 200 characters).
    pub name: String,
    /// Nominal size in mm. Give exactly one of `nominal`, `parameter` and `drawing_dimension`.
    #[serde(default)]
    pub nominal: Option<f64>,
    /// Name of a design length parameter that is the nominal size, read each time.
    #[serde(default)]
    pub parameter: Option<String>,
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
    /// The name of one of the study's variables.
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
    /// Up to 32 other states of the design to check the variables in. Not with `study`, which has its own.
    #[serde(default)]
    pub cases: Option<Vec<StudyCaseInput>>,
}

/// A state of the design to check a study in, besides the design as it is. Give `configuration`,
/// `pose` or both. The design itself never changes.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyCaseInput {
    /// Unique name of this case (at most 200 characters).
    pub name: String,
    /// A row of the design's configuration table. Default: the design's values as they are.
    #[serde(default)]
    pub configuration: Option<ConfigurationParam>,
    /// The position of the joints, as `drawing.view.edit` takes one. Default: as the design places
    /// its parts.
    #[serde(default)]
    pub pose: Option<PoseParam>,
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

/// The value a linked variable had in this evaluation.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyLinkedValue {
    /// The variable's name.
    pub variable: String,
    /// Its nominal size in mm, as its source gives it now.
    pub nominal: f64,
    /// The design parameter it was read from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parameter: Option<String>,
    /// The drawing dimension it was read from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drawing_dimension: Option<DrawingDimensionReference>,
}

/// The row of the configuration table a case is in.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyCaseConfiguration {
    /// The row's id.
    pub id: u64,
    /// The row's name.
    pub name: String,
}

/// A study checked in one of its cases.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyCaseReport {
    /// The case's name.
    pub name: String,
    /// Its configuration. Absent when the case keeps the design's values.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub configuration: Option<StudyCaseConfiguration>,
    /// The joints its pose sets, at the values they take once driven, in degrees and mm. A value past
    /// a joint's limit is checked at the limit. Absent when the case keeps the design's placement.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub joints: Option<Vec<DrawnJointResult>>,
    /// The features that fail in its configuration and not in the design, each as `name: error`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
    /// Whether every requirement is met in this case.
    pub satisfied: bool,
    /// The values read from parameters and drawing dimensions in this case.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub linked_values: Vec<StudyLinkedValue>,
    /// The closing dimensions in this case.
    pub closing_dimensions: Vec<StudyClosingReport>,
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
    /// The values read from parameters and drawing dimensions, in the variables' order. Absent
    /// when every variable is a number.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub linked_values: Vec<StudyLinkedValue>,
    /// Whether every requirement is met, in every case too. True when there is none.
    pub satisfied: bool,
    /// The closing dimensions in the request's order, with the design as it is.
    pub closing_dimensions: Vec<StudyClosingReport>,
    /// The same study in each of its cases, in their order. Absent when it has none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cases: Vec<StudyCaseReport>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
