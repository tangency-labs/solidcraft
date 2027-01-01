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

use super::rounding::Rounding;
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
        values.sort_unstable_by(f64::total_cmp);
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
    /// Cumulative assembly outcomes at up to sixteen fixed fractions of the trial budget.
    /// Descriptive only: these are not sixteen chances to stop at a favourable confidence limit.
    pub convergence: Vec<TrialCounts>,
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
    let mut run = Run::new(study, plan)?;
    loop {
        if run.advance(plan.batch, stop)? {
            return Ok(run.samples.result);
        }
    }
}

/// A checked, fixed-budget run. Keeping the samples here makes a pause independent of the client:
/// no generator state, counters or observed values are accepted from the wire.
pub struct Run {
    study: Study,
    plan: Plan,
    closings: Vec<Closing>,
    roundings: Vec<Rounding>,
    drawn: Vec<Drawn>,
    causes: Vec<Cause>,
    samples: Samples,
    slice: usize,
    aborted: bool,
}

impl Run {
    pub fn new(study: &Study, plan: &Plan) -> Result<Self, SimulationRefusal> {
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

        // A size is its mean plus its own part plus one of each shared effect.
        let shared = |variable: usize| causes.iter().filter(|cause| cause.moves.iter().any(|(moved, _)| *moved == variable)).count();
        let roundings: Vec<_> = closings.iter().map(|closing| Rounding::of(closing, |variable| 1 + shared(variable))).collect();
        let sizes = study.variables.iter().map(|v| v.nominal).collect();
        let samples = Samples::new(sizes, closings.len(), plan.trials);
        Ok(Self {
            aborted: false,
            study: study.clone(),
            plan: *plan,
            closings,
            roundings,
            drawn,
            causes,
            samples,
            // Also bound the work between yields for a study with many variables or long sums.
            slice: (100_000 / steps).clamp(1, MAX_BATCH as u64) as usize,
        })
    }

    /// The resolved input, including the processes and the draw numbers.
    #[must_use]
    pub fn study(&self) -> &Study {
        &self.study
    }

    /// A snapshot before the next batch or before reducing the next measure.
    #[must_use]
    pub fn progress(&self) -> Progress {
        Progress { assembly: self.samples.result.assembly, reduced: self.samples.reduced }
    }

    /// A cooperative slice also takes the study's cost into account.
    #[must_use]
    pub fn slice(&self) -> usize {
        self.slice
    }

    /// Draw at most one batch, or finish one measure. Stop discards the run at the caller.
    /// The batch size affects neither the fixed trial budget nor the order of summation.
    pub fn advance(&mut self, batch: usize, stop: &dyn Fn() -> bool) -> Result<bool, SimulationRefusal> {
        if self.aborted {
            return Err(SimulationRefusal::Cancelled);
        }
        let step = self.step(batch, stop);
        self.aborted = step.is_err();
        step
    }

    fn step(&mut self, batch: usize, stop: &dyn Fn() -> bool) -> Result<bool, SimulationRefusal> {
        if self.samples.result.assembly.trials() < self.plan.trials {
            if stop() {
                return Err(SimulationRefusal::Cancelled);
            }
            self.samples.batch(&self.plan, batch, &self.drawn, &self.causes, &|parts, attempts| {
                for (((attempt, dimension), closing), rounding) in
                    attempts.iter_mut().zip(&self.study.closing_dimensions).zip(&self.closings).zip(&self.roundings)
                {
                    *attempt = match dimension.equation.value(closing, &parts.sizes) {
                        Ok(value) => judge(value, dimension.requirement, || rounding.at(&parts.addends)),
                        Err(why) => Attempt::Unbuilt(why),
                    };
                }
            });
            return Ok(false);
        }
        let index = self.samples.reduced;
        if let Some(dimension) = self.study.closing_dimensions.get(index) {
            let values = self.samples.reduce();
            if stop() {
                return Err(SimulationRefusal::Cancelled);
            }
            // Even when every observation fits, their sum or sum of squares can overflow.
            if values.is_some_and(|v| !(v.mean.is_finite() && v.sigma.is_finite())) {
                return Err(StudyRefusal::Closing { index, name: dimension.name.clone(), why: ClosingRefusal::Overflow }.into());
            }
        }
        Ok(self.samples.reduced == self.closings.len())
    }

    /// Incomplete runs never yield a report.
    #[must_use]
    pub fn finish(self) -> Option<Simulation> {
        (!self.aborted && self.samples.reduced == self.closings.len()).then_some(self.samples.result)
    }
}

/// Progress is descriptive. It has no confidence limits or verdict.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub assembly: TrialCounts,
    pub reduced: usize,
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

struct Samples {
    result: Simulation,
    parts: Parts,
    attempts: Vec<Attempt>,
    columns: Vec<Vec<f64>>,
    cause_columns: Vec<Vec<f64>>,
    values: Vec<Vec<f64>>,
    reduced: usize,
}

impl Samples {
    fn new(sizes: Vec<f64>, dimensions: usize, trials: u64) -> Self {
        Self {
            result: Simulation {
                assembly: TrialCounts::default(),
                closing_dimensions: vec![ClosingTrials::default(); dimensions],
                convergence: Vec::new(),
            },
            parts: Parts { addends: vec![0.0; sizes.len()], sizes },
            attempts: vec![Attempt::Unbuilt(Unbuilt::Unsolved); dimensions],
            columns: Vec::new(),
            cause_columns: Vec::new(),
            // The product is checked against MAX_VALUES before reserving. Avoid capacity doubling.
            values: (0..dimensions).map(|_| Vec::with_capacity(trials as usize)).collect(),
            reduced: 0,
        }
    }

    fn batch(&mut self, plan: &Plan, batch: usize, drawn: &[Drawn], causes: &[Cause], build: &dyn Fn(&Parts, &mut [Attempt])) {
        let first = self.result.assembly.trials();
        let count = (plan.trials - first).min(batch.clamp(1, MAX_BATCH) as u64) as usize;
        let draws = Draws::new(plan.seed);
        self.columns.resize_with(drawn.len(), Vec::new);
        self.cause_columns.resize_with(causes.len(), Vec::new);
        for (one, column) in drawn.iter().zip(&mut self.columns) {
            column.resize(count, 0.0);
            draws.fill(one.spread.kind, one.column, first, column);
        }
        for (cause, column) in causes.iter().zip(&mut self.cause_columns) {
            column.resize(count, 0.0);
            draws.fill(ProcessKind::Normal, cause.column, first, column);
        }
        for trial in 0..count {
            for (one, column) in drawn.iter().zip(&self.columns) {
                if let (Some((size, addends)), Some(draw)) = (self.parts.of(one.variable), column.get(trial)) {
                    let own = one.spread.sigma * draw;
                    *size = one.spread.mean + own;
                    *addends = one.addends + own.abs();
                }
            }
            for (cause, column) in causes.iter().zip(&self.cause_columns) {
                for (variable, by) in &cause.moves {
                    if let (Some((size, addends)), Some(draw)) = (self.parts.of(*variable), column.get(trial)) {
                        let shared = by * draw;
                        *size += shared;
                        *addends += shared.abs();
                    }
                }
            }
            build(&self.parts, &mut self.attempts);
            count_attempts(&self.attempts, &mut self.result, &mut self.values);
            let completed = self.result.assembly.trials();
            if completed.is_multiple_of(plan.trials.div_ceil(16)) || completed == plan.trials {
                self.result.convergence.push(self.result.assembly);
            }
        }
    }

    fn reduce(&mut self) -> Option<Values> {
        let trials = self.result.closing_dimensions.get_mut(self.reduced)?;
        trials.values = Values::of(std::mem::take(self.values.get_mut(self.reduced)?));
        self.reduced += 1;
        trials.values
    }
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
