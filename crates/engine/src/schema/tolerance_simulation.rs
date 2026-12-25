//! Contract and reply types for `tolerance.study.simulate` in `cmd/tolerance_simulation.rs` (#36593).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::tolerance_study::{StudyClosingInput, StudyProcessReport, StudyRequirement, StudySharedEffectInput, StudyVariableInput};

/// `tolerance.study.simulate`: draws parts from their processes, builds the closing dimensions from
/// them and counts how the attempts end. The same request gives the same reply.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ToleranceSimulationParams {
    /// 1 to 256 input dimensions. Each one a closing dimension uses needs a `process` of kind
    /// `normal` or `bounded`: limits alone do not say how parts vary.
    pub variables: Vec<StudyVariableInput>,
    /// 1 to 64 dimensions to build in each attempt.
    pub closing_dimensions: Vec<StudyClosingInput>,
    /// Up to 1024 groups of variables that are drawn together, no pair in two of them. Default: all
    /// variables are independent.
    #[serde(default)]
    pub shared_effects: Vec<StudySharedEffectInput>,
    /// Attempts to build the assembly. Default: 10000. A very large study takes fewer than 1000000;
    /// the refusal says how many.
    #[serde(default)]
    #[schemars(range(min = 1, max = 1_000_000))]
    pub trials: Option<u64>,
    /// Picks the random parts. Default: 42. The same seed gives the same parts.
    #[serde(default)]
    pub seed: Option<u64>,
    /// One-sided confidence of `failed_ppm_at_least` and `failed_ppm_at_most`. Default: 0.95.
    #[serde(default)]
    #[schemars(range(min = 0.5, max = 0.999_999))]
    pub confidence: Option<f64>,
    /// Failed assemblies in a million that are still accepted, above 0 and below 1000000. Default:
    /// none; the reply then has no `verdict`.
    #[serde(default)]
    #[schemars(extend("exclusiveMinimum" = 0, "exclusiveMaximum" = 1_000_000))]
    pub max_failure_ppm: Option<f64>,
}

/// What a run says about `max_failure_ppm`.
#[derive(Debug, Clone, Copy, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SimulationVerdict {
    /// `failed_ppm_at_most` of the whole assembly is accepted.
    Pass,
    /// Its `failed_ppm_at_least` is not.
    Fail,
    /// The accepted rate is between the two; more trials may tell.
    Undecided,
}

/// How attempts ended. Each attempt is counted once.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SimulationCounts {
    /// Built, and within the requirement.
    pub good: u64,
    /// Built, and outside the requirement.
    pub outside: u64,
    /// The parts did not go together.
    pub not_assembled: u64,
    /// The calculation found no answer: neither good nor failed.
    pub unsolved: u64,
    /// Good attempts in percent if every unsolved one failed.
    pub good_percent_min: f64,
    /// Good attempts in percent if every unsolved one was good.
    pub good_percent_max: f64,
    /// Failed attempts (`outside` and `not_assembled`) in a million.
    pub failed_ppm_min: f64,
    /// Failed attempts in a million if every unsolved one failed.
    pub failed_ppm_max: f64,
    /// The true failure rate is at least this, with the one-sided `confidence`.
    pub failed_ppm_at_least: f64,
    /// The true failure rate is at most this, with the one-sided `confidence`. Above 0 even when no
    /// attempt failed.
    pub failed_ppm_at_most: f64,
}

/// The values a closing dimension took, good or not, in mm.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SimulationValues {
    /// Mean.
    pub mean: f64,
    /// Standard deviation of the sample.
    pub sigma: f64,
    /// Smallest.
    pub min: f64,
    /// Largest.
    pub max: f64,
}

/// The attempts at one closing dimension.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SimulationClosingReport {
    /// Its name.
    pub name: String,
    /// The requirement it was checked against. Without one every built value is good.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub requirement: Option<StudyRequirement>,
    /// How its attempts ended.
    pub counts: SimulationCounts,
    /// Of `counts.outside`: below the requirement's `min`.
    pub below: u64,
    /// Of `counts.outside`: above the requirement's `max`.
    pub above: u64,
    /// Absent when no attempt could be built.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub values: Option<SimulationValues>,
}

/// `tolerance.study.simulate`'s reply. A cancelled run is refused and has none.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToleranceSimulationReply {
    /// Attempts made.
    pub trials: u64,
    /// The seed used.
    pub seed: u64,
    /// The confidence used.
    pub confidence: f64,
    /// The accepted failure rate, as given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_failure_ppm: Option<f64>,
    /// Absent without `max_failure_ppm`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub verdict: Option<SimulationVerdict>,
    /// Whole assemblies: good when every closing dimension is. One that failed for certain counts
    /// as failed even if another of its dimensions is unsolved.
    pub assembly: SimulationCounts,
    /// The closing dimensions in the request's order.
    pub closing_dimensions: Vec<SimulationClosingReport>,
    /// The processes the parts were drawn from, in the request's order.
    pub processes: Vec<StudyProcessReport>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
