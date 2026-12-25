//! `tolerance.study.simulate` (#36593): draws parts from their processes, builds the study's closing
//! dimensions from them and counts how the attempts end.
//!
//! Reads the request and writes the reply. The study is read as `tolerance.study.evaluate` reads
//! it; the run is [`solidcraft_feature_tolerance::study::simulation`]'s.

use serde_json::Value;
use solidcraft_feature_tolerance::study::simulation::{ClosingTrials, Plan, Simulation, SimulationRefusal, TrialCounts, Verdict, simulate};

use super::CommandSpec;
use super::tolerance_study::{PPM, process_report, read_shared_effects, read_study, refused};
use crate::params::bad;
use crate::schema::tolerance_simulation::{
    SimulationClosingReport, SimulationCounts, SimulationValues, SimulationVerdict, ToleranceSimulationParams, ToleranceSimulationReply,
};
use crate::schema::tolerance_study::StudyRequirement;
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CMD: &str = "tolerance.study.simulate";

/// `inspect.tolerance_stack`'s, so that both repeat a run without being told a seed.
const DEFAULT_SEED: u64 = 42;

const CONTRACT: TypedContract<ToleranceSimulationParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(
    CMD,
    "Simulate Tolerance Study",
    crate::checked!("tolerance.study.simulate", run),
)
.icon("measure")
.noundo()
.read_only()
.contract(&CONTRACT)
.output(output_schema_for::<ToleranceSimulationReply>)
.params(
    "variables, closing_dimensions, shared_effects?: as tolerance.study.evaluate takes them; each variable used needs a process of kind normal or bounded. trials?: 1..=1000000 (default 10000), seed?: integer (default 42), confidence?: 0.5..=0.999999, one-sided (default 0.95), max_failure_ppm?: accepted failures in a million, asks for a verdict. The same seed gives the same counts. \
     → trials, seed, confidence, max_failure_ppm?, verdict?: pass|fail|undecided, assembly: counts, closing_dimensions: [{name, requirement?, counts, below, above, values?: {mean, sigma, min, max}}], processes; counts: {good, outside, not_assembled, unsolved, good_percent_min, good_percent_max, failed_ppm_min, failed_ppm_max, failed_ppm_at_least, failed_ppm_at_most}",
)];

/// `None` only without a single attempt or for a confidence without limits, which are both refused
/// before a run.
fn counts(counts: &TrialCounts, confidence: f64) -> Option<SimulationCounts> {
    let (good, failed) = (counts.good_share()?, counts.failed_share()?);
    let limits = counts.failure_limits(confidence).ok()?;
    Some(SimulationCounts {
        good: counts.good,
        outside: counts.outside,
        not_assembled: counts.not_assembled,
        unsolved: counts.unsolved,
        good_percent_min: good.min * 100.0,
        good_percent_max: good.max * 100.0,
        failed_ppm_min: failed.min * PPM,
        failed_ppm_max: failed.max * PPM,
        failed_ppm_at_least: limits.min * PPM,
        failed_ppm_at_most: limits.max * PPM,
    })
}

fn values(trials: &ClosingTrials) -> Option<SimulationValues> {
    let ((mean, sigma), (min, max)) = (trials.values.mean_and_sigma()?, trials.values.ends()?);
    Some(SimulationValues { mean, sigma, min, max })
}

fn verdict(verdict: Verdict) -> Option<SimulationVerdict> {
    match verdict {
        Verdict::Pass => Some(SimulationVerdict::Pass),
        Verdict::Fail => Some(SimulationVerdict::Fail),
        Verdict::Undecided => Some(SimulationVerdict::Undecided),
        // Answered with an error, never with a reply.
        Verdict::Cancelled => None,
    }
}

fn run(_: &mut Session, p: &Value) -> Result<Value> {
    let params: ToleranceSimulationParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, format!("invalid parameters: {e}")))?;
    let mut study = read_study(&params.variables, &params.closing_dimensions)?;
    study.shared_effects = read_shared_effects(&params.shared_effects, &study.variables)?;
    let mut plan = Plan::new(params.seed.unwrap_or(DEFAULT_SEED));
    plan.trials = params.trials.unwrap_or(plan.trials);
    plan.confidence = params.confidence.unwrap_or(plan.confidence);
    plan.max_failure_rate = params.max_failure_ppm.map(|ppm| ppm / PPM);

    let result = simulate(&study, &plan, &solidcraft_doc::progress::cancelled).map_err(|why| match why {
        SimulationRefusal::Study(why) => refused(why),
        SimulationRefusal::Target => bad(CMD, "`max_failure_ppm` must be above 0 and below 1000000"),
        SimulationRefusal::NothingToJudge => bad(CMD, "`max_failure_ppm` needs a closing dimension with a `requirement`"),
        why => bad(CMD, why.to_string()),
    })?;
    if result.cancelled {
        return Err(EngineError::Cancelled(CMD.to_string()));
    }
    let reply = reply(&study, &plan, &params, &result).ok_or_else(|| EngineError::Internal(CMD.to_string(), "a run without counts".to_string()))?;
    serde_json::to_value(reply).map_err(|e| EngineError::Internal(CMD.to_string(), e.to_string()))
}

fn reply(
    study: &solidcraft_feature_tolerance::study::Study,
    plan: &Plan,
    params: &ToleranceSimulationParams,
    result: &Simulation,
) -> Option<ToleranceSimulationReply> {
    Some(ToleranceSimulationReply {
        trials: result.assembly.trials(),
        seed: plan.seed,
        confidence: plan.confidence,
        max_failure_ppm: params.max_failure_ppm,
        verdict: result.verdict.and_then(verdict),
        assembly: counts(&result.assembly, plan.confidence)?,
        closing_dimensions: study
            .closing_dimensions
            .iter()
            .zip(&result.closing_dimensions)
            .map(|(dimension, trials)| {
                Some(SimulationClosingReport {
                    name: dimension.name.clone(),
                    requirement: dimension.requirement.map(|r| StudyRequirement { min: r.min, max: r.max }),
                    counts: counts(&trials.counts, plan.confidence)?,
                    below: trials.below,
                    above: trials.above,
                    values: values(trials),
                })
            })
            .collect::<Option<Vec<_>>>()?,
        processes: study.variables.iter().filter_map(process_report).collect(),
        param_warnings: Vec::new(),
    })
}
