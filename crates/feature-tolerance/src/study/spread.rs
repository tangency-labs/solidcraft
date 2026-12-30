//! How a closing dimension spreads, from its variables' processes.

use cad_geom::process_spread::ProcessKind;
use cad_geom::spread_sum::{Part, spread_sum};

use super::shared_effect::Shared;
use super::{Closing, ClosingRefusal, Range, Requirement, Variable, VarianceTerm};

/// The statistical range reaches this many standard deviations to each side of the mean: 99.73 % of
/// a normal distribution.
pub const RANGE_SIGMAS: f64 = 3.0;

/// The spread of a closing dimension, its variables independent of each other but for the study's
/// shared effects or its correlation table. An equation that is not a sum is taken as straight near nominal, by its sensitivities.
#[derive(Debug, Clone, PartialEq)]
pub struct ClosingSpread {
    /// The mean. A range, as each variable known only by its limits may sit anywhere in them; both
    /// ends are equal when there is none.
    pub mean: Range,
    /// The standard deviation of the variables with a process.
    pub sigma: f64,
    /// [`RANGE_SIGMAS`] standard deviations beyond the mean, and no further than bounded processes
    /// let the dimension get.
    pub range: Range,
    /// Every variable that moves the dimension has a normal process, so that the failure rates are
    /// exact for a sum. Otherwise they are the most that variables known only by their limits allow
    /// when all others are normal, and an estimate when another shape takes part, which they take as
    /// normal.
    pub all_normal: bool,
    /// The variables without a process that move the dimension.
    pub limits_only: Vec<usize>,
    /// What each variable with a process adds to the variance on its own, in the equation's order.
    pub shares: Vec<VarianceShare>,
    /// What each shared effect that acts on one of the variables adds, in the study's order. With
    /// `shares` they add up to 1.
    pub effect_shares: Vec<EffectShare>,
    /// With a correlation table these replace the nonnegative shares.
    pub variance_terms: Vec<VarianceTerm>,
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
/// their limits each is taken at the worst mean for it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FailureRates {
    /// Below the requirement's minimum; 0 without one.
    pub below: f64,
    /// Above the requirement's maximum; 0 without one.
    pub above: f64,
    /// Either. Less than `below + above` when variables known only by their limits cannot be at the
    /// worst for both sides at once.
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
        let mut varying = Vec::new();
        let group = shared.group.as_ref().filter(|g| closing.influences.iter().any(|i| g.members.contains(&i.variable)));
        let mut weighted = Vec::new();
        let mut group_rounding = 0.0;
        let mut limits_only = Vec::new();
        let mut all_normal = true;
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
            let moved = |size: f64| influence.sensitivity * (size - variable.nominal);
            all_normal &= cancels || spread.kind == ProcessKind::Normal;
            let mut sigma = shared.own(influence.variable, spread.sigma);
            if let Some(group) = group {
                let weight = influence.sensitivity;
                let product = weight * spread.sigma;
                weighted.push((influence.variable, product));
                if group.paired.contains(&influence.variable) {
                    // The coefficient and a spread inferred from limits carry their own errors.
                    // Storing the spread and multiplying each cost another half epsilon.
                    group_rounding +=
                        influence.sensitivity_rounding * spread.sigma + weight.abs() * spread.sigma_rounding + f64::EPSILON * product.abs();
                    // Keep the mean here. The whole spread enters once through the group below.
                    sigma = 0.0;
                }
            } else {
                varying.push((parts.len(), influence.variable));
            }
            let ends = spread.ends.map(|ends| {
                let (a, b) = (moved(ends.min), moved(ends.max));
                (a.min(b), a.max(b))
            });
            parts.push(part(moved(spread.mean), influence.sensitivity * sigma, ends));
        }
        if varying.is_empty() && weighted.is_empty() {
            return Ok(None);
        }
        let mut variance_terms = Vec::new();
        if let Some(group) = group {
            let (sigma, terms) = group.project(&weighted, group_rounding)?;
            parts.push(part(0.0, sigma, None));
            variance_terms = terms;
        }
        let effects = shared.parts(&closing.influences);
        let first_effect = parts.len();
        parts.extend(effects.iter().map(|&(_, sigma)| part(0.0, sigma, None)));
        let sum = spread_sum(closing.nominal, &parts, RANGE_SIGMAS).ok_or(ClosingRefusal::Overflow)?;
        let failures = requirement.map(|requirement| {
            // Reaching a limit meets it, as in the worst case.
            let room = |limit: f64| closing.rounding + limit.abs() * f64::EPSILON;
            let lower = requirement.min.map(|min| min - room(min));
            let upper = requirement.max.map(|max| max + room(max));
            FailureRates {
                below: lower.map_or(0.0, |limit| sum.below(limit)),
                above: upper.map_or(0.0, |limit| sum.above(limit)),
                outside: sum.outside(lower, upper),
            }
        });
        let share = |part: usize| sum.shares.get(part).copied().unwrap_or(0.0);
        Ok(Some(Self {
            mean: Range { min: sum.mean_min, max: sum.mean_max },
            sigma: sum.sigma,
            range: Range { min: sum.min, max: sum.max },
            all_normal: all_normal && limits_only.is_empty(),
            limits_only,
            shares: varying.into_iter().map(|(at, variable)| VarianceShare { variable, share: share(at) }).collect(),
            effect_shares: effects.iter().zip(first_effect..).map(|(&(effect, _), at)| EffectShare { effect, share: share(at) }).collect(),
            variance_terms,
            failures,
        }))
    }
}

/// What a variable's own spread or a shared effect adds. Without any spread it stays at `shift`, so it
/// ends there and leaves the sum the ends of its other parts.
fn part(shift: f64, sigma: f64, ends: Option<(f64, f64)>) -> Part {
    Part::Varying { shift, sigma, ends: ends.or((sigma == 0.0).then_some((shift, shift))) }
}
