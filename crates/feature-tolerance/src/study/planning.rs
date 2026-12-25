//! An allowance to plan with: the statistical range, widened by a factor from experience.
//!
//! It stands beside the [`ClosingSpread`] and never enters it: a factor says how careful somebody
//! wants to be, not how parts vary, so no failure rate reads it.

use cad_geom::process_drift::planning_allowance;

use super::{ClosingRefusal, ClosingSpread, RANGE_SIGMAS, Range};

/// Largest planning factor. The smallest is 1.
pub const MAX_PLANNING_FACTOR: f64 = 10.0;

/// The range of a closing dimension to plan with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Planning {
    pub factor: f64,
    /// `factor` times [`RANGE_SIGMAS`] standard deviations, to each side.
    pub allowance: f64,
    /// The spread's mean, with the allowance to each side. The mean's own range, from drift and from
    /// variables known only by their limits, is not widened by the factor.
    pub range: Range,
}

impl Planning {
    pub(super) fn of(spread: &ClosingSpread, factor: f64) -> Result<Self, ClosingRefusal> {
        let allowance = planning_allowance(spread.sigma, RANGE_SIGMAS, factor).ok_or(ClosingRefusal::Overflow)?;
        let range = Range { min: spread.mean.min - allowance, max: spread.mean.max + allowance };
        if range.min.is_finite() && range.max.is_finite() { Ok(Self { factor, allowance, range }) } else { Err(ClosingRefusal::Overflow) }
    }
}

#[cfg(test)]
#[path = "drift_tests.rs"]
mod tests;
