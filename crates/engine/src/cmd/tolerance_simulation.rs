//! `tolerance.study.simulate` (#36593): draws parts from their processes, builds the study's
//! measures from them and counts how the attempts end.
//!
//! Reads the request and writes the reply. The study is read as `tolerance.study.evaluate` reads
//! it; the run is [`solidcraft_feature_tolerance::study::simulation`]'s.

use serde_json::Value;
use solidcraft_feature_tolerance::study::Study;
use solidcraft_feature_tolerance::study::simulation::{GENERATOR, Plan, Simulation, SimulationRefusal, TrialCounts, Values, simulate};

use super::CommandSpec;
use super::tolerance_study::{Checked, Lengths, PPM, Variables, read, refused};
use crate::params::bad;
use crate::schema::tolerance_simulation::{
    SimulationCounts, SimulationMeasureReport, SimulationValues, ToleranceSimulationParams, ToleranceSimulationReply,
};
use crate::schema::tolerance_study::{StudyDefinition, StudySides, StudySourceReport};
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
    "definition: as tolerance.study.evaluate takes it; a variable the measures use cannot be limits_only. trials?: 1..=500000 (default 10000), seed?: integer (default 42), confidence?: 0.8..=0.999999 (default 0.95). The same seed gives the same counts, in any order of the variables. Cancelled: no result. \
     → name?, trials, completed, seed, generator, confidence, assembly: counts, measures: [{id, name, required: {lower?, upper?}, counts, below, above, values?: {mean, std_dev, min, max, p01, p05, p50, p95, p99}}], processes, sources?, in mm; counts: {good, outside, not_assembled, unsolved, good_percent_min, good_percent_max, good_percent_of_solved?, failed_ppm_min, failed_ppm_max, failed_ppm_at_least, failed_ppm_at_most, one_sided}",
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
        good_percent_of_solved: counts.good_share_of_solved().map(|share| share * 100.0),
        failed_ppm_min: failed.min * PPM,
        failed_ppm_max: failed.max * PPM,
        failed_ppm_at_least: limits.rate.min * PPM,
        failed_ppm_at_most: limits.rate.max * PPM,
        one_sided: limits.one_sided,
    })
}

fn values(values: &Values) -> SimulationValues {
    let Values { mean, sigma, seen, quantiles: [p01, p05, p50, p95, p99] } = *values;
    SimulationValues { mean, std_dev: sigma, min: seen.min, max: seen.max, p01, p05, p50, p95, p99 }
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let ToleranceSimulationParams { definition, trials, seed, confidence } =
        serde_json::from_value(p.clone()).map_err(|e| bad(CMD, format!("invalid parameters: {e}")))?;
    let Checked { study, sources, .. } = read(&definition, &mut Lengths::of(s))?;
    let mut plan = Plan::new(seed.unwrap_or(DEFAULT_SEED));
    plan.trials = trials.unwrap_or(plan.trials);
    plan.confidence = confidence.unwrap_or(plan.confidence);

    let result = simulate(&study, &plan, &solidcraft_doc::progress::cancelled).map_err(|why| match why {
        SimulationRefusal::Study(why) => refused(why),
        SimulationRefusal::Cancelled => EngineError::Cancelled(CMD.to_string()),
        why => bad(CMD, why.to_string()),
    })?;
    let reply = reply(&definition, &study, sources, &plan, &result)
        .ok_or_else(|| EngineError::Internal(CMD.to_string(), "a run without counts".to_string()))?;
    serde_json::to_value(reply).map_err(|e| EngineError::Internal(CMD.to_string(), e.to_string()))
}

fn reply(
    definition: &StudyDefinition,
    study: &Study,
    sources: Vec<StudySourceReport>,
    plan: &Plan,
    result: &Simulation,
) -> Option<ToleranceSimulationReply> {
    Some(ToleranceSimulationReply {
        name: definition.name.clone(),
        trials: plan.trials,
        completed: result.assembly.trials(),
        seed: plan.seed,
        generator: GENERATOR.to_string(),
        confidence: plan.confidence,
        assembly: counts(&result.assembly, plan.confidence)?,
        measures: definition
            .measures
            .iter()
            .zip(&study.closing_dimensions)
            .zip(&result.closing_dimensions)
            .map(|((input, dimension), trials)| {
                Some(SimulationMeasureReport {
                    id: input.id.clone(),
                    name: dimension.name.clone(),
                    required: dimension.requirement.map(|r| StudySides { lower: r.min, upper: r.max }).unwrap_or_default(),
                    counts: counts(&trials.counts, plan.confidence)?,
                    below: trials.below,
                    above: trials.above,
                    values: trials.values.as_ref().map(values),
                })
            })
            .collect::<Option<Vec<_>>>()?,
        processes: Variables::of(definition, study).processes(),
        sources,
    })
}
