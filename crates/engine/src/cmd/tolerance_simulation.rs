//! `tolerance.study.simulate` (#36593): draws parts from their processes, builds the study's
//! measures from them and counts how the attempts end.
//!
//! Reads the request and writes the reply. The study is read as `tolerance.study.evaluate` reads
//! it; the run is [`solidcraft_feature_tolerance::study::simulation`]'s.

mod pending;

pub(crate) use pending::Pending;
use serde_json::Value;
use solidcraft_feature_tolerance::study::Study;
use solidcraft_feature_tolerance::study::simulation::{GENERATOR, Plan, Simulation, SimulationRefusal, TrialCounts, Values, draw_number};

use super::CommandSpec;
use super::tolerance_study::{Lengths, PPM, Variables, read, refused};
use crate::params::bad;
use crate::schema::tolerance_simulation::{
    SimulationBatch, SimulationCounts, SimulationEffect, SimulationMeasureReport, SimulationReport, SimulationValues, ToleranceSimulationParams,
    ToleranceSimulationReply,
};
use crate::schema::tolerance_study::{StudyDefinition, StudySides};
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
    "definition: as tolerance.study.evaluate takes it; a variable the measures use cannot be limits_only. trials?: 1..=500000 (default 10000), seed?: integer (default 42), confidence?: 0.8..=0.999999 (default 0.95). The same seed gives the same counts, in any order of the variables. One call returns the complete report by default. A host stop returns a cancellation error. \
     To receive progress, start with either progress?: true (native worker or cooperative web calls) or batch?: 1..=1024 (cooperative on any platform). \
     Repeat the inputs with resume: latest token, omitting progress. Only cooperative continuations may set batch. To discard without a verdict, repeat the inputs with cancel: true and omit batch. If the token was lost, omit resume too. \
     → status: running|cancelled, trials, attempted, completed, cancelled, cumulative, batch, measures_reduced, measures_requested, resume?; or status: complete, name?, trials, attempted, completed, cancelled, seed, generator, solver_revision, unit, reduction_order, draw_numbers, shared_effects, convergence, uncertainty, confidence, assembly: counts, measures: [{id, name, required: {lower?, upper?}, counts, below, above, value_count, values?: {mean, std_dev, min, max, p01, p05, p50, p95, p99}}], processes, in mm. \
     counts: {attempts, solved, failed, good, outside, not_assembled, unsolved, good_percent_min, good_percent_max, good_percent_of_solved?, failed_ppm_min, failed_ppm_max, confidence, failed_ppm_at_least, failed_ppm_at_most, one_sided, upper_one_sided_ppm, two_sided_lower_ppm, two_sided_upper_ppm}. \
     Overall rates and failure limits use attempts. good_percent_of_solved uses solved. Each measure's statistics use value_count.",
)];

/// `None` only without a single attempt or for a confidence without limits, which are both refused
/// before a run.
fn counts(counts: &TrialCounts, confidence: f64) -> Option<SimulationCounts> {
    let (good, failed) = (counts.good_share()?, counts.failed_share()?);
    let limits = counts.failure_limits(confidence).ok()?;
    // Keep the historical interval. Also give limits whose tail convention is fixed in advance.
    // For the two-sided interval, split the doubt even when one endpoint is certain.
    let equal = if limits.one_sided { counts.failure_limits(0.5 * (1.0 + confidence)).ok()? } else { limits };
    let upper = if limits.one_sided {
        limits.rate.max
    } else {
        cad_geom::failure_limit::failure_rate_upper(counts.failed() + counts.unsolved, counts.trials(), confidence).ok()?
    };
    Some(SimulationCounts {
        failed: counts.failed(),
        upper_one_sided_ppm: upper * PPM,
        two_sided_lower_ppm: equal.rate.min * PPM,
        two_sided_upper_ppm: equal.rate.max * PPM,
        attempts: counts.trials(),
        solved: counts.good + counts.failed(),
        good: counts.good,
        outside: counts.outside,
        not_assembled: counts.not_assembled,
        unsolved: counts.unsolved,
        good_percent_min: good.min * 100.0,
        good_percent_max: good.max * 100.0,
        good_percent_of_solved: counts.good_share_of_solved().map(|share| share * 100.0),
        failed_ppm_min: failed.min * PPM,
        failed_ppm_max: failed.max * PPM,
        confidence,
        failed_ppm_at_least: limits.rate.min * PPM,
        failed_ppm_at_most: limits.rate.max * PPM,
        one_sided: limits.one_sided,
    })
}

/// A built part supplies a value even if it missed a limit.
fn value_count(counts: &TrialCounts) -> u64 {
    counts.good + counts.outside
}

fn values(values: &Values) -> SimulationValues {
    let Values { mean, sigma, seen, quantiles: [p01, p05, p50, p95, p99] } = *values;
    SimulationValues { mean, std_dev: sigma, min: seen.min, max: seen.max, p01, p05, p50, p95, p99 }
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let options: ToleranceSimulationParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, format!("invalid parameters: {e}")))?;
    let mut plan = Plan::new(options.seed.unwrap_or(DEFAULT_SEED));
    plan.trials = options.trials.unwrap_or(plan.trials);
    plan.confidence = options.confidence.unwrap_or(plan.confidence);

    let definition = p.get("definition").ok_or_else(|| bad(CMD, "missing definition"))?;
    let previous = pending::take(s, &options, definition, plan)?;
    let (study, targets) = read(&options.definition, &mut Lengths::of(s))?;
    let request = pending::Request { definition, study: &study, targets, plan };
    let result = match request.advance(s, previous, &options)? {
        pending::Step::Done(result) => {
            let report = reply(&options.definition, &study, &plan, &result)
                .ok_or_else(|| EngineError::Internal(CMD.to_string(), "a run without counts".to_string()))?;
            ToleranceSimulationReply::Complete(Box::new(report))
        }
        pending::Step::Progress(progress) => ToleranceSimulationReply::Progress(progress),
    };
    serde_json::to_value(result).map_err(|e| EngineError::Internal(CMD.to_string(), e.to_string()))
}

fn simulation_error(why: SimulationRefusal) -> EngineError {
    match why {
        SimulationRefusal::Study(why) => refused(why),
        SimulationRefusal::Cancelled => EngineError::Cancelled(CMD.to_string()),
        why => bad(CMD, why.to_string()),
    }
}

fn batch_counts(counts: TrialCounts) -> SimulationBatch {
    SimulationBatch {
        attempts: counts.trials(),
        good: counts.good,
        outside: counts.outside,
        not_assembled: counts.not_assembled,
        unsolved: counts.unsolved,
    }
}

fn reply(definition: &StudyDefinition, study: &Study, plan: &Plan, result: &Simulation) -> Option<SimulationReport> {
    Some(SimulationReport {
        status: "complete".into(),
        attempted: result.assembly.trials(),
        cancelled: 0,
        unit: "mm".into(),
        solver_revision: "linear-1".into(),
        reduction_order: "trial index ascending, sample moments before sorting each measure".into(),
        draw_numbers: study.variables.iter().map(|v| v.draw_number.unwrap_or_else(|| draw_number(&v.name))).collect(),
        shared_effects: study
            .shared_effects
            .iter()
            .map(|effect| {
                Some(SimulationEffect {
                    name: effect.name.clone(),
                    draw_number: effect.draw_number(),
                    std_dev: effect.std_dev,
                    acts_on: effect
                        .acts_on
                        .iter()
                        .map(|a| Some((definition.variables.get(a.variable)?.id.clone(), a.factor)))
                        .collect::<Option<_>>()?,
                })
            })
            .collect::<Option<_>>()?,
        convergence: result.convergence.iter().copied().map(batch_counts).collect(),
        uncertainty: concat!(
            "Exact binomial limits assume a fixed number of independent, identically distributed trials. ",
            "Use the fixed one-sided upper or equal-tail bounds. Sampling uncertainty excludes model error. ",
            "Observed extrema and percentiles are sample values only.",
        )
        .into(),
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
                    value_count: value_count(&trials.counts),
                    values: trials.values.as_ref().map(values),
                })
            })
            .collect::<Option<Vec<_>>>()?,
        processes: Variables::of(definition, study).processes(),
    })
}

#[cfg(test)]
mod tests {
    use super::{TrialCounts, counts, value_count};

    // Linear equations have no physical assembly constraint. Exercise that outcome at the reply boundary.
    #[test]
    fn a_failure_to_assemble_is_solved_but_an_unknown_outcome_is_not() -> Result<(), &'static str> {
        let mixed = TrialCounts { good: 90, outside: 5, not_assembled: 3, unsolved: 2 };
        let c = counts(&mixed, 0.95).ok_or("missing mixed counts")?;
        assert_eq!((c.attempts, c.solved, value_count(&mixed)), (100, 98, 95));
        assert_eq!(c.good_percent_of_solved, Some(90.0 / 98.0 * 100.0));
        assert_eq!((c.good_percent_min, c.good_percent_max), (90.0, 92.0));
        assert_eq!(c.failed, 8);
        assert!(!c.one_sided);
        assert_eq!(c.two_sided_lower_ppm, c.failed_ppm_at_least);
        assert_eq!(c.two_sided_upper_ppm, c.failed_ppm_at_most);
        assert!(c.upper_one_sided_ppm < c.two_sided_upper_ppm);
        // Invert the binomial tails for all 100 attempts, P(X ≥ 8) = 0.025 and P(X ≤ 10) = 0.025.
        assert!((c.failed_ppm_at_least - 35_171.56).abs() < 0.01);
        assert!((c.failed_ppm_at_most - 176_222.60).abs() < 0.01);

        let unknown = TrialCounts { unsolved: 100, ..TrialCounts::default() };
        let c = counts(&unknown, 0.95).ok_or("missing unsolved counts")?;
        assert_eq!((c.attempts, c.solved, value_count(&unknown)), (100, 0, 0));
        assert_eq!(c.good_percent_of_solved, None);
        assert_eq!((c.failed_ppm_at_least, c.failed_ppm_at_most), (0.0, 1_000_000.0));
        Ok(())
    }
}
