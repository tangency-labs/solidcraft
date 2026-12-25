//! How the sum of several varying values spreads, when some of them are known only by their limits.
//!
//! Independent values add their variances, whatever their shape, and values that vary together add
//! what they share as well, so the sum's standard deviation is exact. The probabilities take the sum as normally distributed, which is exact when every varying
//! part is normal and an approximation otherwise (the central limit theorem). A part known only by
//! its limits has no distribution: it moves the mean between two ends, and each side's probability
//! is the one at the worse end.

use crate::correlation::Correlation;
use crate::normal_tail::Normal;

/// What one value adds to the sum, already multiplied by its coefficient and measured from the
/// sum's nominal value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    /// Somewhere between two ends (`low <= high`), nobody knows how often where.
    Between {
        /// The lowest it adds.
        low: f64,
        /// The highest it adds.
        high: f64,
    },
    /// A varying value with a known mean and standard deviation.
    Varying {
        /// How far its mean moves the sum from nominal.
        shift: f64,
        /// Its standard deviation; the sign of the coefficient may stay on it.
        sigma: f64,
        /// The lowest and the highest it adds, for a value that has such ends.
        ends: Option<(f64, f64)>,
    },
}

/// The spread of a sum.
#[derive(Clone, Debug, PartialEq)]
pub struct SpreadSum {
    /// The lowest mean the parts known only by their limits allow.
    pub mean_min: f64,
    /// The highest mean they allow. Equal to `mean_min` when there are none.
    pub mean_max: f64,
    /// The standard deviation.
    pub sigma: f64,
    /// `level` standard deviations below the lowest mean, but no lower than the sum can get.
    pub min: f64,
    /// `level` standard deviations above the highest mean, but no higher than the sum can get.
    pub max: f64,
    /// Each part's share of the variance, in the order given, adding up to 1. From 0 to 1 for
    /// independent parts; [`Correlation::sum_shares`] says how others share. All 0 when nothing
    /// varies.
    pub shares: Vec<f64>,
    /// The lowest and the highest the sum can get, when every varying part has ends.
    reach: Option<(f64, f64)>,
}

/// The spread of `nominal` plus independent `parts`, with a range of `level` standard deviations to
/// each side. `None` for no parts, more than [`crate::correlation::MAX_CORRELATED`], or a result
/// that is not finite.
#[must_use]
pub fn spread_sum(nominal: f64, parts: &[Part], level: f64) -> Option<SpreadSum> {
    let independent = Correlation::new(parts.len(), &[]).ok()?;
    correlated_spread_sum(nominal, parts, &independent, level)
}

/// [`spread_sum`] of parts that vary together: `correlation` has one value for each of `parts`. A
/// part known only by its limits has no spread to share, so its correlations are not read.
#[must_use]
pub fn correlated_spread_sum(
    nominal: f64,
    parts: &[Part],
    correlation: &Correlation,
    level: f64,
) -> Option<SpreadSum> {
    let (mut mean_min, mut mean_max) = (nominal, nominal);
    let mut reach = Some((nominal, nominal));
    let mut sigmas = Vec::with_capacity(parts.len());
    for part in parts {
        let (low, high, sigma, ends) = match *part {
            Part::Between { low, high } => (low, high, 0.0, Some((low, high))),
            Part::Varying { shift, sigma, ends } => (shift, shift, sigma, ends),
        };
        mean_min += low;
        mean_max += high;
        sigmas.push(sigma);
        reach = reach
            .zip(ends)
            .map(|((min, max), (low, high))| (min + low, max + high));
    }
    let sigma = correlation.sum_sigma(&sigmas).ok()?;
    let shares = correlation.sum_shares(&sigmas).ok()?;
    let (mut min, mut max) = (mean_min - level * sigma, mean_max + level * sigma);
    if let Some((low, high)) = reach {
        min = min.max(low);
        max = max.min(high);
    }
    [min, max]
        .into_iter()
        .all(f64::is_finite)
        .then(|| SpreadSum {
            mean_min,
            mean_max,
            sigma,
            min,
            max,
            shares,
            reach,
        })
}

impl SpreadSum {
    /// The same sum when its mean may also move by `by` (0 or more) to each side: every end moves
    /// out by it and the standard deviation stays. `None` when the result is not finite.
    #[must_use]
    pub fn drifting(mut self, by: f64) -> Option<Self> {
        self.mean_min -= by;
        self.mean_max += by;
        self.min -= by;
        self.max += by;
        self.reach = self.reach.map(|(low, high)| (low - by, high + by));
        (by >= 0.0 && self.min.is_finite() && self.max.is_finite()).then_some(self)
    }

    /// The probability of a sum below `limit`, at most, whatever the parts known only by their
    /// limits do. NaN for a NaN limit.
    #[must_use]
    pub fn below(&self, limit: f64) -> f64 {
        if self.reach.is_some_and(|(low, _)| limit <= low) {
            return 0.0;
        }
        Normal::new(self.mean_min, self.sigma).map_or(f64::NAN, |n| n.below(limit))
    }

    /// The probability of a sum above `limit`, at most, whatever the parts known only by their
    /// limits do. NaN for a NaN limit.
    #[must_use]
    pub fn above(&self, limit: f64) -> f64 {
        if self.reach.is_some_and(|(_, high)| limit >= high) {
            return 0.0;
        }
        Normal::new(self.mean_max, self.sigma).map_or(f64::NAN, |n| n.above(limit))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn normal(shift: f64, sigma: f64) -> Part {
        Part::Varying {
            shift,
            sigma,
            ends: None,
        }
    }

    fn close(got: f64, want: f64) {
        assert!((got - want).abs() < 1e-12, "{got}, not {want}");
    }

    /// 0.3 and 0.4 at three sigma: sqrt(0.1^2 + 0.1333^2) = 0.16667, 0.01 / 0.027778 = 36 %.
    #[test]
    fn independent_values_add_their_variances() {
        let s = spread_sum(0.4, &[normal(0.0, 0.1), normal(0.0, -0.4 / 3.0)], 3.0).unwrap();
        close(s.sigma, 1.0 / 6.0);
        close(s.min, -0.1);
        close(s.max, 0.9);
        close(s.shares[0], 0.36);
        close(s.shares[1], 0.64);
        assert_eq!(s.mean_min, s.mean_max);
        assert_eq!((s.below(0.0) * 1e6).round(), 8198.0);
        assert_eq!((s.above(1.0) * 1e6).round(), 159.0);
    }

    /// Equal spreads that always move together cancel in a difference and double in a sum. The part
    /// known only by its limits stays outside: it moves the mean and nothing else.
    #[test]
    fn parts_that_move_together_cancel_or_double() {
        let same = Correlation::new(3, &[(0, 1, 1.0)]).unwrap();
        let sum = |sign: f64| {
            let parts = [
                normal(0.0, 0.02),
                normal(0.0, sign * 0.02),
                Part::Between {
                    low: -0.1,
                    high: 0.1,
                },
            ];
            correlated_spread_sum(1.0, &parts, &same, 3.0).unwrap()
        };
        let difference = sum(-1.0);
        assert_eq!(
            (difference.sigma, difference.min, difference.max),
            (0.0, 0.9, 1.1)
        );
        assert_eq!(difference.shares, [0.0; 3]);
        assert_eq!((difference.below(0.9), difference.above(1.1)), (0.0, 0.0));
        let sum = sum(1.0);
        close(sum.sigma, 0.04);
        close(sum.min, 0.78);
        close(sum.shares[0], 0.5);
        assert_eq!(
            correlated_spread_sum(1.0, &[normal(0.0, 1.0)], &same, 3.0),
            None
        );
    }

    /// A part known by its limits moves the mean by its whole width and adds no variance: sigma
    /// 0.1, mean 9.8 to 10.1. Below 9.7 is one sigma at the lower end, above 10.3 two at the upper.
    #[test]
    fn a_part_without_a_distribution_counts_at_its_worse_end() {
        let parts = [
            normal(0.0, 0.1),
            Part::Between {
                low: -0.2,
                high: 0.1,
            },
        ];
        let s = spread_sum(10.0, &parts, 3.0).unwrap();
        close(s.mean_min, 9.8);
        close(s.mean_max, 10.1);
        close(s.min, 9.5);
        close(s.max, 10.4);
        assert_eq!(s.shares, [1.0, 0.0]);
        assert!((s.below(9.7) - 0.158_655_253_931).abs() < 1e-9);
        assert!((s.above(10.3) - 0.022_750_131_948).abs() < 1e-9);
    }

    /// Three sigma of one uniform value is 1.73 times its half width; the sum still ends where the
    /// value does, and nothing is past that end.
    #[test]
    fn a_range_ends_where_the_values_end() {
        let sigma = 0.3 / 3.0_f64.sqrt();
        let part = Part::Varying {
            shift: 0.0,
            sigma,
            ends: Some((-0.3, 0.3)),
        };
        let s = spread_sum(1.0, &[part], 3.0).unwrap();
        assert_eq!((s.min, s.max), (0.7, 1.3));
        assert_eq!((s.below(0.7), s.above(1.3)), (0.0, 0.0));
        assert!(s.below(0.71) > 0.0);
        // A normal value beside it has no end, so neither has the sum.
        let s = spread_sum(1.0, &[part, normal(0.0, 0.01)], 3.0).unwrap();
        assert!(s.min < 0.7 && s.below(0.7) > 0.0);
    }

    /// A gap of 0.4 with sigma 1/12 whose mean moves by 0.35: 0.05 to 0.75. Below 0 is 0.6 sigma from
    /// the lower end, above 1 three from the upper.
    #[test]
    fn a_moving_mean_counts_at_its_worse_end() {
        let s = spread_sum(0.4, &[normal(0.0, 1.0 / 12.0)], 3.0).unwrap();
        let s = s.drifting(0.35).unwrap();
        close(s.mean_min, 0.05);
        close(s.mean_max, 0.75);
        close(s.min, -0.2);
        close(s.max, 1.0);
        close(s.sigma, 1.0 / 12.0);
        assert!((s.below(0.0) - 0.274_253_117_750).abs() < 1e-9);
        assert!((s.above(1.0) - 0.001_349_898_032).abs() < 1e-9);
        for by in [-0.1, f64::NAN, f64::INFINITY] {
            assert_eq!(s.clone().drifting(by), None);
        }
    }

    #[test]
    fn numbers_that_give_no_spread_are_refused() {
        assert_eq!(spread_sum(0.0, &[], 3.0), None);
        for part in [
            normal(f64::NAN, 1.0),
            normal(0.0, f64::INFINITY),
            normal(1e308, 1e308),
        ] {
            assert_eq!(spread_sum(1e308, &[part], 3.0), None, "{part:?}");
        }
        assert_eq!(
            spread_sum(0.0, &[normal(0.0, 1.0); 257], 3.0),
            None,
            "too many"
        );
        let still = spread_sum(2.0, &[normal(0.0, 0.0)], 3.0).unwrap();
        assert_eq!((still.min, still.max, still.shares[0]), (2.0, 2.0, 0.0));
        assert_eq!((still.below(2.0), still.above(1.9)), (0.0, 1.0));
    }
}
