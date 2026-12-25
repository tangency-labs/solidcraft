//! Contract and reply types of the commands that save tolerance studies with the design (#36587):
//! `tolerance.study.create`, `edit`, `list`, `inspect` and `remove`. Their rows are
//! `tolerance.study.evaluate`'s ([`super::tolerance_study`]).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use solidcraft_doc::ids::ObjectId;

use super::tolerance_stack::DrawingDimensionReference;
use super::tolerance_study::{StudyCaseInput, StudyClosingInput, StudyRequirement, StudyVariableInput, study_schema};
use super::types::present;

/// Save a tolerance study with the design. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ToleranceStudyCreateParams {
    /// Unique name (at most 200 characters). Default: "Tolerance Study" and the first number no
    /// study's name has.
    #[serde(default)]
    pub name: Option<String>,
    /// 1 to 256 input dimensions. Every parameter and drawing dimension named must give a length now.
    pub variables: Vec<StudyVariableInput>,
    /// 1 to 64 dimensions that result from them.
    pub closing_dimensions: Vec<StudyClosingInput>,
    /// Up to 32 other states of the design the study is checked in.
    #[serde(default)]
    pub cases: Option<Vec<StudyCaseInput>>,
}

/// Change a saved study. A list that is given replaces the study's whole list. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ToleranceStudyEditParams {
    /// The study.
    #[schemars(schema_with = "study_schema")]
    pub study: Value,
    /// A new name.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "String")]
    pub name: Option<String>,
    /// Every variable of the study. A source the study already reads may be lost; a new one must
    /// give a length now.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "Vec<StudyVariableInput>")]
    pub variables: Option<Vec<StudyVariableInput>>,
    /// Every closing dimension of the study.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "Vec<StudyClosingInput>")]
    pub closing_dimensions: Option<Vec<StudyClosingInput>>,
    /// Every case of the study; `[]` removes them all.
    #[serde(default, deserialize_with = "present")]
    #[schemars(with = "Vec<StudyCaseInput>")]
    pub cases: Option<Vec<StudyCaseInput>>,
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

/// The study a command made, changed or removed.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToleranceStudyNamed {
    /// Its id.
    #[schemars(with = "u64")]
    pub study: ObjectId,
    /// Its name.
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
    /// How many cases it has.
    pub cases: usize,
    /// The cases whose configuration, joints or motion study the design no longer has.
    pub lost_cases: Vec<String>,
    /// The variables whose parameter or drawing dimension the design no longer has. Lost geometry
    /// behind a dimension is found by `tolerance.study.inspect`, which measures.
    pub lost: Vec<String>,
}

/// How a variable's nominal size stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyLinkState {
    /// A number typed in.
    Fixed,
    /// Read from its source now.
    Linked,
    /// The design no longer has the source, or the geometry it measured.
    Lost,
    /// The source exists and gives no length now, such as a parameter with an error.
    Unreadable,
}

/// A saved variable: what it is set to, and how its source stands.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyVariableShown {
    pub name: String,
    /// Its state. `evaluate` refuses a study with a `lost` or `unreadable` variable.
    pub state: StudyLinkState,
    /// Its nominal size in mm now. Absent when the source gives none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nominal: Option<f64>,
    /// The design parameter it reads.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parameter: Option<String>,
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
    /// The variable's name.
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
    pub name: String,
    pub equation: StudyEquationShown,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requirement: Option<StudyRequirement>,
}

/// A saved case.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyCaseShown {
    pub name: String,
    /// `linked` when the design has all it names, else `lost`: `evaluate` then refuses the study.
    pub state: StudyLinkState,
    /// The id of its row of the configuration table.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub configuration: Option<u64>,
    /// Its position as saved: `{"joints": [...]}` in radians and mm, or `{"study": {"id", "step"}}`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pose: Option<Value>,
    /// What is lost, and what to do.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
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
    /// Its cases. Absent when it has none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cases: Vec<StudyCaseShown>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
