//! How the sum of several varying values spreads, when some of them are known only by their limits.
//!
//! Independent values add their variances, whatever their shape, so the sum's standard deviation is
//! exact. The probabilities take the sum as normally distributed, which is exact when every varying
//! part is normal and an approximation otherwise (the central limit theorem). A part known only by
//! its limits has no distribution: it moves the mean between two ends, and each side's probability
//! is the one at the worse end. That is an upper bound when every varying part is normal, and an
//! estimate otherwise.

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
    /// Each part's share of the variance, in the order given: 0 to 1, adding up to 1. All 0 when
    /// nothing varies.
    pub shares: Vec<f64>,
    /// The lowest and the highest the sum can get, when every varying part has ends.
    reach: Option<(f64, f64)>,
}

/// The spread of `nominal` plus independent `parts`, with a range of `level` standard deviations to
/// each side. `None` for no parts or a result that is not finite.
#[must_use]
pub fn spread_sum(nominal: f64, parts: &[Part], level: f64) -> Option<SpreadSum> {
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
    let sigma = independent_sigma(&sigmas)?;
    let (mut min, mut max) = (mean_min - level * sigma, mean_max + level * sigma);
    if let Some((low, high)) = reach {
        min = min.max(low);
        max = max.min(high);
    }
    let share = |s: f64| {
        let part = if sigma > 0.0 { s / sigma } else { 0.0 };
        part * part
    };
    // The ends of the values stand in for a range that is not finite, so the means are checked too.
    [mean_min, mean_max, min, max]
        .into_iter()
        .all(f64::is_finite)
        .then(|| SpreadSum {
            mean_min,
            mean_max,
            sigma,
            min,
            max,
            shares: sigmas.into_iter().map(share).collect(),
            reach,
        })
}

/// The standard deviation of a sum of independent values: the root of the sum of the squares, scaled
/// by the largest so that no square overflows or vanishes. `None` for no values or one that is not
/// finite.
fn independent_sigma(sigmas: &[f64]) -> Option<f64> {
    if sigmas.is_empty() || !sigmas.iter().all(|s| s.is_finite()) {
        return None;
    }
    let largest = sigmas.iter().fold(0.0_f64, |m, s| m.max(s.abs()));
    if largest == 0.0 {
        return Some(0.0);
    }
    let squares: f64 = sigmas.iter().map(|s| (s / largest) * (s / largest)).sum();
    Some(largest * squares.sqrt())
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

    /// How many parts of equal variance would spread the variance as widely: `(sum v)^2 / sum v^2`,
    /// 1 when one part makes all of it. `None` when nothing varies.
    #[must_use]
    pub fn effective_count(&self) -> Option<f64> {
        let squares: f64 = self.shares.iter().map(|s| s * s).sum();
        (squares > 0.0).then(|| 1.0 / squares)
    }

    /// Whether the sum can get below `limit`. Always, when a varying part has no ends.
    #[must_use]
    pub fn gets_below(&self, limit: f64) -> bool {
        self.reach.is_none_or(|(low, _)| low < limit)
    }

    /// Whether the sum can get above `limit`. Always, when a varying part has no ends.
    #[must_use]
    pub fn gets_above(&self, limit: f64) -> bool {
        self.reach.is_none_or(|(_, high)| high > limit)
    }

    /// The probability of a sum below `limit` at the lowest mean. When every varying part is normal
    /// it is the most there can be, whatever the parts known only by their limits do. NaN for a NaN
    /// limit.
    #[must_use]
    pub fn below(&self, limit: f64) -> f64 {
        self.below_at(self.mean_min, limit)
    }

    /// The probability of a sum above `limit` at the highest mean. When every varying part is normal
    /// it is the most there can be, whatever the parts known only by their limits do. NaN for a NaN
    /// limit.
    #[must_use]
    pub fn above(&self, limit: f64) -> f64 {
        self.above_at(self.mean_max, limit)
    }

    /// The probability of a sum below `lower` or above `upper` at the worst mean, an upper bound as
    /// in [`below`](Self::below); a side left out is open.
    /// Less than [`below`](Self::below) and [`above`](Self::above) together when the mean can move:
    /// it is not at both ends at once. With the mean `m` between the limits both tails are convex in
    /// `m`, and beyond them the nearer one outweighs the other, so the worst `m` is one of the ends.
    #[must_use]
    pub fn outside(&self, lower: Option<f64>, upper: Option<f64>) -> f64 {
        let at = |mean: f64| {
            let below = lower.map_or(0.0, |limit| self.below_at(mean, limit));
            let above = upper.map_or(0.0, |limit| self.above_at(mean, limit));
            (below + above).min(1.0)
        };
        at(self.mean_min).max(at(self.mean_max))
    }

    fn below_at(&self, mean: f64, limit: f64) -> f64 {
        if self.reach.is_some_and(|(low, _)| limit <= low) {
            return 0.0;
        }
        Normal::new(mean, self.sigma).map_or(f64::NAN, |n| n.below(limit))
    }

    fn above_at(&self, mean: f64, limit: f64) -> f64 {
        if self.reach.is_some_and(|(_, high)| limit >= high) {
            return 0.0;
        }
        Normal::new(mean, self.sigma).map_or(f64::NAN, |n| n.above(limit))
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

    /// 1 ±0.3 ends at 0.7 and 1.3, and 0.1 further out when its mean may move by that.
    #[test]
    fn a_sum_gets_no_further_than_its_ends() {
        let part = |ends| Part::Varying {
            shift: 0.0,
            sigma: 0.1,
            ends,
        };
        let s = spread_sum(1.0, &[part(Some((-0.3, 0.3)))], 3.0).unwrap();
        assert!(!s.gets_below(0.7) && s.gets_below(0.701));
        assert!(!s.gets_above(1.3) && s.gets_above(1.299));
        let s = s.drifting(0.1).unwrap();
        assert!(!s.gets_below(0.599) && s.gets_below(0.601));
        assert!(!s.gets_above(1.401) && s.gets_above(1.399));
        let s = spread_sum(1.0, &[part(None)], 3.0).unwrap();
        assert!(s.gets_below(-1e300) && s.gets_above(1e300));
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
        // Not at both ends at once: at the lower one the other limit is 11.4 sigma away.
        assert_eq!(s.outside(Some(0.0), Some(1.0)), s.below(0.0));
        for by in [-0.1, f64::NAN, f64::INFINITY] {
            assert_eq!(s.clone().drifting(by), None);
        }
    }

    /// Four equal variances count as 4 and one as 1. Of 0.36 and 0.64: `1 / (0.1296 + 0.4096)`.
    #[test]
    fn an_effective_count_shows_how_few_parts_matter() {
        let count = |sigmas: &[f64]| {
            let parts: Vec<Part> = sigmas.iter().map(|&s| normal(0.0, s)).collect();
            spread_sum(0.0, &parts, 3.0).unwrap().effective_count()
        };
        close(count(&[0.1, -0.1, 0.1, 0.1]).unwrap(), 4.0);
        close(count(&[0.0, 0.1, 0.0]).unwrap(), 1.0);
        close(count(&[0.3, 0.4]).unwrap(), 1.0 / 0.5392);
        assert_eq!(count(&[0.0, 0.0]), None);
    }

    /// 0.4 with a sigma of 0.1 and a part of +-0.4 against 0 to 0.8: at either end of the mean half
    /// of the sums are outside, never all of them.
    #[test]
    fn the_mean_is_not_at_both_ends_at_once() {
        let parts = [
            normal(0.0, 0.1),
            Part::Between {
                low: -0.4,
                high: 0.4,
            },
        ];
        let s = spread_sum(0.4, &parts, 3.0).unwrap();
        close(s.below(0.0), 0.5);
        close(s.above(0.8), 0.5);
        // Eight sigma to the other limit add nothing.
        close(s.outside(Some(0.0), Some(0.8)), 0.5);
        close(s.outside(None, Some(0.8)), 0.5);
        assert_eq!(s.outside(None, None), 0.0);
        // No mean in between is worse, also where both tails count.
        let s = spread_sum(0.4, &[normal(0.0, 0.5), parts[1]], 3.0).unwrap();
        let worst = s.outside(Some(0.0), Some(0.8));
        for step in 0..=80 {
            let mean = f64::from(step) * 0.01;
            let at = s.below_at(mean, 0.0) + s.above_at(mean, 0.8);
            assert!(at <= worst + 1e-15, "{at} at {mean}, not {worst}");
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
        // Ends of its own do not make up for a mean nobody knows.
        for shift in [f64::NAN, f64::INFINITY] {
            let part = Part::Varying {
                shift,
                sigma: 1.0,
                ends: Some((-1.0, 1.0)),
            };
            assert_eq!(spread_sum(0.0, &[part], 3.0), None, "{part:?}");
        }
        // Neither squares past a double nor squares below one lose the sum: 3 and 4 give 5.
        for scale in [1e200, 1e-200] {
            let s = spread_sum(
                0.0,
                &[normal(0.0, 3.0 * scale), normal(0.0, -4.0 * scale)],
                1.0,
            );
            assert!((s.unwrap().sigma / scale - 5.0).abs() < 1e-14);
        }
        let still = spread_sum(2.0, &[normal(0.0, 0.0)], 3.0).unwrap();
        assert_eq!((still.min, still.max, still.shares[0]), (2.0, 2.0, 0.0));
        assert_eq!((still.below(2.0), still.above(1.9)), (0.0, 1.0));
    }
}
