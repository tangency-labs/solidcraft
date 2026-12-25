//! Contract and reply types for `tolerance.study.simulate` in `cmd/tolerance_simulation.rs` (#36593).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::tolerance_study::{
    StudyClosingInput, StudyProcessInput, StudyProcessReport, StudyRequirement, StudySharedEffectInput, StudyVariableInput,
};

/// `tolerance.study.simulate`: draws parts from their processes, builds the closing dimensions from
/// them and counts how the attempts end. The same request gives the same reply.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct ToleranceSimulationParams {
    /// 1 to 256 input dimensions. One that a closing dimension uses cannot have the
    /// process `limits_only`: limits alone do not say how parts vary.
    pub variables: Vec<StudyVariableInput>,
    /// 1 to 64 dimensions to build in each attempt.
    pub closing_dimensions: Vec<StudyClosingInput>,
    /// The process of each variable without its own. Default: `from_limits`.
    #[serde(default)]
    pub default_process: Option<StudyProcessInput>,
    /// What variables vary by together, each drawn once an attempt. Its random values belong to its
    /// name. Default: nothing.
    #[serde(default)]
    pub shared_effects: Vec<StudySharedEffectInput>,
    /// Attempts to build the assembly. Default: 10000. A very large study takes fewer than 500000;
    /// the refusal says how many.
    #[serde(default)]
    #[schemars(range(min = 1, max = 500_000))]
    pub trials: Option<u64>,
    /// Picks the random parts. Default: 42. The same seed gives the same parts.
    #[serde(default)]
    pub seed: Option<u64>,
    /// Confidence of `failed_ppm_at_least` and `failed_ppm_at_most`. Default: 0.95.
    #[serde(default)]
    #[schemars(range(min = 0.5, max = 0.999_999))]
    pub confidence: Option<f64>,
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
    /// Good attempts in percent of all attempts, if every unsolved one failed.
    pub good_percent_min: f64,
    /// Good attempts in percent of all attempts, if every unsolved one was good.
    pub good_percent_max: f64,
    /// Good attempts in percent of those that were solved. Absent when none was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub good_percent_of_solved: Option<f64>,
    /// Failed attempts (`outside` and `not_assembled`) in a million attempts.
    pub failed_ppm_min: f64,
    /// Failed attempts in a million attempts, if every unsolved one failed.
    pub failed_ppm_max: f64,
    /// Lower end of the true failure rate in a million, with the reply's `confidence`. It covers
    /// chance only, not a wrong process.
    pub failed_ppm_at_least: f64,
    /// Upper end of the true failure rate in a million. Above 0 even when no attempt failed.
    pub failed_ppm_at_most: f64,
    /// Whether one end has the whole confidence, because the other is certain: with no failure the
    /// lower end is 0. Otherwise each end has half of the doubt.
    pub one_sided: bool,
}

/// The values a closing dimension took, good or not, in mm.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SimulationValues {
    /// Mean.
    pub mean: f64,
    /// Standard deviation of the sample.
    pub std_dev: f64,
    /// Smallest seen. Not a limit: more attempts may go further.
    pub min: f64,
    /// Largest seen. Not a limit.
    pub max: f64,
    /// 1 % of the values are below.
    pub p01: f64,
    /// 5 % of the values are below.
    pub p05: f64,
    /// 50 % of the values are below.
    pub p50: f64,
    /// 95 % of the values are below.
    pub p95: f64,
    /// 99 % of the values are below.
    pub p99: f64,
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
    /// Attempts asked for.
    pub trials: u64,
    /// Attempts made. The same: a cancelled run has no reply.
    pub completed: u64,
    /// The seed used.
    pub seed: u64,
    /// Names how parts are drawn. The same seed repeats a run only with the same generator.
    pub generator: String,
    /// The confidence used.
    pub confidence: f64,
    /// Whole assemblies: good when every closing dimension is. One that fails two counts once.
    /// One that failed for certain counts as failed even if another of its dimensions is unsolved.
    pub assembly: SimulationCounts,
    /// The closing dimensions in the request's order.
    pub closing_dimensions: Vec<SimulationClosingReport>,
    /// The process used for each variable, in the request's order.
    pub processes: Vec<StudyProcessReport>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
