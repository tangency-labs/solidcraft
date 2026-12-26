//! Contract and reply types for `tolerance.study.temperature` in `cmd/tolerance_study_temperature.rs`
//! (#36599). The study itself uses the types of `tolerance.study.evaluate`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::tolerance_study::{StudyDefinition, StudyLimit, StudyRange, StudyReading, StudySides, StudyStatus, StudyViolation};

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
    /// Linear coefficient of expansion per kelvin: 0.000012 for 12 µm/(m·K). From -0.001 to 0.001.
    /// The schema sets no bounds, because `tolerance.study.evaluate` does not read the value.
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
    /// The variables' ids. They warm together, as the dimensions of one part do.
    pub variables: Vec<String>,
    /// Their temperature. A range varies on its own, whatever the other variables do.
    pub temperature: StudyTemperature,
}

/// The temperatures to evaluate a study at.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyTemperatureCase {
    /// The temperature of all variables that `other_temperatures` does not name. A range warms
    /// them together. Default: the reference temperature. Give this, `other_temperatures` or both.
    #[serde(default)]
    pub temperature: Option<StudyTemperature>,
    /// Up to 256 other temperatures for single variables.
    #[serde(default)]
    pub other_temperatures: Option<Vec<StudyOtherTemperature>>,
}

/// `tolerance.study.temperature`: the gaps a study describes at other temperatures than the one its
/// sizes hold at.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToleranceStudyTemperatureParams {
    /// The study to evaluate. Each variable needs `expansion`, unless every temperature of the case
    /// is the reference temperature. Nothing is saved.
    pub definition: StudyDefinition,
    /// The temperatures.
    pub case: StudyTemperatureCase,
}

/// One variable at its temperatures.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyVariableTemperature {
    /// The variable's id.
    pub id: String,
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

/// A measure at the reference temperature.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyAtReference {
    /// Its value in mm with every variable at nominal.
    pub nominal: f64,
    /// Its lowest and highest value with every variable within its limits.
    pub worst_case: StudyRange,
}

/// The temperature of some variables, or the shared one.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyTemperatureOf {
    /// The ids of the variables in an entry of `other_temperatures`. Absent for the shared temperature.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variables: Option<Vec<String>>,
    /// In °C.
    pub temperature: f64,
}

/// What the growth of one variable does to a measure.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyGrowth {
    /// The variable's id.
    pub variable: String,
    /// The variable's name.
    pub name: String,
    /// How far its growth from the reference temperature moves the nominal value, in mm, with its sign.
    pub shift: f64,
}

/// What the ends `lower` and `upper` of a measure are.
#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyTemperatureBound {
    /// Proven: the measure is a straight line in every size and temperature, so checking the
    /// ends of the ranges covers everything between.
    Proven,
}

/// The lowest or the highest value over all temperatures and limits.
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

/// Which value of a measure reaches a limit.
#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StudyCrossingValue {
    /// The worst case, tolerances included.
    WorstCase,
    /// The value with every variable at its nominal size.
    Nominal,
}

/// The temperature at which a measure reaches a limit of its requirement.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyTemperatureCrossing {
    /// Which limit.
    pub limit: StudyLimit,
    /// The limit's value in mm.
    pub required: f64,
    /// Which value reaches it.
    pub value: StudyCrossingValue,
    /// Whose temperature. Absent for the shared one. Every other one stays as listed at `lower`
    /// for the lower limit, at `upper` for the upper one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variables: Option<Vec<String>>,
    /// In °C. It may lie outside the temperatures of the request.
    pub temperature: f64,
    /// On which side of it the value is past the limit.
    pub violated: StudyTemperatureSide,
}

/// One measure at the case's temperatures.
#[derive(Debug, Serialize, JsonSchema)]
pub struct StudyMeasureTemperature {
    /// Its id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// The request's label for a round fit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reading: Option<StudyReading>,
    /// Its values at the reference temperature, for comparison. They are not checked.
    pub reference: StudyAtReference,
    /// What `lower` and `upper` are.
    pub bound: StudyTemperatureBound,
    /// Its lowest value.
    pub lower: StudyTemperatureExtreme,
    /// Its highest value.
    pub upper: StudyTemperatureExtreme,
    /// The limits it was checked against, in mm. Empty when all are open.
    pub required: StudySides,
    /// How far `lower` and `upper` keep inside each limit, in mm. Below 0 is violated, 0 is at the
    /// limit.
    pub margins: StudySides,
    /// How `lower` and `upper` stand to the requirement.
    pub status: StudyStatus,
    /// The violated limits, the lower one first. Sizes and shifts are at the temperatures listed
    /// there.
    pub violations: Vec<StudyViolation>,
    /// Where the worst case and the nominal value reach a limit, one entry a limit and temperature.
    /// No entry where the temperature does not move the measure, the limit is not reached between
    /// absolute zero and 2000 °C, or a variable has no `expansion`.
    pub crossings: Vec<StudyTemperatureCrossing>,
}

/// `tolerance.study.temperature`'s reply. Temperatures are in °C.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToleranceStudyTemperatureReply {
    /// The definition's name. Absent when it has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Whether no measure is violated at the case's temperatures. True also when no limit is given.
    pub satisfied: bool,
    /// The reference temperature in °C.
    pub reference_temperature: f64,
    /// The variables in the definition's order.
    pub variables: Vec<StudyVariableTemperature>,
    /// The measures in the definition's order.
    pub measures: Vec<StudyMeasureTemperature>,
}
