//! A repeatable simulation of a study: draws parts from their processes, builds every closing
//! dimension from them and counts how the attempts end.
//!
//! A draw depends on the seed, the variable's [draw number](super::Variable::draw_number) and the attempt's
//! number only. Splitting the attempts into other batches, reordering the variables or adding one
//! changes no part that is drawn, so two cases can be compared on the same parts.

use std::collections::{BTreeMap, BTreeSet};

use cad_geom::process_spread::{Draws, ProcessKind};
use cad_geom::scatter::{mean_and_std_dev, quantile};
pub use cad_geom::trial_counts::{FailureLimits, RateRange, TrialCounts};
use thiserror::Error;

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
    #[error("{}: nobody knows how often its mean is where in its drift, so no parts can be drawn: leave the drift out and give a `mean_offset` to try", row(*.index, .name))]
    Drifts { index: usize, name: String },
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

/// Runs `plan` on `study`. `stop` is asked before each batch and after the last one.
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
    let causes = causes(study, &drawn)?;

    let build_steps: u64 = study.closing_dimensions.iter().map(|d| d.equation.steps() as u64).sum();
    let steps = (drawn.len() as u64 * DRAW_STEPS)
        .saturating_add(causes.iter().map(|c| DRAW_STEPS + c.moves.len() as u64).sum())
        .saturating_add(build_steps)
        .max(1);
    // Counts are bounded by the study's own limits, so there is always at least one.
    let most = (MAX_STEPS / steps).min(MAX_VALUES / closings.len().max(1) as u64);
    if plan.trials > most {
        return Err(SimulationRefusal::TooMuchWork { most });
    }

    let roundings: Vec<_> = closings.iter().map(|closing| Rounding::of(closing, &causes)).collect();
    let result = run(plan, &drawn, &causes, study.variables.iter().map(|v| v.nominal).collect(), closings.len(), stop, &|parts, attempts| {
        for (((attempt, dimension), closing), rounding) in attempts.iter_mut().zip(&study.closing_dimensions).zip(&closings).zip(&roundings) {
            *attempt = match dimension.equation.value(closing, &parts.sizes) {
                Ok(value) => judge(value, dimension.requirement, || rounding.at(&parts.addends)),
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
    /// The absolute values of what the mean is added up from.
    addends: f64,
}

/// The variables that move a closing dimension, with their processes. One that cancels in each of them
/// needs none. What shared effects add is taken out of the spreads; [`causes`] draws it.
fn drawn(study: &Study, closings: &[Closing]) -> Result<Vec<Drawn>, SimulationRefusal> {
    let shared = Shared::of(study)?;
    let moving = closings.iter().flat_map(|c| &c.influences).filter(|i| i.sensitivity != 0.0);
    let used: BTreeSet<usize> = moving.map(|i| i.variable).collect();
    let mut columns = BTreeMap::new();
    let mut drawn = Vec::with_capacity(used.len());
    for (index, variable) in used.into_iter().filter_map(|index| Some((index, study.variables.get(index)?))) {
        let name = || variable.name.clone();
        let refused = |why| StudyRefusal::Variable { index, name: name(), why: super::VariableRefusal::Process(why) };
        let spread = variable.spread().map_err(refused)?.ok_or_else(|| SimulationRefusal::NoProcess { index, name: name() })?;
        if spread.drift > 0.0 {
            return Err(SimulationRefusal::Drifts { index, name: name() });
        }
        let column = variable.draw_number.unwrap_or_else(|| draw_number(&variable.name));
        if let Some(first) = columns.insert(column, index) {
            return Err(SimulationRefusal::SharedDraws { index, name: name(), first });
        }
        let spread = Spread { sigma: shared.own(index, spread.sigma), ..spread };
        let addends = spread.ends.map_or(spread.mean.abs(), |ends| 0.5 * ends.min.abs() + 0.5 * ends.max.abs());
        drawn.push(Drawn { variable: index, column, spread, addends });
    }
    Ok(drawn)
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

/// How far rounding may put a closing dimension of drawn parts from the exact one, for the decimals
/// typed in and the random values and own standard deviations as they are.
///
/// [`Closing::rounding`] covers what grows with the fixed length and with the nominal sizes and limits,
/// and no process: a mean may be far from both. This adds what grows with the drawn sizes. With
/// `u = 2^-53`, to first order, take a size whose addends (its mean, its own part and those of its `k`
/// shared effects) come to `a` in absolute values, and a sensitivity of `s` that is off by at most `r`:
///
/// - The mean is off by at most `2 u a` and `4 u` times the nominal size and the limit. The latter is
///   in `Closing::rounding`, which has at least `20 u` for them.
/// - An own part takes one rounding, a shared one four: `std_dev` and `factor` as stored and two
///   products. Together with the mean that is at most `4 u a`, and the `1 + k` sums add `(1 + k) u a`.
/// - The product with `s` and the sums over `n` variables add `(1 + n) u |s| a`, and `r` adds `r a`.
///
/// So each variable adds at most `(r + (n + k + 6) u |s|) a`. An equation that is not a sum is taken as
/// straight near nominal, by its sensitivities.
struct Rounding {
    closing: f64,
    /// Each variable that moves the dimension, with how much it adds for each mm of its addends.
    drawn: Vec<(usize, f64)>,
}

impl Rounding {
    fn of(closing: &Closing, causes: &[Cause]) -> Self {
        let moving = || closing.influences.iter().filter(|i| i.sensitivity != 0.0);
        let count = moving().count();
        let drawn = moving().map(|i| {
            let shared = causes.iter().filter(|cause| cause.moves.iter().any(|(variable, _)| *variable == i.variable)).count();
            (i.variable, i.sensitivity_rounding + (count + shared + 6) as f64 * 0.5 * f64::EPSILON * i.sensitivity.abs())
        });
        Self { closing: closing.rounding, drawn: drawn.collect() }
    }

    fn at(&self, addends: &[f64]) -> f64 {
        self.drawn.iter().filter_map(|(variable, by)| Some(by * addends.get(*variable)?)).fold(self.closing, |sum, by| sum + by)
    }
}

/// Reaching a limit meets it, also where rounding puts the value a hair past it. `rounding` is asked
/// only for a value past a limit.
fn judge(value: f64, requirement: Option<Requirement>, rounding: impl Fn() -> f64) -> Attempt {
    let Some(Requirement { min, max }) = requirement else { return Attempt::Good(value) };
    let outside = |by: f64, limit: f64| by > 0.0 && by > rounding() + limit.abs() * f64::EPSILON;
    if min.is_some_and(|min| outside(min - value, min)) {
        Attempt::Outside(value, Limit::Lower)
    } else if max.is_some_and(|max| outside(value - max, max)) {
        Attempt::Outside(value, Limit::Upper)
    } else {
        Attempt::Good(value)
    }
}

/// The parts of one attempt, one a variable in the study's order.
struct Parts {
    sizes: Vec<f64>,
    /// The absolute values of what each drawn size is added up from.
    addends: Vec<f64>,
}

impl Parts {
    /// A variable's size and addends.
    fn of(&mut self, variable: usize) -> Option<(&mut f64, &mut f64)> {
        self.sizes.get_mut(variable).zip(self.addends.get_mut(variable))
    }
}

/// Draws the parts of each attempt, starting from `sizes` for those that are not drawn, has `build` say
/// how each closing dimension ended, and counts.
fn run(
    plan: &Plan,
    drawn: &[Drawn],
    causes: &[Cause],
    sizes: Vec<f64>,
    closing_dimensions: usize,
    stop: &dyn Fn() -> bool,
    build: &dyn Fn(&Parts, &mut [Attempt]),
) -> Result<Simulation, SimulationRefusal> {
    let draws = Draws::new(plan.seed);
    let batch = plan.batch.clamp(1, MAX_BATCH);
    let mut columns = vec![vec![0.0; batch]; drawn.len()];
    let mut cause_columns = vec![vec![0.0; batch]; causes.len()];
    let mut attempts = vec![Attempt::Unbuilt(Unbuilt::Unsolved); closing_dimensions];
    let mut values = vec![Vec::new(); closing_dimensions];
    let mut result = Simulation { assembly: TrialCounts::default(), closing_dimensions: vec![ClosingTrials::default(); closing_dimensions] };
    let mut parts = Parts { addends: vec![0.0; sizes.len()], sizes };
    let mut first = 0;
    while first < plan.trials {
        if stop() {
            return Err(SimulationRefusal::Cancelled);
        }
        // At most `batch`, so it fits a usize.
        let count = (plan.trials - first).min(batch as u64) as usize;
        for (one, column) in drawn.iter().zip(&mut columns) {
            draws.fill(one.spread.kind, one.column, first, column);
        }
        for (cause, column) in causes.iter().zip(&mut cause_columns) {
            draws.fill(ProcessKind::Normal, cause.column, first, column);
        }
        for trial in 0..count {
            for (one, column) in drawn.iter().zip(&columns) {
                if let (Some((size, addends)), Some(draw)) = (parts.of(one.variable), column.get(trial)) {
                    let own = one.spread.sigma * draw;
                    *size = one.spread.mean + own;
                    *addends = one.addends + own.abs();
                }
            }
            for (cause, column) in causes.iter().zip(&cause_columns) {
                for (variable, by) in &cause.moves {
                    if let (Some((size, addends)), Some(draw)) = (parts.of(*variable), column.get(trial)) {
                        let shared = by * draw;
                        *size += shared;
                        *addends += shared.abs();
                    }
                }
            }
            build(&parts, &mut attempts);
            count_attempts(&attempts, &mut result, &mut values);
        }
        first += count as u64;
    }
    // Whoever stopped a run gets no result, also when the stop came in during the last batch.
    if stop() {
        return Err(SimulationRefusal::Cancelled);
    }
    for (trials, values) in result.closing_dimensions.iter_mut().zip(values) {
        trials.values = Values::of(values);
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
