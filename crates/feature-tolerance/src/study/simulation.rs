//! A repeatable simulation of a study: draws parts from their processes, builds every closing
//! dimension from them and counts how the attempts end.
//!
//! A draw depends on the seed, the variable's place in the study and the attempt's number only, so
//! the same seed gives the same counts however the attempts are split into batches.

use cad_geom::process_spread::{Draws, ProcessKind};
use cad_geom::trial_counts::RunningSpread;
pub use cad_geom::trial_counts::{RateRange, TrialCounts};
use thiserror::Error;

use super::shared_effect::Shared;
use super::{Closing, EquationKind, Limit, Requirement, Spread, Study, StudyRefusal, Unbuilt, row};

/// Attempts of a run that does not say.
pub const DEFAULT_TRIALS: u64 = 10_000;
/// Most attempts of one run.
pub const MAX_TRIALS: u64 = 1_000_000;
/// One-sided confidence of the failure limits when a run does not say.
pub const DEFAULT_CONFIDENCE: f64 = 0.95;
/// Most attempts between two looks at whether to stop.
const MAX_BATCH: usize = 1024;
/// Most steps of one run, about a few seconds; [`EquationKind::steps`] says what a step is.
const MAX_STEPS: u64 = 2_000_000_000;
/// Steps one draw takes.
const DRAW_STEPS: u64 = 20;

/// What to simulate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plan {
    pub trials: u64,
    pub seed: u64,
    /// One-sided confidence of the failure limits.
    pub confidence: f64,
    /// The share of failed assemblies, 0 to 1, that is still acceptable. Without one a run counts
    /// and judges nothing.
    pub max_failure_rate: Option<f64>,
    /// Attempts between two looks at whether to stop. It changes no result.
    pub batch: usize,
}

impl Plan {
    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self { trials: DEFAULT_TRIALS, seed, confidence: DEFAULT_CONFIDENCE, max_failure_rate: None, batch: MAX_BATCH }
    }
}

/// Why a simulation is refused.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum SimulationRefusal {
    #[error(transparent)]
    Study(#[from] StudyRefusal),
    #[error("`trials` must be 1 to {MAX_TRIALS}")]
    Trials,
    #[error("`trials`: a study of this size takes at most {most}")]
    TooMuchWork { most: u64 },
    #[error("`confidence` must be at least 0.5 and at most 0.999999")]
    Confidence,
    #[error("the accepted failure rate must be above 0 and below 1")]
    Target,
    #[error("an accepted failure rate needs a closing dimension with a `requirement`")]
    NothingToJudge,
    #[error("{}: only its limits are known, so no parts can be drawn: give it a `process`", row("variables", *.index, .name))]
    NoProcess { index: usize, name: String },
    #[error("{}: nobody knows how often its mean is where in its drift, so no parts can be drawn: leave the drift out and give the `mean` to try", row("variables", *.index, .name))]
    Drifts { index: usize, name: String },
}

/// What a run says about the accepted failure rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Even the highest failure rate the counts leave possible is accepted.
    Pass,
    /// Even the lowest one is not.
    Fail,
    /// The counts leave both possible; more attempts may tell.
    Undecided,
    /// The run was stopped. It says nothing, however good its counts look.
    Cancelled,
}

/// The attempts of one closing dimension.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ClosingTrials {
    pub counts: TrialCounts,
    /// Of `counts.outside`: below the requirement's minimum.
    pub below: u64,
    /// Of `counts.outside`: above the requirement's maximum.
    pub above: u64,
    /// The values that were built, good or not.
    pub values: RunningSpread,
}

/// The result of a run.
#[derive(Debug, Clone, PartialEq)]
pub struct Simulation {
    /// The run was asked to stop.
    pub cancelled: bool,
    /// Whole assemblies: good when every closing dimension is. One that failed for certain counts
    /// as failed even if another of its dimensions is unsolved.
    pub assembly: TrialCounts,
    pub closing_dimensions: Vec<ClosingTrials>,
    /// `None` without an accepted failure rate, unless the run was cancelled.
    pub verdict: Option<Verdict>,
}

/// How one attempt at a closing dimension ended.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Attempt {
    Good(f64),
    Outside(f64, Limit),
    Unbuilt(Unbuilt),
}

/// Runs `plan` on `study`. `stop` is asked before each batch and after the last one.
pub fn simulate(study: &Study, plan: &Plan, stop: &dyn Fn() -> bool) -> Result<Simulation, SimulationRefusal> {
    if !(1..=MAX_TRIALS).contains(&plan.trials) {
        return Err(SimulationRefusal::Trials);
    }
    if !(0.5..=0.999_999).contains(&plan.confidence) {
        return Err(SimulationRefusal::Confidence);
    }
    super::check(study)?;
    if let Some(rate) = plan.max_failure_rate {
        if !(rate > 0.0 && rate < 1.0) {
            return Err(SimulationRefusal::Target);
        }
        if study.closing_dimensions.iter().all(|d| d.requirement.is_none()) {
            return Err(SimulationRefusal::NothingToJudge);
        }
    }
    let closings = study
        .closing_dimensions
        .iter()
        .enumerate()
        .map(|(index, d)| d.equation.closing(&study.variables).map_err(|why| StudyRefusal::Closing { index, name: d.name.clone(), why }))
        .collect::<Result<Vec<_>, _>>()?;
    let drawn = drawn(study, &closings)?;
    let causes = causes(study, &drawn.iter().map(|(index, _)| *index).collect::<Vec<_>>());

    let build_steps: u64 = study.closing_dimensions.iter().map(|d| d.equation.steps() as u64).sum();
    let steps = (drawn.len() as u64 * DRAW_STEPS)
        .saturating_add(causes.iter().map(|c| DRAW_STEPS + c.moves.len() as u64).sum())
        .saturating_add(build_steps)
        .max(1);
    let most = (MAX_STEPS / steps).max(1);
    if plan.trials > most {
        return Err(SimulationRefusal::TooMuchWork { most });
    }

    let run = run(plan, &drawn, &causes, study.variables.iter().map(|v| v.nominal).collect(), closings.len(), stop, &|sizes, attempts| {
        for ((attempt, dimension), closing) in attempts.iter_mut().zip(&study.closing_dimensions).zip(&closings) {
            *attempt = match dimension.equation.value(sizes) {
                Ok(value) => judge(value, dimension.requirement, closing.rounding),
                Err(why) => Attempt::Unbuilt(why),
            };
        }
    });
    Ok(run)
}

/// The variables the closing dimensions use, with their processes. What shared effects add is taken
/// out of the spreads; [`causes`] draws it.
fn drawn(study: &Study, closings: &[Closing]) -> Result<Vec<(usize, Spread)>, SimulationRefusal> {
    let shared = Shared::of(study)?;
    let mut used: Vec<usize> = closings.iter().flat_map(|c| c.influences.iter().map(|i| i.variable)).collect();
    used.sort_unstable();
    used.dedup();
    used.into_iter()
        .filter_map(|index| Some((index, study.variables.get(index)?)))
        .map(|(index, variable)| {
            let refused = |why| StudyRefusal::Variable { index, name: variable.name.clone(), why: super::VariableRefusal::Process(why) };
            let spread = variable.spread().map_err(refused)?;
            let spread = spread.ok_or_else(|| SimulationRefusal::NoProcess { index, name: variable.name.clone() })?;
            if spread.drift > 0.0 {
                return Err(SimulationRefusal::Drifts { index, name: variable.name.clone() });
            }
            Ok((index, Spread { sigma: shared.own(index, spread.sigma), ..spread }))
        })
        .collect()
}

/// A shared effect to draw once an attempt.
struct Cause {
    /// Its column of draws, apart from the variables'.
    column: u32,
    /// The variables it moves, with how far for each standard deviation of it.
    moves: Vec<(usize, f64)>,
}

/// The first shared effect's column; variables have those from 0.
const FIRST_CAUSE: u32 = 1 << 31;

/// The shared effects that act on a variable in `used`, which is ascending.
fn causes(study: &Study, used: &[usize]) -> Vec<Cause> {
    let causes = study.shared_effects.iter().zip(FIRST_CAUSE..).map(|(effect, column)| {
        let acts = effect.acts_on.iter().filter(|a| used.binary_search(&a.variable).is_ok());
        Cause { column, moves: acts.map(|a| (a.variable, a.factor * effect.sigma)).collect() }
    });
    causes.filter(|cause| !cause.moves.is_empty()).collect()
}

/// Reaching a limit meets it, also where rounding puts the value a hair past it.
fn judge(value: f64, requirement: Option<Requirement>, rounding: f64) -> Attempt {
    let Some(Requirement { min, max }) = requirement else { return Attempt::Good(value) };
    let room = |limit: f64| rounding + limit.abs() * f64::EPSILON;
    if min.is_some_and(|min| min - value > room(min)) {
        Attempt::Outside(value, Limit::Lower)
    } else if max.is_some_and(|max| value - max > room(max)) {
        Attempt::Outside(value, Limit::Upper)
    } else {
        Attempt::Good(value)
    }
}

/// Draws the sizes of each attempt into `sizes`, has `build` say how each closing dimension ended,
/// and counts.
fn run(
    plan: &Plan,
    drawn: &[(usize, Spread)],
    causes: &[Cause],
    mut sizes: Vec<f64>,
    closing_dimensions: usize,
    stop: &dyn Fn() -> bool,
    build: &dyn Fn(&[f64], &mut [Attempt]),
) -> Simulation {
    let draws = Draws::new(plan.seed);
    let batch = plan.batch.clamp(1, MAX_BATCH);
    let mut columns = vec![vec![0.0; batch]; drawn.len()];
    let mut cause_columns = vec![vec![0.0; batch]; causes.len()];
    let mut attempts = vec![Attempt::Unbuilt(Unbuilt::Unsolved); closing_dimensions];
    let mut result = Simulation {
        cancelled: false,
        assembly: TrialCounts::default(),
        closing_dimensions: vec![ClosingTrials::default(); closing_dimensions],
        verdict: None,
    };
    let mut first = 0;
    while first < plan.trials && !stop() {
        // At most `batch`, so it fits a usize.
        let count = (plan.trials - first).min(batch as u64) as usize;
        for ((variable, spread), column) in drawn.iter().zip(&mut columns) {
            draws.fill(spread.kind, *variable as u32, first, column);
        }
        for (cause, column) in causes.iter().zip(&mut cause_columns) {
            draws.fill(ProcessKind::Normal, cause.column, first, column);
        }
        for trial in 0..count {
            for ((variable, spread), column) in drawn.iter().zip(&columns) {
                if let (Some(size), Some(draw)) = (sizes.get_mut(*variable), column.get(trial)) {
                    *size = spread.mean + spread.sigma * draw;
                }
            }
            for (cause, column) in causes.iter().zip(&cause_columns) {
                for (variable, by) in &cause.moves {
                    if let (Some(size), Some(draw)) = (sizes.get_mut(*variable), column.get(trial)) {
                        *size += by * draw;
                    }
                }
            }
            build(&sizes, &mut attempts);
            count_attempts(&attempts, &mut result);
        }
        first += count as u64;
    }
    // A stop that comes in during the last batch counts too: whoever stopped a run gets no verdict.
    result.cancelled = first < plan.trials || stop();
    result.verdict = verdict(plan, &result);
    result
}

fn count_attempts(attempts: &[Attempt], result: &mut Simulation) {
    let (mut outside, mut not_assembled, mut unsolved) = (false, false, false);
    for (attempt, trials) in attempts.iter().zip(&mut result.closing_dimensions) {
        match *attempt {
            Attempt::Good(value) => {
                trials.counts.good += 1;
                trials.values.add(value);
            }
            Attempt::Outside(value, limit) => {
                trials.counts.outside += 1;
                match limit {
                    Limit::Lower => trials.below += 1,
                    Limit::Upper => trials.above += 1,
                }
                trials.values.add(value);
                outside = true;
            }
            Attempt::Unbuilt(Unbuilt::NotAssembled) => {
                trials.counts.not_assembled += 1;
                not_assembled = true;
            }
            Attempt::Unbuilt(Unbuilt::Unsolved) => {
                trials.counts.unsolved += 1;
                unsolved = true;
            }
        }
    }
    let assembly = &mut result.assembly;
    let counter = if not_assembled {
        &mut assembly.not_assembled
    } else if outside {
        &mut assembly.outside
    } else if unsolved {
        &mut assembly.unsolved
    } else {
        &mut assembly.good
    };
    *counter += 1;
}

fn verdict(plan: &Plan, result: &Simulation) -> Option<Verdict> {
    if result.cancelled {
        return Some(Verdict::Cancelled);
    }
    let accepted = plan.max_failure_rate?;
    // The plan was checked, so there are limits; without them nothing is proved.
    let Ok(possible) = result.assembly.failure_limits(plan.confidence) else { return Some(Verdict::Undecided) };
    Some(if possible.max <= accepted {
        Verdict::Pass
    } else if possible.min > accepted {
        Verdict::Fail
    } else {
        Verdict::Undecided
    })
}

#[cfg(test)]
#[path = "simulation_tests.rs"]
mod tests;
