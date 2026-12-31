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

    /// The share of good trials among those that were solved. `None` when none was.
    #[must_use]
    pub fn good_share_of_solved(&self) -> Option<f64> {
        let solved = self.good + self.failed();
        (solved > 0).then(|| self.good as f64 / solved as f64)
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

    /// The failure rates the counts leave possible with this `confidence`, for a number of trials
    /// fixed beforehand: the lower one if every unsolved trial was good, the upper one if every one
    /// failed. Each end takes half of the doubt. Where no trial failed for certain the lower one is 0
    /// without any, and where all did or may have the upper one is 1, so the other end takes it all.
    /// As that is chosen after counting, the range holds the true rate a little less often than
    /// `confidence` says, and much less often at a low one. `confidence` is at least 0.5 and below 1,
    /// whatever was counted.
    pub fn failure_limits(&self, confidence: f64) -> Result<FailureLimits, LimitRefused> {
        // Before half of the doubt goes to each end, which would lift a lower one into the range.
        if !(0.5..1.0).contains(&confidence) {
            return Err(LimitRefused::Confidence);
        }
        let trials = self.trials();
        let (least, most) = (self.failed(), self.failed() + self.unsolved);
        let one_sided = least == 0 || most == trials;
        let side = if one_sided {
            confidence
        } else {
            0.5 * (1.0 + confidence)
        };
        Ok(FailureLimits {
            rate: RateRange {
                min: failure_rate_lower(least, trials, side)?,
                max: failure_rate_upper(most, trials, side)?,
            },
            one_sided,
        })
    }
}

/// The failure rates that counts leave possible.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FailureLimits {
    /// The lowest and the highest, 0 to 1.
    pub rate: RateRange,
    /// Only one end is in doubt and has the whole confidence.
    pub one_sided: bool,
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
        assert_eq!(counts.good_share_of_solved(), Some(90.0 / 98.0));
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
        // The unsolved ones good, then failed; both ends in doubt.
        assert_eq!(limits.rate.min, failure_rate_lower(8, 100, 0.975).unwrap());
        assert_eq!(limits.rate.max, failure_rate_upper(10, 100, 0.975).unwrap());
        assert!(!limits.one_sided);
    }

    /// The concept's example (#36588): 81 of 10,000 are 0.81 %, with a 95 % range of 0.64 to 1.01 %.
    #[test]
    fn a_count_of_failures_has_a_range() {
        let counts = TrialCounts {
            good: 9_919,
            outside: 81,
            ..TrialCounts::default()
        };
        let rate = counts.failure_limits(0.95).unwrap().rate;
        assert_eq!((rate.min * 1e4).round(), 64.0);
        assert_eq!((rate.max * 1e4).round(), 101.0);
        let all = TrialCounts {
            not_assembled: 3,
            ..TrialCounts::default()
        };
        let limits = all.failure_limits(0.95).unwrap();
        assert!(limits.one_sided && limits.rate.max == 1.0);
        assert_eq!(limits.rate.min, failure_rate_lower(3, 3, 0.95).unwrap());
    }

    /// With no failure one end takes all of the doubt, with some and not all each takes half.
    #[test]
    fn the_counts_do_not_decide_which_confidence_is_taken() {
        for failed in [0, 5, 10] {
            let counts = TrialCounts {
                good: 10 - failed,
                outside: failed,
                ..TrialCounts::default()
            };
            for confidence in [-0.5, 0.1, 0.499, 1.0, f64::NAN] {
                assert_eq!(
                    counts.failure_limits(confidence),
                    Err(LimitRefused::Confidence),
                    "{failed} failed, {confidence}"
                );
            }
            let limits = counts.failure_limits(0.5).unwrap();
            assert_eq!(limits.one_sided, failed != 5);
        }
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
        assert!(limits.one_sided && limits.rate.min == 0.0);
        assert_eq!((limits.rate.max * 1e8).round() / 100.0, 299.53);
        // Two unsolved ones may have failed.
        let doubtful = TrialCounts {
            good: 9_998,
            unsolved: 2,
            ..TrialCounts::default()
        };
        assert!(doubtful.failure_limits(0.95).unwrap().rate.max > 2.0 * limits.rate.max);
        assert_eq!(TrialCounts::default().good_share(), None);
        assert_eq!(
            TrialCounts::default().failure_limits(0.95),
            Err(LimitRefused::Trials)
        );
    }
}
