//! A repeatable simulation of a study: draws parts from their processes, builds every closing
//! dimension from them and counts how the attempts end.
//!
//! The seed, [draw number](super::Variable::draw_number) and attempt number fix each independent
//! draw. With the same correlation group and entries, changing batch size, reordering variables
//! or adding a variable outside the group preserves the sampled parts. Adding a group member
//! can change which draws the factor mixes, even if the new member is uncorrelated.

use std::collections::{BTreeMap, BTreeSet};

use cad_geom::process_spread::{Draws, ProcessKind};
use cad_geom::scatter::{mean_and_std_dev, quantile};
pub use cad_geom::trial_counts::{FailureLimits, RateRange, TrialCounts};
use thiserror::Error;

use super::correlation::Group;
use super::shared_effect::Shared;
use super::{Closing, ClosingRefusal, EquationKind, Limit, Range, Requirement, Spread, Study, StudyRefusal, Unbuilt, effect, row};

/// Attempts of a run that does not say.
pub const DEFAULT_TRIALS: u64 = 10_000;
/// Most attempts of one run.
pub const MAX_TRIALS: u64 = 500_000;
/// Names how parts are drawn. It changes when the same seed would draw other parts.
pub const GENERATOR: &str = "splitmix64-by-draw-number-1";
/// The quantiles a run reports.
pub const QUANTILES: [f64; 5] = [0.01, 0.05, 0.5, 0.95, 0.99];
/// Confidence of the failure limits when a run does not say.
pub const DEFAULT_CONFIDENCE: f64 = 0.95;
/// The lowest and the highest confidence a run takes. Which ends of the range share the doubt is chosen
/// after counting, which costs little at a high confidence and much at a low one.
const CONFIDENCE: std::ops::RangeInclusive<f64> = 0.8..=0.999_999;
/// Most attempts between two looks at whether to stop.
const MAX_BATCH: usize = 1024;
/// Most steps of one run, about a few seconds; [`EquationKind::steps`] says what a step is.
const MAX_STEPS: u64 = 2_000_000_000;
/// Most closing dimension values one run keeps for its quantiles, 8 bytes each.
const MAX_VALUES: u64 = 8_000_000;
/// Steps one draw takes.
const DRAW_STEPS: u64 = 20;

/// The draw number made from an id or a name (FNV-1a), so that a variable's place never matters.
#[must_use]
pub fn draw_number(id: &str) -> u32 {
    id.bytes().fold(0x811C_9DC5, |hash: u32, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193))
}

/// What to simulate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plan {
    pub trials: u64,
    pub seed: u64,
    /// Confidence of the failure limits.
    pub confidence: f64,
    /// Attempts between two looks at whether to stop. It changes no result.
    pub batch: usize,
}

impl Plan {
    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self { trials: DEFAULT_TRIALS, seed, confidence: DEFAULT_CONFIDENCE, batch: MAX_BATCH }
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
    #[error("`confidence` must be at least 0.8 and at most 0.999999")]
    Confidence,
    #[error("{}: draws the same random values as row {}: give one of them another `draw_number`", row(*.index, .name), .first + 1)]
    SharedDraws { index: usize, name: String, first: usize },
    #[error("{}: draws the same random values as {other}: give it another `name`", effect(*.index, .name))]
    EffectDraws { index: usize, name: String, other: String },
    /// It has no result, however far it got.
    #[error("cancelled")]
    Cancelled,
    #[error("{}: only its limits are known, so no parts can be drawn: give it another `process`", row(*.index, .name))]
    NoProcess { index: usize, name: String },
}

/// The attempts of one closing dimension.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClosingTrials {
    pub counts: TrialCounts,
    /// Of `counts.outside`: below the requirement's minimum.
    pub below: u64,
    /// Of `counts.outside`: above the requirement's maximum.
    pub above: u64,
    /// `None` when nothing could be built.
    pub values: Option<Values>,
}

/// The values a closing dimension took, good or not.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Values {
    pub mean: f64,
    /// The standard deviation of the sample.
    pub sigma: f64,
    /// The smallest and the largest value seen, which are no limits.
    pub seen: Range,
    /// The values at [`QUANTILES`].
    pub quantiles: [f64; QUANTILES.len()],
}

impl Values {
    fn of(mut values: Vec<f64>) -> Option<Self> {
        let (mean, sigma) = mean_and_std_dev(&values);
        values.sort_by(f64::total_cmp);
        let seen = Range { min: *values.first()?, max: *values.last()? };
        Some(Self { mean, sigma, seen, quantiles: QUANTILES.map(|q| quantile(&values, q)) })
    }
}

/// The result of a run that was not cancelled.
#[derive(Debug, Clone, PartialEq)]
pub struct Simulation {
    /// Whole assemblies: good when every closing dimension is. One that fails two counts once, and
    /// one that failed for certain counts as failed even if another of its dimensions is unsolved.
    pub assembly: TrialCounts,
    pub closing_dimensions: Vec<ClosingTrials>,
}

/// How one attempt at a closing dimension ended.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Attempt {
    Good(f64),
    Outside(f64, Limit),
    Unbuilt(Unbuilt),
}

/// Runs `plan` on `study`. `stop` is asked before each batch and after each closing dimension's values
/// are summed up.
pub fn simulate(study: &Study, plan: &Plan, stop: &dyn Fn() -> bool) -> Result<Simulation, SimulationRefusal> {
    if !(1..=MAX_TRIALS).contains(&plan.trials) {
        return Err(SimulationRefusal::Trials);
    }
    if !CONFIDENCE.contains(&plan.confidence) {
        return Err(SimulationRefusal::Confidence);
    }
    super::check(study)?;
    let closings = study
        .closing_dimensions
        .iter()
        .enumerate()
        .map(|(index, d)| d.equation.closing(&study.variables).map_err(|why| StudyRefusal::Closing { index, name: d.name.clone(), why }))
        .collect::<Result<Vec<_>, _>>()?;
    let drawn = drawn(study, &closings)?;
    let causes = causes(study, &drawn.rows)?;

    let build_steps: u64 = study.closing_dimensions.iter().map(|d| d.equation.steps() as u64).sum();
    let mixing = drawn.group.as_ref().map_or(0, |g| g.members.len() * g.factor.sources());
    let steps = (drawn.rows.len() as u64 * DRAW_STEPS)
        .saturating_add(mixing as u64)
        .saturating_add(causes.iter().map(|c| DRAW_STEPS + c.moves.len() as u64).sum())
        .saturating_add(build_steps)
        .max(1);
    // Counts are bounded by the study's own limits, so there is always at least one.
    let most = (MAX_STEPS / steps).min(MAX_VALUES / closings.len().max(1) as u64);
    if plan.trials > most {
        return Err(SimulationRefusal::TooMuchWork { most });
    }

    let measures: Vec<_> =
        study.closing_dimensions.iter().zip(&closings).map(|(d, c)| (d.equation.for_trials(c), d.requirement, c.rounding)).collect();
    let result = run(plan, &drawn, &causes, study.variables.iter().map(|v| v.nominal).collect(), closings.len(), stop, &|sizes, attempts| {
        for (attempt, (equation, requirement, rounding)) in attempts.iter_mut().zip(&measures) {
            *attempt = match equation.value(sizes) {
                Ok(value) => judge(value, *requirement, *rounding),
                Err(why) => Attempt::Unbuilt(why),
            };
        }
    })?;
    // The sum of many large values, or of their squares, can pass a double although each one does not.
    let overflowed = |trials: &ClosingTrials| trials.values.is_some_and(|v| !(v.mean.is_finite() && v.sigma.is_finite()));
    if let Some((index, dimension)) =
        result.closing_dimensions.iter().zip(&study.closing_dimensions).enumerate().find_map(|(i, (t, d))| overflowed(t).then_some((i, d)))
    {
        return Err(StudyRefusal::Closing { index, name: dimension.name.clone(), why: ClosingRefusal::Overflow }.into());
    }
    Ok(result)
}

/// A variable to draw.
struct Drawn {
    /// Its index in the study.
    variable: usize,
    column: u32,
    spread: Spread,
}

/// Group members come first, in factor order, even those absent from an equation.
/// Otherwise adding a measure could change the random parts of an earlier one.
#[derive(Default)]
struct Sampling {
    rows: Vec<Drawn>,
    group: Option<Group>,
}

/// The variables that move a closing dimension, with their processes. One that cancels in each of them
/// needs none. What shared effects add is taken out of the spreads; [`causes`] draws it.
fn drawn(study: &Study, closings: &[Closing]) -> Result<Sampling, SimulationRefusal> {
    let shared = Shared::of(study)?;
    let moving = closings.iter().flat_map(|c| &c.influences).filter(|i| i.sensitivity != 0.0);
    let mut used: BTreeSet<usize> = moving.map(|i| i.variable).collect();
    let members = shared.group.as_ref().map_or(&[][..], |g| g.members.as_slice());
    for index in members {
        used.remove(index);
    }
    let mut columns = BTreeMap::new();
    let mut drawn = Vec::with_capacity(members.len() + used.len());
    for (index, variable) in members.iter().copied().chain(used).filter_map(|index| Some((index, study.variables.get(index)?))) {
        let name = || variable.name.clone();
        let refused = |why| StudyRefusal::Variable { index, name: name(), why: super::VariableRefusal::Process(why) };
        let spread = variable.spread().map_err(refused)?.ok_or_else(|| SimulationRefusal::NoProcess { index, name: name() })?;
        let column = variable.draw_number.unwrap_or_else(|| draw_number(&variable.name));
        if let Some(first) = columns.insert(column, index) {
            return Err(SimulationRefusal::SharedDraws { index, name: name(), first });
        }
        let spread = Spread { sigma: shared.own(index, spread.sigma), ..spread };
        drawn.push(Drawn { variable: index, column, spread });
    }
    Ok(Sampling { rows: drawn, group: shared.group })
}

/// A shared effect to draw once an attempt.
struct Cause {
    column: u32,
    /// The variables it moves, with how far for each standard deviation of it.
    moves: Vec<(usize, f64)>,
}

/// The shared effects that act on a drawn variable.
fn causes(study: &Study, drawn: &[Drawn]) -> Result<Vec<Cause>, SimulationRefusal> {
    let used: BTreeSet<usize> = drawn.iter().map(|d| d.variable).collect();
    // Who draws from each column, as messages name it.
    let name = |index: usize| study.variables.get(index).map_or("", |v| v.name.as_str());
    let mut columns: BTreeMap<u32, String> = drawn.iter().map(|d| (d.column, row(d.variable, name(d.variable)))).collect();
    let mut causes = Vec::new();
    for (index, shared) in study.shared_effects.iter().enumerate() {
        let acts = shared.acts_on.iter().filter(|a| used.contains(&a.variable));
        let moves: Vec<_> = acts.map(|a| (a.variable, a.factor * shared.std_dev)).collect();
        if moves.is_empty() {
            continue;
        }
        let column = shared.draw_number();
        if let Some(other) = columns.insert(column, effect(index, &shared.name)) {
            return Err(SimulationRefusal::EffectDraws { index, name: shared.name.clone(), other });
        }
        causes.push(Cause { column, moves });
    }
    Ok(causes)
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
    sampling: &Sampling,
    causes: &[Cause],
    mut sizes: Vec<f64>,
    closing_dimensions: usize,
    stop: &dyn Fn() -> bool,
    build: &dyn Fn(&[f64], &mut [Attempt]),
) -> Result<Simulation, SimulationRefusal> {
    let draws = Draws::new(plan.seed);
    let batch = plan.batch.clamp(1, MAX_BATCH);
    let Sampling { rows: drawn, group } = sampling;
    let mut independent = vec![0.0; group.as_ref().map_or(0, |g| g.factor.sources())];
    let mut joint = vec![0.0; group.as_ref().map_or(0, |g| g.members.len())];
    let mut columns = vec![vec![0.0; batch]; drawn.len()];
    let mut cause_columns = vec![vec![0.0; batch]; causes.len()];
    let mut attempts = vec![Attempt::Unbuilt(Unbuilt::Unsolved); closing_dimensions];
    let mut values = vec![Vec::new(); closing_dimensions];
    let mut result = Simulation { assembly: TrialCounts::default(), closing_dimensions: vec![ClosingTrials::default(); closing_dimensions] };
    let mut first = 0;
    while first < plan.trials {
        if stop() {
            return Err(SimulationRefusal::Cancelled);
        }
        // At most `batch`, so it fits a usize.
        let count = (plan.trials - first).min(batch as u64) as usize;
        for (i, (one, column)) in drawn.iter().zip(&mut columns).enumerate() {
            if (independent.len()..joint.len()).contains(&i) {
                continue; // Singular matrix: fewer independent draws than rows.
            }
            draws.fill(one.spread.kind, one.column, first, column);
        }
        for (cause, column) in causes.iter().zip(&mut cause_columns) {
            draws.fill(ProcessKind::Normal, cause.column, first, column);
        }
        for trial in 0..count {
            if let Some(group) = group {
                for (value, column) in independent.iter_mut().zip(&columns) {
                    if let Some(&draw) = column.get(trial) {
                        *value = draw;
                    }
                }
                group.factor.correlate(&independent, &mut joint).map_err(|why| StudyRefusal::Correlation(why.to_string()))?;
                for (&value, column) in joint.iter().zip(&mut columns) {
                    if let Some(draw) = column.get_mut(trial) {
                        *draw = value;
                    }
                }
            }
            for (one, column) in drawn.iter().zip(&columns) {
                if let (Some(size), Some(draw)) = (sizes.get_mut(one.variable), column.get(trial)) {
                    *size = one.spread.mean + one.spread.sigma * draw;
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
            count_attempts(&attempts, &mut result, &mut values);
        }
        first += count as u64;
    }
    // Whoever stopped a run gets no result, also when the stop came in during the last batch or while
    // the values, up to MAX_VALUES of them, are sorted. A study has at least one closing dimension.
    for (trials, values) in result.closing_dimensions.iter_mut().zip(values) {
        trials.values = Values::of(values);
        if stop() {
            return Err(SimulationRefusal::Cancelled);
        }
    }
    Ok(result)
}

fn count_attempts(attempts: &[Attempt], result: &mut Simulation, values: &mut [Vec<f64>]) {
    let (mut outside, mut not_assembled, mut unsolved) = (false, false, false);
    for ((attempt, trials), values) in attempts.iter().zip(&mut result.closing_dimensions).zip(values) {
        match *attempt {
            Attempt::Good(value) => {
                trials.counts.good += 1;
                values.push(value);
            }
            Attempt::Outside(value, limit) => {
                trials.counts.outside += 1;
                match limit {
                    Limit::Lower => trials.below += 1,
                    Limit::Upper => trials.above += 1,
                }
                values.push(value);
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

#[cfg(test)]
#[path = "simulation_tests.rs"]
mod tests;
