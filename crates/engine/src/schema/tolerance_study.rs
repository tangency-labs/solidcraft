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
    /// How its production spreads. Default: the study's `default_process`.
    #[serde(default)]
    pub process: Option<StudyProcessInput>,
    /// Which random values `tolerance.study.simulate` draws for this variable. Default: derived from
    /// its name, so the order of the variables never matters; give it to keep the values when the
    /// name changes. No two variables may share one. Nothing else reads it.
    #[serde(default)]
    pub draw_number: Option<u32>,
}

/// How the production of a dimension spreads. The limits say which parts are accepted, a process
/// which parts are made: it changes neither the worst case nor `satisfied`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum StudyProcessInput {
    /// Assumed from the limits and centred between them. The default.
    FromLimits {
        /// The distribution. Default: normal. The others end at the limits.
        #[serde(default)]
        shape: Option<StudyProcessShape>,
        /// For `normal`: standard deviations from the middle to a limit. Default: 3. Above 0 and at
        /// most 12.
        #[serde(default)]
        #[schemars(schema_with = "super::tolerance_stack::sigma_schema")]
        sigma_level: Option<f64>,
        /// How far the mean may move from there to each side, in mm. Default: 0. The spread stays, and
        /// drifts add up in full. A drifting mean cannot be simulated.
        #[serde(default)]
        #[schemars(range(min = 0.0))]
        drift: Option<f64>,
        /// For `normal`: the mean may move by this share of half the limits' width to each side, 0 to
        /// 1, and only the rest of that width is left to the spread. Cannot be combined with `drift`.
        #[serde(default)]
        #[schemars(range(min = 0.0, max = 1.0))]
        shift_share: Option<f64>,
    },
    /// A known normal distribution. Give either `std_dev` or `cp`. It has no ends, so some parts fall
    /// outside the limits.
    Normal {
        /// How far the mean is from the middle of the limits, in mm, with its sign. Default: 0.
        #[serde(default)]
        mean_offset: Option<f64>,
        /// Standard deviation in mm.
        #[serde(default)]
        #[schemars(range(min = 0.0))]
        std_dev: Option<f64>,
        /// Capability Cp, above 0: the standard deviation is the width of the limits / (6 Cp).
        #[serde(default)]
        #[schemars(extend("exclusiveMinimum" = 0))]
        cp: Option<f64>,
        /// How far the mean may move from there to each side, in mm. Default: 0. The spread stays, and
        /// drifts add up in full. A drifting mean cannot be simulated.
        #[serde(default)]
        #[schemars(range(min = 0.0))]
        drift: Option<f64>,
    },
    /// Never outside two ends of its own: bought or sorted parts.
    Bounded {
        /// Which sizes between the ends are likely. Default: uniform.
        #[serde(default)]
        shape: Option<StudyBoundedShape>,
        /// Smallest size made, in mm (a size, not a deviation).
        lower: f64,
        /// Largest size made, in mm.
        upper: f64,
    },
    /// Only the limits are known. It counts in full, as in the worst case.
    LimitsOnly {},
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

/// A cause that several variables share, such as parts made in the same clamping. It is part of the
/// spread given for each variable and not added to it. It never changes the worst case.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudySharedEffectInput {
    /// Unique name of this effect (at most 200 characters).
    pub name: String,
    /// Its standard deviation in mm.
    #[schemars(range(min = 0.0))]
    pub std_dev: f64,
    /// The variables it moves. Each needs a normal process, known or assumed from the limits.
    #[schemars(length(min = 1))]
    pub acts_on: Vec<StudyActsOnInput>,
}

/// How strongly a shared effect moves one variable.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyActsOnInput {
    /// The name of one of the study's variables.
    pub variable: String,
    /// How far the variable moves for each mm of the effect. Default: 1. Below 0 it moves the
    /// opposite way. Must be finite and non-zero. The effect's `std_dev` times this may not exceed the
    /// variable's own standard deviation.
    #[serde(default)]
    pub factor: Option<f64>,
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
    /// The process of each variable without its own. Default: `from_limits`.
    #[serde(default)]
    pub default_process: Option<StudyProcessInput>,
    /// What variables vary by together. Default: nothing; all are independent of each other. At most
    /// 256 variables and shared effects together.
    #[serde(default)]
    pub shared_effects: Vec<StudySharedEffectInput>,
    /// Adds a `planning` range to each closing dimension with a spread: `range_std_devs` standard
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

/// Where a variable's process comes from.
#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyProcessSource {
    /// The variable's own `process`.
    Variable,
    /// The study's `default_process`.
    Study,
    /// Neither was given: normal, 3 standard deviations from the middle of the limits to each.
    Default,
}

/// Parts of a normal process outside the drawing's limits, with a drifting mean the most there can
/// be on each side. They are stated and not cut off.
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
    /// The variable's name.
    pub variable: String,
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
    /// How far the mean may drift from there to each side, in mm. Absent when it does not.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drift: Option<f64>,
    /// Standard deviation in mm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub std_dev: Option<f64>,
    /// Smallest size made, in mm. Absent for a normal process, which has no ends.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lower: Option<f64>,
    /// Largest size made, in mm. Absent for a normal process.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upper: Option<f64>,
    /// Parts outside the drawing's limits. Only for a normal process.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outside_limits: Option<StudyOutsideLimits>,
}

/// The share of a closing dimension's variance that a variable or a shared effect makes.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyVarianceShare {
    /// The variable's name. What it shares with others is not in its share but in the effect's.
    /// Absent in the row of a shared effect.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variable: Option<String>,
    /// The shared effect's name. Absent in the row of a variable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shared_effect: Option<String>,
    /// 0 to 1. All shares add up to 1, or are 0 when nothing varies.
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
    /// Standard deviation in mm of the variables not in `limits_only`.
    pub std_dev: f64,
    /// How many standard deviations `min` and `max` are beyond the mean.
    pub range_std_devs: f64,
    /// Lower end of the statistical range in mm, no lower than bounded processes allow.
    pub min: f64,
    /// Upper end of the statistical range in mm, no higher than bounded processes allow.
    pub max: f64,
    /// Whether every process is normal. If not, `failures` takes the sum as normal all the same and
    /// is an estimate.
    pub all_normal: bool,
    /// The variables of which only the limits are known.
    pub limits_only: Vec<String>,
    /// What each other variable adds to the variance, in the equation's order, then what each shared
    /// effect on one of them adds.
    pub variance_shares: Vec<StudyVarianceShare>,
    /// How many sources of equal variance would spread it as widely: 1 when a single one makes all of
    /// it. It says how concentrated the variance is, not that the sum is normal. Absent when nothing
    /// varies.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effective_count: Option<f64>,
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
    /// `factor` times `range_std_devs` standard deviations, in mm to each side.
    pub allowance: f64,
    /// `mean_min` less the allowance, in mm.
    pub min: f64,
    /// `mean_max` plus the allowance, in mm.
    pub max: f64,
    /// Whether this range is wider than the worst case, which is then the better number to plan with.
    pub wider_than_worst_case: bool,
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
    /// How it spreads in production. Absent when only the limits of all its variables are known.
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
    /// The process used for each variable, in the request's order.
    pub processes: Vec<StudyProcessReport>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
