//! An allowance to plan with: the statistical range, widened by a factor from experience.
//!
//! It stands beside the [`ClosingSpread`] and never enters it: a factor says how careful somebody
//! wants to be, not how parts vary, so no failure rate reads it.

use cad_geom::process_drift::planning_allowance;

use super::{Closing, ClosingRefusal, ClosingSpread, RANGE_SIGMAS, Range};

/// Largest planning factor. The smallest is 1.
pub const MAX_PLANNING_FACTOR: f64 = 10.0;

/// The range of a closing dimension to plan with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Planning {
    pub factor: f64,
    /// `factor` times [`RANGE_SIGMAS`] standard deviations, to each side.
    pub allowance: f64,
    /// Only the increase over the unscaled statistical half width.
    pub extra_allowance: f64,
    /// The spread's mean, with the allowance to each side. The mean's own range, from drift and from
    /// variables known only by their limits, is not widened by the factor.
    pub range: Range,
    /// The range is wider than the worst case, which is then the better number to plan with as long
    /// as the parts keep to their limits. [`Spread::outside_limits`](super::Spread::outside_limits)
    /// says how many a process makes that do not, and those the worst case does not bound.
    pub wider_than_worst_case: bool,
}

impl Planning {
    pub(super) fn of(closing: &Closing, spread: &ClosingSpread, factor: f64) -> Result<Self, ClosingRefusal> {
        let allowance = planning_allowance(spread.sigma, RANGE_SIGMAS, factor).ok_or(ClosingRefusal::Overflow)?;
        let extra_allowance = allowance - spread.residual_half_width.ok_or(ClosingRefusal::Overflow)?;
        let range = Range { min: spread.mean.min - allowance, max: spread.mean.max + allowance };
        // Halved first: the width of a range whose ends are finite can pass a double.
        let half_width = |range: Range| 0.5 * range.max - 0.5 * range.min;
        // Both ends of both ranges are rounded.
        let wider_than_worst_case = half_width(range) - half_width(closing.range) > 2.0 * closing.rounding;
        if range.min.is_finite() && range.max.is_finite() {
            Ok(Self { factor, allowance, extra_allowance, range, wider_than_worst_case })
        } else {
            Err(ClosingRefusal::Overflow)
        }
    }
}
