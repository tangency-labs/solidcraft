//! Contract and reply types for `tolerance.study.evaluate` in `cmd/tolerance_study.rs` (#36586).
//!
//! Unknown fields are refused in every parameter-check mode: a misspelt limit that is ignored would
//! pass for a met requirement.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Where a variable's nominal size comes from.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyNominalInput {
    /// A length expression: a value with its unit (`"30 mm"`), a design parameter or a formula
    /// (`"span - 2 mm"`), evaluated now. A number without a unit is in mm.
    Expression(String),
}

/// Two lengths, the lower one first.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyLimitPair {
    /// The lower one, as a length expression (`"-0.3 mm"`).
    pub lower: String,
    /// The upper one, as a length expression. Must not be below `lower`.
    pub upper: String,
}

/// What the drawing allows.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyLimitsInput {
    /// Signed deviations from the nominal size: a shaft with -0.02/-0.05 has a `lower` of `"-0.05 mm"`
    /// and an `upper` of `"-0.02 mm"`.
    Deviations(StudyLimitPair),
    /// The smallest and the largest allowed size.
    Sizes(StudyLimitPair),
    /// The size does not vary.
    Exact,
}

/// The sizes a variable can be given, each a length expression with a unit: `choices`, or a travel
/// `from` / `to` with or without `step`. `tolerance.study.solve` reads it.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyAdjustInput {
    /// 1 to 1000 single sizes, such as the shims in stock (`["0.20 mm", "0.25 mm"]`). Not together
    /// with a travel.
    #[serde(default)]
    pub choices: Option<Vec<String>>,
    /// Smallest size of the travel. Needs `to`.
    #[serde(default)]
    pub from: Option<String>,
    /// Largest size of the travel. Needs `from`.
    #[serde(default)]
    pub to: Option<String>,
    /// Distance between two sizes of the travel, above 0: up to 1000 sizes. Default: any size of the
    /// travel can be set. `to` counts only when a whole number of steps reaches it.
    #[serde(default)]
    pub step: Option<String>,
}

/// One physical size that differs from build to build. Two parts made to one drawing are two
/// variables.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyVariableInput {
    /// Unique id, by which equations and the reply refer to this variable (at most 200 characters).
    pub id: String,
    /// Unique name for messages and the reply (at most 200 characters). Default: the id.
    #[serde(default)]
    pub name: Option<String>,
    /// The nominal size.
    pub nominal: StudyNominalInput,
    /// What the drawing allows. There is no default, so that a forgotten tolerance is not taken for a
    /// perfect part: a size without variation is `"exact"`.
    pub limits: StudyLimitsInput,
    /// The sizes it can be given, for `tolerance.study.solve`. An evaluation takes no notice of it
    /// and uses `nominal`. Default: any size.
    #[serde(default)]
    pub adjust: Option<StudyAdjustInput>,
}

/// One row of a sum.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyTermInput {
    /// The id of one of the study's variables.
    pub variable: String,
    /// The factor the variable is taken with, finite and not 0. A positive one opens the gap, a
    /// negative one closes it.
    pub factor: f64,
}

/// How variables make up a measure: `constant` plus the rows of `linear`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyEquationInput {
    /// 1 to 256 rows, each a variable times its factor. A variable in several rows is one size: its
    /// factors add up first, so x - x is 0.
    pub linear: Vec<StudyTermInput>,
    /// A fixed length, as an expression (`"11 mm"`). Default: 0.
    #[serde(default)]
    pub constant: Option<String>,
}

/// What a measure must keep to. Reaching a limit meets it; a side left out is not checked.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyRequirementInput {
    /// Smallest allowed value, as a length expression. Default: no lower limit.
    #[serde(default)]
    pub lower: Option<String>,
    /// Largest allowed value, as a length expression. Default: no upper limit.
    #[serde(default)]
    pub upper: Option<String>,
    /// The value aimed at, as a length expression. It never decides whether the requirement is met.
    #[serde(default)]
    pub target: Option<String>,
}

/// Whether a round fit is read across its diameter or its radius. A label only: a factor of 1/2
/// belongs in the equation.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyReading {
    /// Across the diameter.
    Diametral,
    /// On one side.
    Radial,
}

/// A resulting gap, overlap or offset: the closing dimension of a chain.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyMeasureInput {
    /// Unique id (at most 200 characters).
    pub id: String,
    /// Unique name for messages and the reply (at most 200 characters). Default: the id.
    #[serde(default)]
    pub name: Option<String>,
    /// How it is made up of the variables.
    pub equation: StudyEquationInput,
    /// What it must keep to. Default: nothing; it is then evaluated and not checked.
    #[serde(default)]
    pub requirement: Option<StudyRequirementInput>,
    /// Label for a round fit. Default: none.
    #[serde(default)]
    pub reading: Option<StudyReading>,
}

/// A complete study: the sizes that vary and what they result in.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyDefinition {
    /// The study's name, returned with the result. Default: none.
    #[serde(default)]
    pub name: Option<String>,
    /// 1 to 256 sizes that vary.
    pub variables: Vec<StudyVariableInput>,
    /// 1 to 64 measures to evaluate.
    pub measures: Vec<StudyMeasureInput>,
}

/// `tolerance.study.evaluate`: nominal value and worst case of the gaps a study describes, checked
/// against both limits of their requirements.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToleranceStudyParams {
    /// The study to evaluate. Nothing is saved.
    pub definition: StudyDefinition,
}

/// A lower or an upper limit.
#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyLimit {
    /// The lower limit.
    Lower,
    /// The upper limit.
    Upper,
}

/// How a worst case stands to a requirement.
#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyStatus {
    /// Every limit is kept.
    Met,
    /// A limit is reached and none is passed. This meets the requirement.
    AtLimit,
    /// A limit is passed.
    Violated,
    /// No limit is given.
    Open,
}

/// The lowest and the highest value in mm.
#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
pub struct StudyRange {
    /// The lowest value.
    pub lower: f64,
    /// The highest value.
    pub upper: f64,
}

/// A value in mm for each limit the requirement has.
#[derive(Debug, Clone, Copy, Default, Serialize, JsonSchema)]
pub struct StudySides {
    /// For the lower limit. Absent when it is open.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lower: Option<f64>,
    /// For the upper limit. Absent when it is open.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upper: Option<f64>,
}

/// The value aimed at.
#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
pub struct StudyTarget {
    /// The target in mm.
    pub value: f64,
    /// Nominal value less target, in mm. It decides nothing.
    pub distance: f64,
}

/// What one variable adds to a measure, and its size at either end of the worst case.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyContribution {
    /// The variable's id.
    pub variable: String,
    /// The variable's name.
    pub name: String,
    /// The sum of its factors: how far the measure moves for each mm of the variable.
    pub factor: f64,
    /// Its nominal size in mm, as evaluated now.
    pub nominal: f64,
    /// Its size in mm where the measure is lowest.
    pub size_at_lower: f64,
    /// Its size in mm where the measure is highest.
    pub size_at_upper: f64,
    /// How far it moves the measure from nominal to its lowest value, in mm.
    pub to_lower: f64,
    /// How far it moves the measure from nominal to its highest value, in mm.
    pub to_upper: f64,
}

/// One variable behind a violated limit.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyCause {
    /// The variable's id.
    pub variable: String,
    /// The variable's name.
    pub name: String,
    /// Which of its own limits the variable is at in this worst case.
    pub at: StudyLimit,
    /// The variable's size there, in mm.
    pub size: f64,
    /// How far it moves the measure from nominal, in mm, with its sign.
    pub shift: f64,
}

/// A limit of the requirement that the worst case passes.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyViolation {
    /// Which limit.
    pub limit: StudyLimit,
    /// The limit's value in mm.
    pub required: f64,
    /// The worst value on that side in mm.
    pub actual: f64,
    /// How far `actual` is past `required`, in mm, above 0.
    pub by: f64,
    /// Whether the nominal value is past the limit too. Where every variable's limits enclose its
    /// nominal size, tighter tolerances alone cannot meet it then.
    pub nominal_outside: bool,
    /// The variables whose tolerance moves the measure towards this limit, the largest move first.
    /// Empty when only the nominal value is wrong.
    pub causes: Vec<StudyCause>,
}

/// One evaluated measure.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyMeasureReport {
    /// Its id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// The request's label for a round fit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reading: Option<StudyReading>,
    /// Its value in mm with every variable at nominal.
    pub nominal: f64,
    /// Every build within the drawing limits falls in here, and both ends can occur.
    pub worst_case: StudyRange,
    /// The limits it was checked against, in mm. Empty when all are open.
    pub required: StudySides,
    /// How far the worst case keeps inside each limit, in mm. Below 0 is violated, 0 is at the limit.
    pub margins: StudySides,
    /// The target and the nominal value's distance from it. Absent without a target.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<StudyTarget>,
    /// How the worst case stands to the requirement.
    pub status: StudyStatus,
    /// The violated limits, the lower one first, with the variables behind them.
    pub violations: Vec<StudyViolation>,
    /// What each variable of the equation adds, in the equation's order.
    pub contributions: Vec<StudyContribution>,
}

/// `tolerance.study.evaluate`'s reply.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToleranceStudyReply {
    /// The definition's name. Absent when it has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Whether no measure is violated. True also when no limit is given.
    pub satisfied: bool,
    /// The measures in the definition's order.
    pub measures: Vec<StudyMeasureReport>,
}
