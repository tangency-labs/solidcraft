//! Contract and reply types for `tolerance.study.simulate` in `cmd/tolerance_simulation.rs` (#36593).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::tolerance_study::{StudyDefinition, StudyProcessReport, StudySides};

/// `tolerance.study.simulate`: draws parts from their processes, builds the measures from them and counts how the attempts end. The same inputs give the same final report.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToleranceSimulationParams {
    /// The study to simulate, as `tolerance.study.evaluate` takes it. Nothing is saved. A variable that
    /// a measure uses cannot have the process `limits_only`: limits alone do not say how parts vary.
    pub definition: StudyDefinition,
    /// Attempts to build the assembly. Default: 10000. A very large study takes fewer than 500000;
    /// the refusal says how many.
    #[serde(default)]
    #[schemars(range(min = 1, max = 500_000))]
    pub trials: Option<u64>,
    /// Picks the random parts. Default: 42. The same seed gives the same parts.
    #[serde(default)]
    pub seed: Option<u64>,
    /// Confidence of `failed_ppm_at_least` and `failed_ppm_at_most`, 0.8 to 0.999999. Default: 0.95.
    #[serde(default)]
    #[schemars(range(min = 0.8, max = 0.999_999))]
    pub confidence: Option<f64>,
    /// By default one call returns the complete report on every platform. Set `progress` to true
    /// only at startup to use a native worker or cooperative web calls. Omit `batch` on this start.
    #[serde(default)]
    pub progress: bool,
    /// Start a cooperative run or change its next slice. At most this many attempts per call.
    #[serde(default)]
    #[schemars(range(min = 1, max = 1024))]
    pub batch: Option<usize>,
    /// Continue the last running reply in this session. Repeat its definition, trials, seed and confidence.
    #[serde(default)]
    pub resume: Option<u32>,
    /// Discard the run with the same inputs and report progress without a verdict. Omit `batch`
    /// and `progress`. If the last reply was lost, omit `resume` too.
    #[serde(default)]
    pub cancel: bool,
}

/// How attempts ended. Each attempt is counted once.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SimulationCounts {
    /// All attempts for this assembly or measure, including unsolved ones. The overall percentages,
    /// failure rates and confidence limits use this count.
    pub attempts: u64,
    /// Attempts with a known outcome: `good` + `outside` + `not_assembled`. A physical failure to
    /// assemble is a known outcome even though it gives no measurement.
    pub solved: u64,
    /// Known failures. A build which missed two requirements counts once.
    pub failed: u64,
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
    /// `good` as a percentage of `solved`. Absent when `solved` is zero.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub good_percent_of_solved: Option<f64>,
    /// Failed attempts (`outside` and `not_assembled`) in a million attempts.
    pub failed_ppm_min: f64,
    /// Failed attempts in a million attempts, if every unsolved one failed.
    pub failed_ppm_max: f64,
    /// Confidence level used for the two failure limits below. The same as the run's `confidence`.
    pub confidence: f64,
    /// Lower end of the true failure rate in a million, with the reply's `confidence`. It covers
    /// chance only, not a wrong process.
    pub failed_ppm_at_least: f64,
    /// Upper end of the true failure rate in a million. Above 0 even when no attempt failed.
    pub failed_ppm_at_most: f64,
    /// True when no attempt failed for certain or every attempt could have failed. A fixed endpoint
    /// (0 or a million) leaves the other the full confidence. Otherwise the two tails share the
    /// remaining probability equally. Choosing the tails after counting can reduce coverage.
    /// With 10,000 attempts and `confidence` 0.95, a true rate of 300 in a million falls
    /// inside the range in 93.8% of runs.
    pub one_sided: bool,
    /// Exact upper bound with a fixed one-sided convention. Includes every possible failure.
    pub upper_one_sided_ppm: f64,
    /// Exact equal-tail bounds chosen before counting. Include all resolutions of unknown outcomes.
    pub two_sided_lower_ppm: f64,
    pub two_sided_upper_ppm: f64,
}

/// The values a measure took, good or not, in mm.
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

/// The attempts at one measure.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SimulationMeasureReport {
    /// Its id.
    pub id: String,
    /// Its name.
    pub name: String,
    /// The limits it was checked against, in mm. With none every built value is good.
    pub required: StudySides,
    /// How its attempts ended.
    pub counts: SimulationCounts,
    /// Of `counts.outside`: below the requirement's lower limit.
    pub below: u64,
    /// Of `counts.outside`: above the requirement's upper limit.
    pub above: u64,
    /// Number of measurements behind `values`: `counts.good` + `counts.outside`. Neither a failure
    /// to assemble nor an unsolved attempt supplies a value.
    pub value_count: u64,
    /// Absent when `value_count` is zero.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub values: Option<SimulationValues>,
}

/// Cumulative observations or the observations in a single batch. No interim confidence claim.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SimulationBatch {
    pub attempts: u64,
    pub good: u64,
    pub outside: u64,
    pub not_assembled: u64,
    pub unsolved: u64,
}

/// A paused or cancelled simulation. There is deliberately no assembly verdict or interval.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SimulationProgress {
    /// `running` until every measure is reduced, or `cancelled`.
    pub status: String,
    pub trials: u64,
    pub attempted: u64,
    pub completed: u64,
    /// Unattempted builds discarded by cancellation.
    pub cancelled: u64,
    pub measures_reduced: usize,
    pub measures_requested: usize,
    pub cumulative: SimulationBatch,
    /// New attempts since the preceding reply. May be empty during reduction.
    pub batch: SimulationBatch,
    /// Single-use continuation in this session. Absent on cancellation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resume: Option<u32>,
}

/// Replay information for a shared normal effect. Loadings follow the order of the input.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SimulationEffect {
    pub name: String,
    pub draw_number: u32,
    pub std_dev: f64,
    /// Variable id and factor for each loading.
    pub acts_on: Vec<(String, f64)>,
}

#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum ToleranceSimulationReply {
    Complete(Box<SimulationReport>),
    Progress(SimulationProgress),
}

/// Only a complete, fixed-budget run supplies estimates.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SimulationReport {
    /// `complete`.
    pub status: String,
    pub attempted: u64,
    pub cancelled: u64,
    /// Length unit for resolved inputs and measurements.
    pub unit: String,
    pub solver_revision: String,
    pub reduction_order: String,
    /// In the same order as `processes`.
    pub draw_numbers: Vec<u32>,
    pub shared_effects: Vec<SimulationEffect>,
    /// Cumulative assembly counts at up to sixteen predetermined checkpoints, including the last.
    pub convergence: Vec<SimulationBatch>,
    pub uncertainty: String,
    /// The definition's name. Absent when it has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Attempts asked for.
    pub trials: u64,
    /// Classified attempts, including unsolved outcomes.
    pub completed: u64,
    /// The seed used.
    pub seed: u64,
    /// Names how parts are drawn. The same seed repeats a run only with the same generator.
    pub generator: String,
    /// The confidence used.
    pub confidence: f64,
    /// Whole assemblies: good when every measure is. One that fails two counts once.
    /// One that failed for certain counts as failed even if another of its measures is unsolved.
    pub assembly: SimulationCounts,
    /// The measures in the definition's order.
    pub measures: Vec<SimulationMeasureReport>,
    /// The process used for each variable, in the definition's order.
    pub processes: Vec<StudyProcessReport>,
}
