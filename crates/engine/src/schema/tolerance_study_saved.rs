//! Contract and reply types of the commands that save tolerance studies with the design (#36587):
//! `tolerance.study.create`, `edit`, `list`, `inspect` and `remove`. Their rows are
//! `tolerance.study.evaluate`'s ([`super::tolerance_study`]).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use solidcraft_doc::ids::ObjectId;

use super::tolerance_stack::DrawingDimensionReference;
use super::tolerance_study::{StudyClosingInput, StudyEquationInput, StudyRequirement, StudyVariableInput, study_schema};
use super::types::present;

/// Save a tolerance study with the design: `variables` and `closing_dimensions`, or `copy_of`. One
/// undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ToleranceStudyCreateParams {
    /// Unique name (at most 200 characters). Default: "Tolerance Study" and the first number no
    /// study's name has, or the copied study's name with a number.
    #[serde(default)]
    pub name: Option<String>,
    /// 1 to 256 input dimensions. Every source must give a length now, and every variable needs its
    /// `tolerance`, or `plus` and `minus`: 0 for a size that does not vary.
    #[serde(default)]
    pub variables: Option<Vec<StudyVariableInput>>,
    /// 1 to 64 dimensions that result from them.
    #[serde(default)]
    pub closing_dimensions: Option<Vec<StudyClosingInput>>,
    /// A saved study to copy. The copy has an id of its own; its rows keep theirs.
    #[serde(default)]
    #[schemars(schema_with = "study_schema")]
    pub copy_of: Option<Value>,
}

/// What to set of a variable; what is left out stays.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct StudyVariableSet {
    /// A new name; its id stays.
    pub name: Option<String>,
    /// A nominal size in mm. Give at most one of `nominal`, `expression` and `drawing_dimension`.
    pub nominal: Option<f64>,
    /// A length with its unit, a parameter or a formula.
    pub expression: Option<String>,
    /// A drawing dimension to read.
    pub drawing_dimension: Option<DrawingDimensionReference>,
    /// Symmetric tolerance `±t` in mm (non-negative).
    #[schemars(range(min = 0.0))]
    pub tolerance: Option<f64>,
    /// Upper deviation in mm, with its sign.
    pub plus: Option<f64>,
    /// Lower deviation in mm, with its sign.
    pub minus: Option<f64>,
}

/// What to set of a closing dimension; what is left out stays.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct StudyClosingSet {
    /// A new name; its id stays.
    pub name: Option<String>,
    /// A new equation.
    pub equation: Option<StudyEquationInput>,
    /// A new requirement; null removes it.
    #[serde(deserialize_with = "present")]
    pub requirement: Option<Option<StudyRequirement>>,
}

/// One change of a study. Rows are named by id or name.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum StudyChange {
    /// Give the study another name.
    Rename { name: String },
    /// Add a variable at place `at` (from 0; default: last).
    AddVariable {
        variable: StudyVariableInput,
        #[serde(default)]
        at: Option<usize>,
    },
    /// Change a variable.
    EditVariable { variable: String, set: StudyVariableSet },
    /// Remove a variable that no equation names.
    RemoveVariable { variable: String },
    /// Add a closing dimension at place `at` (from 0; default: last).
    AddClosingDimension {
        closing_dimension: StudyClosingInput,
        #[serde(default)]
        at: Option<usize>,
    },
    /// Change a closing dimension.
    EditClosingDimension { closing_dimension: String, set: StudyClosingSet },
    /// Remove a closing dimension.
    RemoveClosingDimension { closing_dimension: String },
    /// Move a row to place `to` (from 0) of its list.
    Move { row: String, to: usize },
}

/// Change a saved study: every change in order, or none if one is refused. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ToleranceStudyEditParams {
    /// The study.
    #[schemars(schema_with = "study_schema")]
    pub study: Value,
    /// 1 to 1000 changes. The study has to be complete after the last one, not after each.
    pub changes: Vec<StudyChange>,
}

/// `tolerance.study.list` takes no parameters.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ToleranceStudyListParams {}

/// One saved study.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ToleranceStudyKeyParams {
    /// The study.
    #[schemars(schema_with = "study_schema")]
    pub study: Value,
}

/// A row's id and name.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyRowNamed {
    pub id: String,
    pub name: String,
}

/// A study that was saved, with the ids of its rows.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToleranceStudyCreated {
    /// Its id.
    #[schemars(with = "u64")]
    pub study: ObjectId,
    pub name: String,
    pub variables: Vec<StudyRowNamed>,
    pub closing_dimensions: Vec<StudyRowNamed>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A study that was changed.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToleranceStudyEdited {
    /// Its id.
    #[schemars(with = "u64")]
    pub study: ObjectId,
    pub name: String,
    /// The ids of the rows that were added, changed, moved or removed, each once, in the changes' order.
    pub changed: Vec<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A study that was removed.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToleranceStudyRemoved {
    /// The id it had.
    #[schemars(with = "u64")]
    pub study: ObjectId,
    pub name: String,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// `tolerance.study.list`'s reply.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToleranceStudyListed {
    /// In the order they were made.
    pub studies: Vec<ToleranceStudySummary>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// A saved study in a list.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToleranceStudySummary {
    /// Its id.
    #[schemars(with = "u64")]
    pub study: ObjectId,
    pub name: String,
    /// How many variables it has.
    pub variables: usize,
    /// How many closing dimensions it has.
    pub closing_dimensions: usize,
    /// How many of its variables are `lost`, as `tolerance.study.inspect` shows them.
    pub lost_rows: usize,
}

/// How a variable's nominal size stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyLinkState {
    /// A typed value.
    Fixed,
    /// Read from the design now.
    Linked,
    /// The design no longer has the parameter, the drawing dimension or the geometry it measured.
    Lost,
    /// The feature it measures is suppressed.
    Suppressed,
    /// The dimension's reference fits several places of the model.
    Ambiguous,
    /// The dimension was found again, and not on an exact reference.
    Inexact,
    /// The dimension's view shows another configuration or position than the study is read in.
    OtherState,
    /// The source exists and gives no length now, such as a parameter with an error.
    Unreadable,
}

/// A saved variable: what it is set to, and how its source stands.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyVariableShown {
    /// Its id.
    pub id: String,
    pub name: String,
    /// Its state. `evaluate` refuses a study with a variable that is neither `fixed` nor `linked`.
    pub state: StudyLinkState,
    /// Its nominal size in mm now. Absent when the source gives none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nominal: Option<f64>,
    /// The expression it reads.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expression: Option<String>,
    /// The drawing dimension it reads.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drawing_dimension: Option<DrawingDimensionReference>,
    /// Upper deviation in mm, with its sign.
    pub plus: f64,
    /// Lower deviation in mm, with its sign.
    pub minus: f64,
    /// Why there is no value, and what to do.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// One term of a saved linear equation.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyTermShown {
    /// The variable's id.
    pub variable: String,
    pub coefficient: f64,
}

/// A saved equation, as `create` takes it.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum StudyEquationShown {
    /// The sum of the terms.
    Linear { terms: Vec<StudyTermShown> },
}

/// A saved closing dimension, as `create` takes it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyClosingShown {
    /// Its id.
    pub id: String,
    pub name: String,
    pub equation: StudyEquationShown,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requirement: Option<StudyRequirement>,
}

/// `tolerance.study.inspect`'s reply.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToleranceStudyInspected {
    /// Its id.
    #[schemars(with = "u64")]
    pub study: ObjectId,
    pub name: String,
    pub variables: Vec<StudyVariableShown>,
    pub closing_dimensions: Vec<StudyClosingShown>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
