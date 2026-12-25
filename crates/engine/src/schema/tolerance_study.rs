//! Contract and reply types for `tolerance.study.evaluate` in `cmd/tolerance_study.rs` (#36586).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// One dimension of a part, with its limits.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyVariableInput {
    /// Unique name, by which equations and the reply refer to this variable (at most 200 characters).
    pub name: String,
    /// Nominal size in mm.
    pub nominal: f64,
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
    /// How its production spreads. Default: only the limits are known.
    #[serde(default)]
    pub process: Option<StudyProcessInput>,
}

/// How the production of a dimension spreads. The limits say which parts are accepted, a process
/// which parts are made: it changes neither the worst case nor `satisfied`. Its values are sizes in
/// mm, not deviations.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum StudyProcessInput {
    /// Only the limits are known. No size within them is called likelier than another.
    LimitsOnly {},
    /// A normal distribution. It has no ends, so some parts fall outside the limits.
    Normal {
        /// Mean size. Default: the middle of the limits.
        #[serde(default)]
        mean: Option<f64>,
        /// Measured standard deviation in mm. Cannot be combined with `sigma_level`.
        #[serde(default)]
        #[schemars(range(min = 0.0))]
        sigma: Option<f64>,
        /// Takes half the width of the limits as this many standard deviations. Default: 3. Above 0
        /// and at most 12.
        #[serde(default)]
        #[schemars(schema_with = "super::tolerance_stack::sigma_schema")]
        sigma_level: Option<f64>,
        /// The mean may drift over time by this share of half the limits' width to each side, 0 to 1.
        /// The rest of that width is left to the spread; a given `sigma` stays. Default: 0. A
        /// drifting mean is evaluated at its worst and cannot be simulated.
        #[serde(default)]
        #[schemars(range(min = 0.0, max = 1.0))]
        shift_share: Option<f64>,
    },
    /// Never outside two ends, as after sorting.
    Bounded {
        /// Which sizes between the ends are likely. Default: uniform.
        #[serde(default)]
        shape: Option<StudyProcessShape>,
        /// Smallest size made. Default: the lower limit.
        #[serde(default)]
        min: Option<f64>,
        /// Largest size made. Default: the upper limit.
        #[serde(default)]
        max: Option<f64>,
    },
}

/// Which sizes between its ends a bounded process makes.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyProcessShape {
    /// All alike.
    Uniform,
    /// Mostly the middle, falling in a straight line to none at the ends.
    Triangular,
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

/// Variables that vary together because one cause moves them all, such as parts from one batch. It
/// changes how closing dimensions spread, never their worst case.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudySharedEffectInput {
    /// The names of 2 or more variables, each with a `process` of kind `normal`.
    #[schemars(length(min = 2))]
    pub variables: Vec<String>,
    /// The correlation of every two of them. 1: always off to the same side by as many standard
    /// deviations. 0: independent. -1: always opposite.
    #[schemars(range(min = -1.0, max = 1.0))]
    pub correlation: f64,
}

/// `tolerance.study.evaluate`: nominal value and worst case of closing dimensions, checked against
/// both limits of their requirements.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ToleranceStudyParams {
    /// 1 to 256 input dimensions.
    pub variables: Vec<StudyVariableInput>,
    /// 1 to 64 dimensions to evaluate.
    pub closing_dimensions: Vec<StudyClosingInput>,
    /// Up to 1024 groups of variables that vary together, no pair in two of them. Default: all
    /// variables are independent.
    #[serde(default)]
    pub shared_effects: Vec<StudySharedEffectInput>,
    /// Adds a `planning` range to each closing dimension with a spread: `range_sigmas` standard
    /// deviations times this factor. It changes no failure rate. Default: none.
    #[serde(default)]
    #[schemars(range(min = 1.0, max = 10.0))]
    pub planning_factor: Option<f64>,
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

/// The kind of a known process.
#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyProcessKind {
    /// A normal distribution.
    Normal,
    /// Bounded, all sizes alike.
    Uniform,
    /// Bounded, mostly the middle.
    Triangular,
}

/// The numbers used for one variable's process.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyProcessReport {
    /// The variable's name.
    pub variable: String,
    /// Its distribution.
    pub kind: StudyProcessKind,
    /// Mean size in mm.
    pub mean: f64,
    /// How far the mean may drift from there to each side, in mm. Absent when it does not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drift: Option<f64>,
    /// Standard deviation in mm.
    pub sigma: f64,
    /// Smallest size made, in mm. Absent for a normal process, which has no ends.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    /// Largest size made, in mm. Absent for a normal process.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    /// Whether a number was left out and taken from the drawing's limits: an assumption, not a
    /// measurement.
    pub from_limits: bool,
}

/// A variable's share of a closing dimension's variance.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyVarianceShare {
    /// The variable's name.
    pub variable: String,
    /// All shares add up to 1, or are 0 when nothing varies. What two variables add together is
    /// split evenly between them, so with `shared_effects` a share can be below 0: the variable
    /// takes back variation the others bring. Without them each is 0 to 1.
    pub share: f64,
}

/// Expected failures in a million assemblies.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyFailures {
    /// Below the requirement's `min`. 0 without one.
    pub below_ppm: f64,
    /// Above the requirement's `max`. 0 without one.
    pub above_ppm: f64,
    /// Either.
    pub outside_ppm: f64,
}

/// How a closing dimension spreads, its variables independent of each other but for `shared_effects`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudySpreadReport {
    /// Lowest mean in mm. Below `mean_max` only when `limits_only` names variables, which may sit
    /// anywhere in their limits, or means drift.
    pub mean_min: f64,
    /// Highest mean in mm.
    pub mean_max: f64,
    /// How much of the mean's range comes from drift, in mm to each side. Absent when no mean drifts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drift: Option<f64>,
    /// Standard deviation in mm of the variables with a process.
    pub sigma: f64,
    /// How many standard deviations `min` and `max` are beyond the mean.
    pub range_sigmas: f64,
    /// Lower end of the statistical range in mm, no lower than bounded processes allow.
    pub min: f64,
    /// Upper end of the statistical range in mm, no higher than bounded processes allow.
    pub max: f64,
    /// Whether every process is normal. If not, `failures` takes the sum as normal all the same and
    /// is an estimate.
    pub all_normal: bool,
    /// The variables without a process.
    pub limits_only: Vec<String>,
    /// What each variable with a process adds to the variance, in the equation's order.
    pub variance_shares: Vec<StudyVarianceShare>,
    /// Expected failures; with `limits_only` variables or drift the most there can be. Absent without a
    /// requirement.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failures: Option<StudyFailures>,
}

/// A range to plan with: the statistical range widened by a factor from experience. It says nothing
/// about how often anything happens.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyPlanningReport {
    /// The factor used.
    pub factor: f64,
    /// `factor` times `range_sigmas` standard deviations, in mm to each side.
    pub allowance: f64,
    /// `mean_min` less the allowance, in mm.
    pub min: f64,
    /// `mean_max` plus the allowance, in mm.
    pub max: f64,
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
    /// How it spreads in production. Absent when none of its variables has a process.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spread: Option<StudySpreadReport>,
    /// Absent without `planning_factor` or `spread`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub planning: Option<StudyPlanningReport>,
}

/// `tolerance.study.evaluate`'s reply.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToleranceStudyReply {
    /// Whether every requirement of the request is met. True when there is none.
    pub satisfied: bool,
    /// The closing dimensions in the request's order.
    pub closing_dimensions: Vec<StudyClosingReport>,
    /// The processes as used, in the request's order. Empty when it gives none.
    pub processes: Vec<StudyProcessReport>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
