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

/// How the production of a variable spreads. The limits say which parts are accepted, a process which
/// parts are made: it changes neither the worst case nor `satisfied`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyProcessInput {
    /// Assumed from the limits and centred between them. The default.
    FromLimits(StudyFromLimitsInput),
    /// A known normal distribution. It has no ends, so some parts fall outside the limits.
    Normal(StudyNormalInput),
    /// Never outside two ends of its own: bought or sorted parts.
    Bounded(StudyBoundedInput),
    /// Only the limits are known. It counts in full, as in the worst case.
    LimitsOnly,
}

/// A process assumed from the limits.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyFromLimitsInput {
    /// The distribution. Default: normal. The others end at the limits.
    #[serde(default)]
    pub shape: Option<StudyProcessShape>,
    /// For `normal`: standard deviations from the middle to a limit. Default: 3. Above 0 and at most
    /// 12.
    #[serde(default)]
    #[schemars(schema_with = "super::tolerance_stack::sigma_schema")]
    pub sigma_level: Option<f64>,
}

/// A known normal distribution. Give either `std_dev` or `cp`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyNormalInput {
    /// How far the mean is from the middle of the limits, with its sign, as a length expression.
    /// Default: 0.
    #[serde(default)]
    pub mean_offset: Option<String>,
    /// Standard deviation, as a length expression (`"0.02 mm"`).
    #[serde(default)]
    pub std_dev: Option<String>,
    /// Capability Cp, above 0: the standard deviation is the width of the limits / (6 Cp).
    #[serde(default)]
    #[schemars(extend("exclusiveMinimum" = 0))]
    pub cp: Option<f64>,
}

/// A process that never leaves its ends.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyBoundedInput {
    /// Which sizes between the ends are likely. Default: uniform.
    #[serde(default)]
    pub shape: Option<StudyBoundedShape>,
    /// Smallest size made, as a length expression: a size, not a deviation.
    pub lower: String,
    /// Largest size made, as a length expression. Must not be below `lower`.
    pub upper: String,
}

/// How sizes are distributed.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyProcessShape {
    /// A normal distribution.
    Normal,
    /// All sizes between two ends alike.
    Uniform,
    /// Mostly the middle, falling in a straight line to none at the ends.
    Triangular,
}

/// Which sizes between its ends a bounded process makes.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyBoundedShape {
    /// All alike.
    Uniform,
    /// Mostly the middle, falling in a straight line to none at the ends.
    Triangular,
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
    /// How its production spreads. Default: the study's `default_process`, except for an `exact`
    /// size, which does not vary.
    #[serde(default)]
    pub process: Option<StudyProcessInput>,
    /// Which random values `tolerance.study.simulate` draws for this variable. Default: made from its
    /// id, so neither its place nor its name matters. No two variables may share one. Nothing else
    /// reads it.
    #[serde(default)]
    pub draw_number: Option<u32>,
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

/// How strongly a shared effect moves one variable.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyActsOnInput {
    /// The id of one of the study's variables. It needs a normal process, known or assumed from its
    /// limits.
    pub variable: String,
    /// How far the variable moves for each mm of the effect, finite and not 0. A negative one moves it
    /// the opposite way.
    pub factor: f64,
}

/// A cause that several variables share, such as parts made in the same clamping. It is part of the
/// spread of each variable and not added to it. It never changes the worst case.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudySharedEffectInput {
    /// Unique name (at most 200 characters). A simulation draws the effect's random values by it.
    pub name: String,
    /// Its standard deviation, as a length expression (`"0.01 mm"`). Times the factor it may not
    /// exceed the variable's own.
    pub std_dev: String,
    /// The variables it moves, at least 1.
    #[schemars(length(min = 1))]
    pub acts_on: Vec<StudyActsOnInput>,
}

/// Measured Pearson correlations between dimensions in a single assembly.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyCorrelation {
    /// Where the correlations came from, for example "Seats measured in fixture 2".
    #[schemars(length(min = 1, max = 200))]
    pub source: String,
    /// Distinct variable ids in row and column order. Each needs a normal process with positive spread.
    #[schemars(length(min = 2, max = 256))]
    pub variables: Vec<String>,
    /// Dimensionless, square, symmetric and positive semidefinite, with ones on the diagonal.
    #[schemars(length(min = 2, max = 256))]
    pub matrix: Vec<Vec<f64>>,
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
    /// The process of each variable without its own, except an `exact` one, which does not vary.
    /// Default: `from_limits`, normal with the limits at 3 standard deviations.
    #[serde(default)]
    pub default_process: Option<StudyProcessInput>,
    /// Up to 256 named causes. Without these or a correlation table, sizes vary independently.
    #[serde(default)]
    pub shared_effects: Vec<StudySharedEffectInput>,
    /// One group instead of named shared effects. All other variables remain independent.
    #[serde(default)]
    pub correlation: Option<StudyCorrelation>,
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

/// Where a variable's process comes from.
#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyProcessSource {
    /// The variable's own `process`.
    Variable,
    /// The study's `default_process`.
    Study,
    /// Neither applies: normal, 3 standard deviations from the middle of the limits to each.
    Default,
}

/// Parts of a normal process outside the drawing's limits. They are stated and not cut off.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyOutsideLimits {
    /// Below the lower limit, in a million parts of this variable.
    pub below_ppm: f64,
    /// Above the upper limit, in a million parts of this variable.
    pub above_ppm: f64,
}

/// The process used for one variable. One known only by its limits has no `distribution` and no
/// numbers.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyProcessReport {
    /// The variable's id.
    pub variable: String,
    /// The variable's name.
    pub name: String,
    /// Where the process comes from.
    pub source: StudyProcessSource,
    /// Whether the numbers were assumed from the drawing's limits.
    pub from_limits: bool,
    /// How sizes are distributed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub distribution: Option<StudyProcessShape>,
    /// Mean size in mm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mean: Option<f64>,
    /// Standard deviation in mm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub std_dev: Option<f64>,
    /// Smallest and largest size made. Absent for a normal process, which has no ends.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ends: Option<StudyRange>,
    /// Parts outside the drawing's limits. Only for a normal process.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outside_limits: Option<StudyOutsideLimits>,
}

/// The share of a measure's variance that a variable or a shared effect makes.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyVarianceShare {
    /// The variable's id. What it shares with others is in the effect's share and not in this one.
    /// Absent in the row of a shared effect.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variable: Option<String>,
    /// The variable's name. Absent in the row of a shared effect.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The shared effect's name. Absent in the row of a variable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shared_effect: Option<String>,
    /// 0 to 1. All shares add up to 1, or are 0 when nothing varies.
    pub share: f64,
}

/// A diagonal term or a signed pair of cross terms in the variance of a linear measure.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyVarianceTerm {
    /// The variable's id.
    pub variable: String,
    /// Second id for a pair. Absent for the variable's own variance term.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub other: Option<String>,
    /// In mm². A pair contributes twice the covariance times the two signed factors.
    pub contribution_mm2: f64,
}

/// Expected failures in a million assemblies.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyExpectedOutside {
    /// Below the lower limit of the requirement. 0 without one.
    pub below_ppm: f64,
    /// Above the upper limit of the requirement. 0 without one.
    pub above_ppm: f64,
    /// Either. With `limits_only` variables less than the two added up, as those cannot be at the
    /// worst for both sides at once.
    pub outside_ppm: f64,
}

/// What production is expected to give, the variables independent of each other but for the study's
/// `shared_effects` or `correlation`. A prediction: it cannot promise that every pair fits, as the worst case does.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyPrediction {
    /// The mean. Its ends differ only when `limits_only` names variables: each may sit anywhere in
    /// its limits.
    pub mean: StudyRange,
    /// Standard deviation in mm of the variables not in `limits_only`.
    pub std_dev: f64,
    /// How many standard deviations `range` reaches beyond the mean.
    pub std_devs: f64,
    /// The statistical range, no wider than bounded processes allow.
    pub range: StudyRange,
    /// Whether every variable has a normal process, which makes `expected_outside` exact. If not, it
    /// is an upper bound when all variables but those in `limits_only` are normal, and otherwise an
    /// estimate that takes other shapes as normal.
    pub all_normal: bool,
    /// The ids of the variables of which only the limits are known.
    pub limits_only: Vec<String>,
    /// What each other variable adds to the variance, in the equation's order, then what each shared
    /// effect on one of them adds. Empty for a measure that uses the table.
    pub variance_shares: Vec<StudyVarianceShare>,
    /// For a measure that uses the table, individual terms and each nonzero correlation once, in mm².
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub variance_terms: Vec<StudyVarianceTerm>,
    /// Expected failures. With `limits_only` variables each number is taken at the worst mean for
    /// it. Absent when no limit is given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected_outside: Option<StudyExpectedOutside>,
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
    /// How it spreads in production. Absent when only the limits of all its variables are known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prediction: Option<StudyPrediction>,
}

/// `tolerance.study.evaluate`'s reply.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToleranceStudyReply {
    /// The source, variable ids and Pearson correlations used in the prediction, if supplied.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub correlation: Option<StudyCorrelation>,
    /// The definition's name. Absent when it has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Whether no measure is violated. True also when no limit is given.
    pub satisfied: bool,
    /// The measures in the definition's order.
    pub measures: Vec<StudyMeasureReport>,
    /// The process used for each variable, in the definition's order.
    pub processes: Vec<StudyProcessReport>,
}
