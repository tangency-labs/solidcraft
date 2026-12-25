//! Contract and reply types for `tolerance.study.temperature` in `cmd/tolerance_study_temperature.rs`
//! (#36599). The study itself uses the types of `tolerance.study.evaluate`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::tolerance_study::{StudyClosingInput, StudyRequirement, StudyRequirementLimit, StudyVariableInput, StudyViolation};

/// A dimension that does not grow with temperature.
#[derive(Debug, Clone, Copy, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyNoExpansion {
    /// Its author decided so. A missing entry is never taken as this.
    None,
}

/// A typed coefficient of expansion.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyTypedExpansion {
    /// Linear coefficient of expansion per kelvin: 0.000012 for 12 µm/(m·K).
    #[schemars(range(min = -0.001, max = 0.001))]
    pub per_k: f64,
    /// Where the value comes from, such as `supplier sheet` (at most 200 characters).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// How a dimension grows with temperature: a typed coefficient, or `none`.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(untagged, expecting = "`expansion` must be {\"per_k\": number, \"note\"?: text} or \"none\"")]
pub enum StudyExpansion {
    /// It does not grow.
    None(StudyNoExpansion),
    /// By a typed value.
    Typed(StudyTypedExpansion),
}

/// The unit of a temperature.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
pub enum StudyTemperatureUnit {
    /// °C.
    C,
    /// °F.
    F,
    /// Kelvin.
    K,
}

/// One temperature.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyFixedTemperature {
    /// From absolute zero to 2000 °C.
    pub value: f64,
    /// `C`, `F` or `K`.
    pub unit: StudyTemperatureUnit,
}

/// A temperature (`value`) or a range (`from`, `to`), from absolute zero to 2000 °C.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyTemperature {
    /// A fixed temperature. Cannot be combined with `from` or `to`.
    #[serde(default)]
    pub value: Option<f64>,
    /// The lowest temperature of a range. Needs `to`.
    #[serde(default)]
    pub from: Option<f64>,
    /// The highest temperature of a range. Needs `from` and must not be below it.
    #[serde(default)]
    pub to: Option<f64>,
    /// `C`, `F` or `K`.
    pub unit: StudyTemperatureUnit,
}

/// Variables with a temperature of their own.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyOtherTemperature {
    /// The variables' names. They warm together, as the dimensions of one part do.
    pub variables: Vec<String>,
    /// Their temperature. A range varies on its own, whatever the other variables do.
    pub temperature: StudyTemperature,
}

/// `tolerance.study.temperature`: closing dimensions at other temperatures than the one their
/// variables are given at.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ToleranceStudyTemperatureParams {
    /// 1 to 256 input dimensions, given at the reference temperature. Each needs `expansion`
    /// unless every temperature of the request is the reference temperature.
    pub variables: Vec<StudyVariableInput>,
    /// 1 to 64 dimensions to evaluate.
    pub closing_dimensions: Vec<StudyClosingInput>,
    /// The temperature at which the variables' sizes hold. Default: 20 °C.
    #[serde(default)]
    pub reference_temperature: Option<StudyFixedTemperature>,
    /// The temperature of all variables that `other_temperatures` does not name. A range warms
    /// them together. Default: the reference temperature. Give this, `other_temperatures` or both.
    #[serde(default)]
    pub temperature: Option<StudyTemperature>,
    /// Up to 256 other temperatures for single variables.
    #[serde(default)]
    pub other_temperatures: Option<Vec<StudyOtherTemperature>>,
}

/// One variable at its temperatures.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyVariableTemperature {
    /// The variable's name.
    pub name: String,
    /// Its expansion, as the request gives it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expansion: Option<StudyExpansion>,
    /// Its lowest temperature in °C.
    pub min_temperature: f64,
    /// Its highest temperature in °C. The same as `min_temperature` for a fixed one.
    pub max_temperature: f64,
    /// Its nominal size in mm at the lowest temperature.
    pub nominal_at_min_temperature: f64,
    /// Its nominal size in mm at the highest temperature.
    pub nominal_at_max_temperature: f64,
}

/// A closing dimension at the reference temperature.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyAtReference {
    /// Its value in mm with every variable at nominal.
    pub nominal: f64,
    /// Its smallest value in mm with every variable within its limits.
    pub min: f64,
    /// Its largest value in mm with every variable within its limits.
    pub max: f64,
}

/// The temperature of some variables, or the shared one.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyTemperatureOf {
    /// The variables of an entry of `other_temperatures`. Absent for the shared temperature.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variables: Option<Vec<String>>,
    /// In °C.
    pub temperature: f64,
}

/// What the growth of one variable does to a closing dimension.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyGrowth {
    /// The variable's name.
    pub variable: String,
    /// How far its growth from the reference temperature moves the nominal value, in mm, with its sign.
    pub shift: f64,
}

/// What the limits `min` and `max` of a closing dimension are.
#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyTemperatureBound {
    /// Proven: the dimension is a straight line in every size and temperature, so checking the
    /// ends of the ranges covers everything between.
    Proven,
}

/// The smallest or the largest value over all temperatures and limits.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyTemperatureExtreme {
    /// The value in mm.
    pub value: f64,
    /// The value in mm at the same temperatures with every variable at its nominal size.
    pub nominal: f64,
    /// The temperatures at which it occurs, one entry a temperature the equation depends on.
    pub temperatures: Vec<StudyTemperatureOf>,
    /// What each variable's growth adds, in the equation's order.
    pub growth: Vec<StudyGrowth>,
}

/// On which side of a temperature a limit is violated.
#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyTemperatureSide {
    /// When it is warmer.
    Above,
    /// When it is colder.
    Below,
}

/// Which value of a closing dimension reaches a limit.
#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyCrossingValue {
    /// The worst case, tolerances included.
    WorstCase,
    /// The value with every variable at its nominal size.
    Nominal,
}

/// The temperature at which a closing dimension reaches a limit of its requirement.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyTemperatureCrossing {
    /// Which limit.
    pub limit: StudyRequirementLimit,
    /// The limit's value in mm.
    pub required: f64,
    /// Which value reaches it.
    pub value: StudyCrossingValue,
    /// Whose temperature. Absent for the shared one. Every other one stays as listed at `min` for
    /// the lower limit, at `max` for the upper one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variables: Option<Vec<String>>,
    /// In °C. It may lie outside the temperatures of the request.
    pub temperature: f64,
    /// On which side of it the value is past the limit.
    pub violated: StudyTemperatureSide,
}

/// One closing dimension at the request's temperatures.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyClosingTemperature {
    /// Its name.
    pub name: String,
    /// Its values at the reference temperature, for comparison. They are not checked.
    pub reference: StudyAtReference,
    /// What `min` and `max` are.
    pub bound: StudyTemperatureBound,
    /// Its smallest value.
    pub min: StudyTemperatureExtreme,
    /// Its largest value.
    pub max: StudyTemperatureExtreme,
    /// The requirement it was checked against. Absent when the request gave none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requirement: Option<StudyRequirement>,
    /// Whether `min` and `max` keep to the requirement. Absent without one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub satisfied: Option<bool>,
    /// The violated limits, `min` before `max`. Sizes and shifts are at the temperatures listed there.
    pub violations: Vec<StudyViolation>,
    /// Where the worst case and the nominal value reach a limit, one entry a limit and temperature.
    /// No entry where the temperature does not move the dimension, the limit is not reached between
    /// absolute zero and 2000 °C, or a variable has no `expansion`.
    pub crossings: Vec<StudyTemperatureCrossing>,
}

/// `tolerance.study.temperature`'s reply.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToleranceStudyTemperatureReply {
    /// Whether every requirement is met at the request's temperatures. True when there is none.
    pub satisfied: bool,
    /// The reference temperature in °C.
    pub reference_temperature: f64,
    /// The variables in the request's order.
    pub variables: Vec<StudyVariableTemperature>,
    /// The closing dimensions in the request's order.
    pub closing_dimensions: Vec<StudyClosingTemperature>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
