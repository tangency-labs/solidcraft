//! Contract and reply types for `tolerance.study.temperature` in `cmd/tolerance_study_temperature.rs`
//! (#36599). The study itself uses the types of `tolerance.study.evaluate`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::tolerance_study::{StudyClosingInput, StudyRequirement, StudyRequirementLimit, StudyVariableInput, StudyViolation};

/// A temperature in °C: `at`, or a range from `min` to `max`.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyTemperature {
    /// A fixed temperature in °C. Cannot be combined with `min` or `max`.
    #[serde(default)]
    #[schemars(range(min = -273.15, max = 2000.0))]
    pub at: Option<f64>,
    /// Lowest temperature of a range in °C. Needs `max`.
    #[serde(default)]
    #[schemars(range(min = -273.15, max = 2000.0))]
    pub min: Option<f64>,
    /// Highest temperature of a range in °C. Needs `min` and must not be below it.
    #[serde(default)]
    #[schemars(range(min = -273.15, max = 2000.0))]
    pub max: Option<f64>,
}

/// A part with a temperature of its own.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyPartTemperature {
    /// The part, as at least one variable names it.
    pub part: String,
    /// Its temperature. A range varies on its own, whatever the other parts do.
    pub temperature: StudyTemperature,
}

/// `tolerance.study.temperature`: closing dimensions at other temperatures than the one their
/// variables are given at.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ToleranceStudyTemperatureParams {
    /// 1 to 256 input dimensions, given at the reference temperature. Each needs `expansion`.
    pub variables: Vec<StudyVariableInput>,
    /// 1 to 64 dimensions to evaluate.
    pub closing_dimensions: Vec<StudyClosingInput>,
    /// The temperature in °C at which the variables' sizes hold. Default: 20.
    #[serde(default)]
    #[schemars(range(min = -273.15, max = 2000.0))]
    pub reference_temperature: Option<f64>,
    /// The temperature shared by all variables whose part is not in `part_temperatures`. A range
    /// warms them together. Default: the reference temperature. Give this, `part_temperatures` or both.
    #[serde(default)]
    pub temperature: Option<StudyTemperature>,
    /// Up to 256 parts with temperatures of their own.
    #[serde(default)]
    pub part_temperatures: Option<Vec<StudyPartTemperature>>,
}

/// One variable at its temperatures.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyVariableTemperature {
    /// The variable's name.
    pub name: String,
    /// The entry of `part_temperatures` it follows. Absent when it has the shared temperature.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
    /// Its coefficient of expansion in µm/(m·K).
    pub expansion: f64,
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

/// The temperature of one part, or the shared one.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyTemperatureOf {
    /// The part. Absent for the shared temperature.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
    /// In °C.
    pub temperature: f64,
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

/// The temperature at which the worst case reaches a limit of the requirement.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyTemperatureCrossing {
    /// Which limit.
    pub limit: StudyRequirementLimit,
    /// The limit's value in mm.
    pub required: f64,
    /// Whose temperature. Absent for the shared one. Every other part keeps the temperature listed
    /// at `min` for the lower limit, at `max` for the upper one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
    /// In °C. It may lie outside the temperatures of the request.
    pub temperature: f64,
    /// On which side of it the limit is violated.
    pub violated: StudyTemperatureSide,
}

/// One closing dimension at the request's temperatures.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyClosingTemperature {
    /// Its name.
    pub name: String,
    /// Its values at the reference temperature, for comparison. They are not checked.
    pub reference: StudyAtReference,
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
    /// Where the worst case reaches a limit, one entry a limit and temperature. No entry where the
    /// temperature does not move the dimension or the limit is not reached from -273.15 to 2000 °C.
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
