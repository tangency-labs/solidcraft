//! What a simulation's trials count, and what the counts say about the rate of good results.
//!
//! A trial that could not be solved is neither good nor bad: nobody knows. The rates are therefore
//! ranges, from every unsolved trial being bad to every one being good.

use crate::failure_limit::{LimitRefused, failure_rate_lower, failure_rate_upper};

/// How trials ended, each counted once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TrialCounts {
    /// Built and within its limits.
    pub good: u64,
    /// Built and outside its limits.
    pub outside: u64,
    /// The parts do not go together.
    pub not_assembled: u64,
    /// The calculation found no answer.
    pub unsolved: u64,
}

/// The lowest and the highest share something may have, 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RateRange {
    /// The lowest.
    pub min: f64,
    /// The highest.
    pub max: f64,
}

impl TrialCounts {
    /// All trials.
    #[must_use]
    pub fn trials(&self) -> u64 {
        self.good + self.failed() + self.unsolved
    }

    /// The trials that failed for certain.
    #[must_use]
    pub fn failed(&self) -> u64 {
        self.outside + self.not_assembled
    }

    /// The share of good trials among those counted. `None` before the first trial.
    #[must_use]
    pub fn good_share(&self) -> Option<RateRange> {
        self.share(self.good)
    }

    /// The share of failed trials among those counted. `None` before the first trial.
    #[must_use]
    pub fn failed_share(&self) -> Option<RateRange> {
        self.share(self.failed())
    }

    fn share(&self, count: u64) -> Option<RateRange> {
        let trials = self.trials();
        (trials > 0).then(|| RateRange {
            min: count as f64 / trials as f64,
            max: (count + self.unsolved) as f64 / trials as f64,
        })
    }

    /// The failure rates the counts leave possible, each end with one-sided `confidence`: the
    /// lower one if every unsolved trial was good, the upper one if every one failed.
    pub fn failure_limits(&self, confidence: f64) -> Result<RateRange, LimitRefused> {
        let trials = self.trials();
        Ok(RateRange {
            min: failure_rate_lower(self.failed(), trials, confidence)?,
            max: failure_rate_upper(self.failed() + self.unsolved, trials, confidence)?,
        })
    }
}

/// The mean, standard deviation and ends of values seen one after another, without keeping them
/// (B. P. Welford, "Note on a method for calculating corrected sums of squares and products",
/// Technometrics 4, 1962). The result depends on the order of the values, not on their batches.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RunningSpread {
    count: u64,
    mean: f64,
    squares: f64,
    ends: Option<RateRange>,
}

impl RunningSpread {
    /// Takes in one value.
    pub fn add(&mut self, value: f64) {
        self.count += 1;
        let before = value - self.mean;
        self.mean += before / self.count as f64;
        self.squares += before * (value - self.mean);
        self.ends = Some(self.ends.map_or(
            RateRange {
                min: value,
                max: value,
            },
            |ends| RateRange {
                min: ends.min.min(value),
                max: ends.max.max(value),
            },
        ));
    }

    /// The mean and the sample standard deviation (0 for one value); `None` without values.
    #[must_use]
    pub fn mean_and_sigma(&self) -> Option<(f64, f64)> {
        match self.count {
            0 => None,
            1 => Some((self.mean, 0.0)),
            n => Some((self.mean, (self.squares / (n - 1) as f64).sqrt())),
        }
    }

    /// The smallest and the largest value; `None` without values.
    #[must_use]
    pub fn ends(&self) -> Option<(f64, f64)> {
        self.ends.map(|ends| (ends.min, ends.max))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The tracker's example (#36593): 90 good, 5 outside, 3 not assembled, 2 unsolved. Between 90
    /// and 92 of 100 are good, between 8 and 10 failed.
    #[test]
    fn unsolved_trials_widen_the_yield_instead_of_counting_either_way() {
        let counts = TrialCounts {
            good: 90,
            outside: 5,
            not_assembled: 3,
            unsolved: 2,
        };
        assert_eq!(counts.trials(), 100);
        assert_eq!(
            counts.good_share(),
            Some(RateRange {
                min: 0.90,
                max: 0.92
            })
        );
        assert_eq!(
            counts.failed_share(),
            Some(RateRange {
                min: 0.08,
                max: 0.10
            })
        );
        let limits = counts.failure_limits(0.95).unwrap();
        assert_eq!(
            limits.min,
            failure_rate_lower(8, 100, 0.95).unwrap(),
            "the unsolved ones good"
        );
        assert_eq!(
            limits.max,
            failure_rate_upper(10, 100, 0.95).unwrap(),
            "the unsolved ones failed"
        );
    }

    #[test]
    fn no_failure_is_no_proof_of_none() {
        let counts = TrialCounts {
            good: 10_000,
            ..TrialCounts::default()
        };
        assert_eq!(
            counts.failed_share(),
            Some(RateRange { min: 0.0, max: 0.0 })
        );
        let limits = counts.failure_limits(0.95).unwrap();
        assert_eq!(limits.min, 0.0);
        assert_eq!((limits.max * 1e8).round() / 100.0, 299.53);
        // Two unsolved ones may have failed.
        let doubtful = TrialCounts {
            good: 9_998,
            unsolved: 2,
            ..TrialCounts::default()
        };
        assert!(doubtful.failure_limits(0.95).unwrap().max > 2.0 * limits.max);
        assert_eq!(TrialCounts::default().good_share(), None);
        assert_eq!(
            TrialCounts::default().failure_limits(0.95),
            Err(LimitRefused::Trials)
        );
    }

    /// 2, 4, 4, 4, 5, 5, 7, 9: mean 5, squares 32, so sqrt(32 / 7). A large offset loses nothing.
    #[test]
    fn a_running_spread_matches_the_sum_of_squares() {
        let mut spread = RunningSpread::default();
        assert_eq!((spread.mean_and_sigma(), spread.ends()), (None, None));
        for value in [2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0] {
            spread.add(1e6 + value);
        }
        let (mean, sigma) = spread.mean_and_sigma().unwrap();
        assert!((mean - 1_000_005.0).abs() < 1e-9);
        assert!((sigma - (32.0_f64 / 7.0).sqrt()).abs() < 1e-9);
        assert_eq!(spread.ends(), Some((1_000_002.0, 1_000_009.0)));
        let mut one = RunningSpread::default();
        one.add(3.0);
        assert_eq!(one.mean_and_sigma(), Some((3.0, 0.0)));
    }
}
