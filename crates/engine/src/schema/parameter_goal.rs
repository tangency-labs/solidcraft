//! Contract and result types for `inspect.parameter_goal` in `cmd/parameter_goal.rs` (#45833).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Find the value of a parameter that gives a wanted mass, volume or kept measurement.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ParameterGoalParams {
    /// The parameter whose value is searched.
    pub parameter: String,
    /// The smallest value it may have, in its own unit (`parameters.list`).
    pub from: f64,
    /// The largest value it may have.
    pub to: f64,
    /// What has to reach `target`.
    pub goal: Goal,
    /// The name of the body to weigh or measure (every body when left out), or of the kept measurement.
    #[serde(default)]
    pub item: Option<String>,
    /// The wanted result: g for a mass, mm³ for a volume, and mm, mm², mm³ or degrees for a kept
    /// measurement.
    pub target: f64,
    /// Try only multiples of this, so that the value is easy to make. 1 for a count.
    #[serde(default)]
    #[schemars(range(min = 0.000001))]
    pub step: Option<f64>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Goal {
    Mass,
    Volume,
    /// A measurement kept with the design (`measurement.list`).
    Measurement,
}

/// The result of `inspect.parameter_goal`.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ParameterGoal {
    pub parameter: String,
    /// Whether `value` gives the target, or with `step` comes as near as a step can.
    pub reached: bool,
    /// The value whose result is nearest to the target, of those tried.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    /// That value with its unit, as `parameters.change` takes it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expression: Option<String>,
    /// What it gives, in `unit`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<f64>,
    pub unit: GoalUnit,
    /// Every value tried, in that order.
    pub tries: Vec<GoalTry>,
}

/// One value of the parameter, with its result or why it has none.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GoalTry {
    pub value: f64,
    /// The rebuild's time (ms).
    pub ms: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<f64>,
    /// The feature, joint or sketch that fails at this value, or why there is no result.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, JsonSchema, PartialEq, Serialize)]
pub enum GoalUnit {
    #[serde(rename = "g")]
    Gram,
    #[serde(rename = "mm")]
    Millimetre,
    #[serde(rename = "mm2")]
    SquareMillimetre,
    #[serde(rename = "mm3")]
    CubicMillimetre,
    #[serde(rename = "deg")]
    Degree,
}
