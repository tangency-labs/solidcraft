//! Contract and reply types for `tolerance.study.simulate` in `cmd/tolerance_simulation.rs` (#36593).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::tolerance_study::{StudyDefinition, StudyProcessReport, StudySides, StudySourceReport};

/// `tolerance.study.simulate`: draws parts from their processes, builds the measures from them and counts how the attempts end. The same request gives the same reply.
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
    /// lower end is 0. Otherwise each end has half of the doubt. As this is chosen after counting,
    /// the range holds the true rate a little less often than `confidence` says: at 300 in a million,
    /// 10000 trials and 0.95 in 93.8 % of runs.
    pub one_sided: bool,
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
    /// Absent when no attempt could be built.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub values: Option<SimulationValues>,
}

/// `tolerance.study.simulate`'s reply. A cancelled run is refused and has none.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ToleranceSimulationReply {
    /// The definition's name. Absent when it has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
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
    /// Whole assemblies: good when every measure is. One that fails two counts once.
    /// One that failed for certain counts as failed even if another of its measures is unsolved.
    pub assembly: SimulationCounts,
    /// The measures in the definition's order.
    pub measures: Vec<SimulationMeasureReport>,
    /// The process used for each variable, in the definition's order.
    pub processes: Vec<StudyProcessReport>,
    /// What each variable linked to a drawing dimension took from it, in the definition's order. Absent
    /// when none is.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<StudySourceReport>,
}
