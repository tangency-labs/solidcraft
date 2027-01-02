//! How a closing dimension spreads, from its variables' processes.

use cad_geom::process_drift::planning_allowance;
use cad_geom::process_spread::ProcessKind;
use cad_geom::spread_sum::{Part, spread_sum};

use super::rounding::Rounding;
use super::shared_effect::Shared;
use super::{Closing, ClosingRefusal, Range, Requirement, Variable};

/// The statistical range reaches this many standard deviations to each side of the mean: 99.73 % of
/// a normal distribution.
pub const RANGE_SIGMAS: f64 = 3.0;

/// The spread of a closing dimension, its variables independent of each other but for the study's
/// shared effects. An equation that is not a sum is taken as straight near nominal, by its sensitivities.
#[derive(Debug, Clone, PartialEq)]
pub struct ClosingSpread {
    /// The mean. A range, as each variable known only by its limits may sit anywhere in them, and
    /// a drifting mean anywhere in its drift; both ends are equal when there is neither.
    pub mean: Range,
    /// The part of `mean` that comes from drift, to each side: every mean at its worse end.
    pub drift: f64,
    /// Variable index and nonzero drift of the dimension to each side, in equation order.
    pub drift_contributions: Vec<(usize, f64)>,
    /// The standard deviation of the variables with a process.
    pub sigma: f64,
    /// Comparison at the same marginal spreads without shared effects. Absent without effects
    /// or if the independent result overflows. It never feeds the prediction.
    pub independent_sigma: Option<f64>,
    /// The statistical half width before any cap at the ends of bounded processes.
    /// The ends can be finite even when this width overflows.
    pub residual_half_width: Option<f64>,
    /// [`RANGE_SIGMAS`] standard deviations beyond the mean, and no further than bounded processes
    /// let the dimension get.
    pub range: Range,
    /// Every variable that moves the dimension has a normal process with a fixed mean, so that the
    /// failure rates are exact for a sum. Otherwise they are the most that drifting means and variables
    /// known only by their limits allow when all others are normal, and an estimate when another shape
    /// takes part, which they take as normal.
    pub all_normal: bool,
    /// Whether a non-normal shape enters the residual, regardless of the requirement.
    pub estimated: bool,
    /// The variables without a process that move the dimension.
    pub limits_only: Vec<usize>,
    /// What each variable with a process adds to the variance on its own, in the equation's order.
    pub shares: Vec<VarianceShare>,
    /// What each shared effect that acts on one of the variables adds, in the study's order. With
    /// `shares` they add up to 1.
    pub effect_shares: Vec<EffectShare>,
    /// How many sources of equal variance would spread it as widely: 1 when a single one makes all
    /// of it. It says how concentrated the variance is, not that the sum is normal. `None` when
    /// nothing varies.
    pub effective_count: Option<f64>,
    /// Without a requirement there is none.
    pub failures: Option<FailureRates>,
}

/// One variable's part of a closing dimension's variance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VarianceShare {
    /// The variable's index in the study.
    pub variable: usize,
    /// 0 to 1. All shares add up to 1, or are 0 when nothing varies.
    pub share: f64,
}

/// A shared effect's part of a closing dimension's variance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EffectShare {
    /// The effect's index in the study.
    pub effect: usize,
    /// 0 to 1; 0 when it cancels.
    pub share: f64,
}

/// The expected shares of assemblies outside the requirement, 0 to 1. With variables known only by
/// their limits, or drifting means, each is taken at the worst mean for it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FailureRates {
    /// Below the requirement's minimum; 0 without one.
    pub below: f64,
    /// Above the requirement's maximum; 0 without one.
    pub above: f64,
    /// Either. Less than `below + above` when the mean can move: it is not at the worst for both
    /// sides at once.
    pub outside: f64,
}

impl ClosingSpread {
    pub(super) fn of(
        closing: &Closing,
        requirement: Option<Requirement>,
        variables: &[Variable],
        shared: &Shared<'_>,
    ) -> Result<Option<Self>, ClosingRefusal> {
        let mut parts = Vec::with_capacity(closing.influences.len());
        let effects = shared.parts(&closing.influences);
        let mut independent = Vec::new();
        let mut varying = Vec::new();
        let mut limits_only = Vec::new();
        let mut all_normal = true;
        let mut drift = 0.0;
        let mut drift_contributions = Vec::new();
        // What each size is added up from, as the prediction takes it: from its nominal size, by its drift.
        let mut addends = vec![0.0; variables.len()];
        for influence in &closing.influences {
            let Some(variable) = variables.get(influence.variable) else { continue };
            // As `x` in `x - x + y`.
            let cancels = influence.sensitivity == 0.0;
            // The variables were checked, so only a number past a double is left to go wrong.
            let Some(spread) = variable.spread().map_err(|_| ClosingRefusal::Overflow)? else {
                if !cancels {
                    limits_only.push(influence.variable);
                    parts.push(Part::Between { low: influence.to_min, high: influence.to_max });
                }
                continue;
            };
            // One that cancels moves nothing, also where its distance from nominal is past a double.
            let moved = |size: f64| if cancels { 0.0 } else { influence.sensitivity * (size - variable.nominal) };
            // The sensitivity already combines every occurrence of this variable.
            let contribution = (influence.sensitivity * spread.drift).abs();
            drift += contribution;
            if contribution > 0.0 {
                drift_contributions.push((influence.variable, contribution));
            }
            if let Some(addends) = addends.get_mut(influence.variable) {
                let furthest = spread.ends.map_or(spread.mean.abs(), |ends| ends.min.abs().max(ends.max.abs()));
                *addends = furthest + variable.nominal.abs() + spread.drift;
            }
            all_normal &= cancels || spread.kind == ProcessKind::Normal;
            varying.push((parts.len(), influence.variable));
            if !effects.is_empty() {
                independent.push(part(0.0, influence.sensitivity * spread.sigma, None));
            }
            let ends = spread.ends.map(|ends| {
                let (a, b) = (moved(ends.min), moved(ends.max));
                (a.min(b), a.max(b))
            });
            parts.push(part(moved(spread.mean), influence.sensitivity * shared.own(influence.variable, spread.sigma), ends));
        }
        if varying.is_empty() {
            return Ok(None);
        }
        let first_effect = parts.len();
        parts.extend(effects.iter().map(|&(_, sigma)| part(0.0, sigma, None)));
        let sum = spread_sum(closing.nominal, &parts, RANGE_SIGMAS).and_then(|sum| sum.drifting(drift)).ok_or(ClosingRefusal::Overflow)?;
        let failures = requirement.map(|requirement| {
            // Reaching a limit meets it, as in the worst case.
            let room = |limit: f64| closing.rounding + limit.abs() * f64::EPSILON;
            // Where the sum ends within rounding of a limit, all of it meets the limit. Without ends some of
            // it is past any limit, and how much hangs on the spread, not on the last digits.
            let rounding = Rounding::of(closing, |_| if drift > 0.0 { 2 } else { 1 }).at(&addends);
            let end = |limit: f64| rounding + limit.abs() * f64::EPSILON;
            let lower = requirement.min.filter(|min| sum.gets_below(min - end(*min))).map(|min| min - room(min));
            let upper = requirement.max.filter(|max| sum.gets_above(max + end(*max))).map(|max| max + room(max));
            FailureRates {
                below: lower.map_or(0.0, |limit| sum.below(limit)),
                above: upper.map_or(0.0, |limit| sum.above(limit)),
                outside: sum.outside(lower, upper),
            }
        });
        let share = |part: usize| sum.shares.get(part).copied().unwrap_or(0.0);
        Ok(Some(Self {
            mean: Range { min: sum.mean_min, max: sum.mean_max },
            drift,
            drift_contributions,
            sigma: sum.sigma,
            independent_sigma: spread_sum(0.0, &independent, 0.0).map(|reference| reference.sigma),
            residual_half_width: planning_allowance(sum.sigma, RANGE_SIGMAS, 1.0),
            range: Range { min: sum.min, max: sum.max },
            estimated: !all_normal,
            all_normal: all_normal && limits_only.is_empty() && drift == 0.0,
            limits_only,
            shares: varying.into_iter().map(|(at, variable)| VarianceShare { variable, share: share(at) }).collect(),
            effect_shares: effects.iter().zip(first_effect..).map(|(&(effect, _), at)| EffectShare { effect, share: share(at) }).collect(),
            effective_count: sum.effective_count(),
            failures,
        }))
    }
}

/// What a variable's own spread or a shared effect adds. Without any spread it stays at `shift`, so it
/// ends there and leaves the sum the ends of its other parts.
fn part(shift: f64, sigma: f64, ends: Option<(f64, f64)>) -> Part {
    Part::Varying { shift, sigma, ends: ends.or((sigma == 0.0).then_some((shift, shift))) }
}
