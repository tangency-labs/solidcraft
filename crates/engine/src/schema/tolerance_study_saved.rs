//! Contract and reply types of the commands that save tolerance studies with the design (#36587):
//! `tolerance.study.create`, `edit`, `list`, `inspect` and `remove`. Their rows are
//! `tolerance.study.evaluate`'s ([`super::tolerance_study`]).

use schemars::generate::SchemaSettings;
use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use solidcraft_doc::ids::ObjectId;

use super::drawing_view::{ConfigurationParam, PoseParam};
use super::tolerance_study::{
    StudyDefinition, StudyEquationInput, StudyLimitsInput, StudyMeasureInput, StudyNominalInput, StudyReading, StudyRequirementInput,
    StudyVariableInput, optional_study_schema, study_id_schema, study_schema,
};
use super::types::present;

/// Save a tolerance study with the design: a `definition`, or `copy_of`. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToleranceStudyCreateParams {
    /// The study, as `tolerance.study.evaluate` takes it. It must be possible to evaluate it now. Its
    /// name is unique in the design; default: "Tolerance Study" and the first number no study has.
    #[serde(default)]
    pub definition: Option<StudyDefinition>,
    /// With a `definition`: up to 64 cases, each with what differs from the study.
    #[serde(default)]
    pub cases: Option<Vec<StudyCaseInput>>,
    /// A saved study to copy. The copy has an id of its own; its rows keep theirs.
    #[serde(default)]
    #[schemars(schema_with = "optional_study_schema")]
    pub copy_of: Option<Value>,
    /// The copy's name. Default: the copied study's with a number.
    #[serde(default)]
    pub name: Option<String>,
}

/// What a case has instead of a variable's own values. Give a nominal size, limits or both.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyCaseChangeInput {
    /// The variable's id.
    pub variable: String,
    /// Another nominal size.
    #[serde(default)]
    pub nominal: Option<StudyNominalInput>,
    /// Other limits.
    #[serde(default)]
    pub limits: Option<StudyLimitsInput>,
}

/// A case: the study in another state of the design, with other values, or both. What it does not
/// give follows the study.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyCaseInput {
    /// Unique id in the study's cases (at most 200 characters).
    pub id: String,
    /// Unique name (at most 200 characters). Default: the id.
    #[serde(default)]
    pub name: Option<String>,
    /// A row of the design's configuration table. Default: the design's values as they are.
    #[serde(default)]
    pub configuration: Option<ConfigurationParam>,
    /// The position of the joints, as `drawing.view.edit` takes one. Default: as the design places
    /// its parts.
    #[serde(default)]
    pub pose: Option<PoseParam>,
    /// The variables with other values, each at most once.
    #[serde(default)]
    pub changes: Vec<StudyCaseChangeInput>,
}

/// What to set of a case; what is left out stays.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct StudyCaseSet {
    /// A new name; its id stays.
    pub name: Option<String>,
    /// A row of the configuration table, or `"active"` for the design's values as they are.
    pub configuration: Option<ConfigurationParam>,
    /// A position of the joints, or `"designed"`.
    pub pose: Option<PoseParam>,
    /// Every changed variable of the case; `[]` has them all follow the study.
    pub changes: Option<Vec<StudyCaseChangeInput>>,
}

/// What to set of a variable; what is left out stays.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct StudyVariableSet {
    /// A new name; its id stays.
    pub name: Option<String>,
    /// Another nominal size.
    pub nominal: Option<StudyNominalInput>,
    /// Other limits.
    pub limits: Option<StudyLimitsInput>,
}

/// What to set of a measure; what is left out stays.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct StudyMeasureSet {
    /// A new name; its id stays.
    pub name: Option<String>,
    /// Another equation.
    pub equation: Option<StudyEquationInput>,
    /// Another requirement; null removes it.
    #[serde(deserialize_with = "present")]
    pub requirement: Option<Option<StudyRequirementInput>>,
    /// Another label; null removes it.
    #[serde(deserialize_with = "present")]
    pub reading: Option<Option<StudyReading>>,
}

/// One change of a study. Rows are named by id.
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
    /// Move a variable to place `to` (from 0).
    MoveVariable { variable: String, to: usize },
    /// Remove a variable. After the last change no equation and no case may name it.
    RemoveVariable { variable: String },
    /// Add a measure at place `at` (from 0; default: last).
    AddMeasure {
        measure: StudyMeasureInput,
        #[serde(default)]
        at: Option<usize>,
    },
    /// Change a measure.
    EditMeasure { measure: String, set: StudyMeasureSet },
    /// Move a measure to place `to` (from 0).
    MoveMeasure { measure: String, to: usize },
    /// Remove a measure.
    RemoveMeasure { measure: String },
    /// Add a case at place `at` (from 0; default: last).
    AddCase {
        case: StudyCaseInput,
        #[serde(default)]
        at: Option<usize>,
    },
    /// Change a case.
    EditCase { case: String, set: StudyCaseSet },
    /// Move a case to place `to` (from 0).
    MoveCase { case: String, to: usize },
    /// Remove a case.
    RemoveCase { case: String },
}

/// Change a saved study: every change in order, or none if one is refused. One undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToleranceStudyEditParams {
    /// The study.
    #[schemars(schema_with = "study_schema")]
    pub study: Value,
    /// 1 to 1000 changes. The study has to be complete after the last one, not after each.
    pub changes: Vec<StudyChange>,
}

/// One saved study, or one of its cases.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToleranceStudyInspectParams {
    /// The study.
    #[schemars(schema_with = "study_schema")]
    pub study: Value,
    /// The id of a case: the rows are then shown with its values, read in its state of the design.
    #[serde(default)]
    pub case: Option<String>,
}

/// `tolerance.study.list` takes no parameters.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToleranceStudyListParams {}

/// One saved study.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToleranceStudyKeyParams {
    /// The study.
    #[schemars(schema_with = "study_schema")]
    pub study: Value,
}

/// A study that was saved or removed.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToleranceStudyNamed {
    /// Its id.
    #[schemars(schema_with = "study_id_schema")]
    pub study: ObjectId,
    pub name: String,
    /// The ids of its variables.
    pub variables: Vec<String>,
    /// The ids of its measures.
    pub measures: Vec<String>,
    /// The ids of its cases.
    pub cases: Vec<String>,
}

/// A study that was changed.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToleranceStudyEdited {
    /// Its id.
    #[schemars(schema_with = "study_id_schema")]
    pub study: ObjectId,
    pub name: String,
    /// The ids of the rows that were added, changed, moved or removed, each once, in the changes' order.
    pub changed: Vec<String>,
}

/// `tolerance.study.list`'s reply.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToleranceStudyListed {
    /// In the order they were made.
    pub studies: Vec<ToleranceStudySummary>,
}

/// A saved study in a list.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToleranceStudySummary {
    /// Its id.
    #[schemars(schema_with = "study_id_schema")]
    pub study: ObjectId,
    pub name: String,
    /// How many variables it has.
    pub variables: usize,
    /// How many measures it has.
    pub measures: usize,
    /// How many of its variables and measures are `lost`, as `tolerance.study.inspect` shows them.
    pub lost_rows: usize,
    /// How many cases it has.
    pub cases: usize,
    /// How many of its cases name a configuration, joint, motion study or source that is gone.
    pub lost_cases: usize,
    /// How many of its cases read drawing dimensions of their own in another configuration or position.
    /// Whether these are lost shows only there: `tolerance.study.inspect` looks.
    pub unchecked_cases: usize,
}

/// How a row's sources stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyLinkState {
    /// Typed values only.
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
    /// The dimension's view keeps a configuration, position or exploded view of its own, and the study is
    /// read in the design's.
    OtherState,
    /// The source exists and gives no length now, such as a parameter with an error.
    Unreadable,
}

/// How the sources of a variable or a measure stand.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyRowState {
    /// The row's id.
    pub id: String,
    /// Its state. `evaluate` refuses a study with a row that is neither `fixed` nor `linked`.
    pub state: StudyLinkState,
    /// A variable's nominal size in mm now. Absent when its source gives none, and for a measure.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub nominal: Option<f64>,
    /// Why there is no value, and what to do.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// A saved case.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyCaseShown {
    /// Its id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// `linked` when the design has all it names, `lost` when something is gone, `unreadable` when the
    /// design cannot be put in this case. `evaluate` refuses the case unless it is `linked`.
    pub state: StudyLinkState,
    /// The id of its row of the configuration table.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub configuration: Option<u64>,
    /// Its position as saved: `{"joints": [...]}` in radians and mm, or `{"study": {"id", "step"}}`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pose: Option<Value>,
    /// The variables with other values, as `create` takes them.
    #[schemars(schema_with = "as_given::<Vec<StudyCaseChangeInput>>")]
    pub changes: Value,
    /// What is lost, and what to do.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// The schema of a part of a reply that is in the form a command takes: what `T` may leave out, the
/// reply leaves out too. The schema of a reply would ask for every field.
fn as_given<T: JsonSchema>(_: &mut SchemaGenerator) -> Schema {
    let inline = SchemaSettings::draft2020_12().with(|settings| settings.inline_subschemas = true);
    let mut schema = inline.into_generator().into_root_schema_for::<T>();
    schema.remove("$schema");
    schema
}

/// `tolerance.study.inspect`'s reply.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToleranceStudyInspected {
    /// Its id.
    #[schemars(schema_with = "study_id_schema")]
    pub study: ObjectId,
    /// The study as `tolerance.study.create` takes it.
    #[schemars(schema_with = "as_given::<StudyDefinition>")]
    pub definition: Value,
    /// How each variable stands, in the definition's order; with the case's values if one is asked for.
    pub variables: Vec<StudyRowState>,
    /// How each measure's own expressions stand, in the definition's order.
    pub measures: Vec<StudyRowState>,
    /// Its cases, in their order.
    pub cases: Vec<StudyCaseShown>,
}
