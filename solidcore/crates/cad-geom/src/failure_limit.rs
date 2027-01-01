//! What a count of failures proves about the failure rate: exact binomial confidence limits.
//!
//! A simulation with no failures does not show a rate of zero. These are the one-sided limits of
//! C. J. Clopper and E. S. Pearson ("The use of confidence or fiducial limits illustrated in the
//! case of the binomial", Biometrika 26, 1934): the upper limit is the rate at which so few
//! failures would be only `1 - confidence` likely. For a two-sided interval of confidence `c`, take
//! both limits at `(1 + c) / 2`.

use crate::det;

/// The most trials a limit is computed for. The work grows with the square root of the trials.
pub const MAX_LIMIT_TRIALS: u64 = 100_000_000;

/// The most halvings of the interval a rate is searched in: enough to come down from 1 to the
/// smallest limit there is (about 1e-16 / [`MAX_LIMIT_TRIALS`], 80 halvings) and then to run out
/// of its 53 bits.
const MAX_HALVINGS: usize = 200;

/// Why a limit cannot be computed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimitRefused {
    /// No trials, or more than [`MAX_LIMIT_TRIALS`].
    Trials,
    /// More failures than trials.
    Failures,
    /// The confidence is not at least 0.5 and below 1.
    Confidence,
}

impl std::fmt::Display for LimitRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Trials => write!(f, "the number of trials must be 1 to {MAX_LIMIT_TRIALS}"),
            Self::Failures => f.write_str("there cannot be more failures than trials"),
            Self::Confidence => f.write_str("the confidence must be at least 0.5 and below 1"),
        }
    }
}

impl std::error::Error for LimitRefused {}

/// The failure rate that `failures` in `trials` show is not exceeded, with one-sided `confidence`.
pub fn failure_rate_upper(
    failures: u64,
    trials: u64,
    confidence: f64,
) -> Result<f64, LimitRefused> {
    let doubt = checked_doubt(failures, trials, confidence)?;
    if failures == trials {
        return Ok(1.0);
    }
    if failures == 0 {
        // (1 - p)^n = doubt.
        return Ok(-det::exp_m1(det::ln(doubt) / trials as f64));
    }
    // So few failures get less likely as the rate rises.
    let seen = failures as f64 / trials as f64;
    Ok(rate_between(seen, 1.0, |p| {
        at_most(failures, trials, p, 1.0 - p) > doubt
    }))
}

/// The failure rate that `failures` in `trials` show is exceeded, with one-sided `confidence`.
pub fn failure_rate_lower(
    failures: u64,
    trials: u64,
    confidence: f64,
) -> Result<f64, LimitRefused> {
    let doubt = checked_doubt(failures, trials, confidence)?;
    if failures == 0 {
        return Ok(0.0);
    }
    if failures == trials {
        // p^n = doubt.
        return Ok(det::exp(det::ln(doubt) / trials as f64));
    }
    // So many failures are so few passes. They get more likely as the rate rises.
    let seen = failures as f64 / trials as f64;
    Ok(rate_between(0.0, seen, |p| {
        at_most(trials - failures, trials, 1.0 - p, p) < doubt
    }))
}

/// `1 - confidence`, once the counts and the confidence are ones a limit exists for.
fn checked_doubt(failures: u64, trials: u64, confidence: f64) -> Result<f64, LimitRefused> {
    if trials == 0 || trials > MAX_LIMIT_TRIALS {
        return Err(LimitRefused::Trials);
    }
    if failures > trials {
        return Err(LimitRefused::Failures);
    }
    // From one half up the limit is on its own side of the rate seen, because the median of the
    // failures at that rate is the count seen.
    if !(0.5..1.0).contains(&confidence) {
        return Err(LimitRefused::Confidence);
    }
    Ok(1.0 - confidence)
}

/// The rate between `low` and `high` up to which `short` holds (it is true, then false).
fn rate_between(mut low: f64, mut high: f64, short: impl Fn(f64) -> bool) -> f64 {
    for _ in 0..MAX_HALVINGS {
        let middle = low + 0.5 * (high - low);
        if middle <= low || middle >= high {
            break;
        }
        if short(middle) {
            low = middle;
        } else {
            high = middle;
        }
    }
    low + 0.5 * (high - low)
}

/// What Stirling's formula `(n + 1/2) ln n - n + ln(2 pi) / 2` leaves of `ln (n!)`, for `n` of at
/// least 1.
fn beyond_stirling(n: f64) -> f64 {
    // The next term of the series, 1 / (1188 n^9), is 1e-14 at 16.
    if n >= 16.0 {
        let v = 1.0 / (n * n);
        return (1.0 / 12.0 - (1.0 / 360.0 - (1.0 / 1260.0 - v / 1680.0) * v) * v) / n;
    }
    let half_ln_two_pi = 0.918_938_533_204_672_7;
    det::ln_gamma(n + 1.0) - ((n + 0.5) * det::ln(n) - n + half_ln_two_pi)
}

/// `x ln(x / mean) - (x - mean)`, given `above = x - mean`: what being off its mean costs a count.
fn deviance(x: f64, mean: f64, above: f64) -> f64 {
    x * det::ln_1p(above / mean) - above
}

/// The probability of at most `count` events in `trials`, each of probability `p` (`q` is
/// `1 - p`), for `0 < count < trials` and `p` no lower than `count / trials`. There each term of
/// the sum is smaller than the one above it, so the sum runs down from `count` and stops when the
/// terms no longer count, after some multiple of `sqrt(trials)` of them.
///
/// The first term is taken apart so that no large logarithms cancel (C. Loader, "Fast and accurate
/// computation of binomial probabilities", 2000): those of the factorials' Stirling formulas go into
/// the deviances of the two counts, which are small wherever the term is not.
fn at_most(count: u64, trials: u64, p: f64, q: f64) -> f64 {
    let (k, n) = (count as f64, trials as f64);
    let others = n - k;
    // The smaller of the two probabilities has the digits.
    let above = if p < q { k - n * p } else { n * q - others };
    let ln_scaled = beyond_stirling(n)
        - beyond_stirling(k)
        - beyond_stirling(others)
        - deviance(k, n * p, above)
        - deviance(others, n * q, -above);
    let mut term = det::exp(ln_scaled) * (n / (std::f64::consts::TAU * k * others)).sqrt();
    let mut sum = term;
    let odds = q / p;
    let mut i = k;
    while i > 0.0 && term > sum * 1e-18 {
        term *= i / (n - i + 1.0) * odds;
        sum += term;
        i -= 1.0;
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(got: f64, want: f64, relative: f64) {
        assert!((got / want - 1.0).abs() < relative, "{got:e}, not {want:e}");
    }

    /// `1 - 0.05^(1/10000)` = 299.53 ppm.
    #[test]
    fn no_failure_in_ten_thousand_trials_still_allows_300_ppm() {
        let upper = failure_rate_upper(0, 10_000, 0.95).unwrap();
        close(upper, 2.995283597766120093e-4, 1e-13);
        assert_eq!((upper * 1e8).round() / 100.0, 299.53);
        assert_eq!(failure_rate_lower(0, 10_000, 0.95), Ok(0.0));
    }

    /// The reference limits solve the binomial sum in 80-digit decimal arithmetic.
    #[test]
    fn a_count_of_failures_bounds_the_rate_on_both_sides() {
        for (failures, trials, confidence, lower, upper) in [
            (
                1,
                10_000,
                0.95,
                5.129316283767299801e-6,
                4.742976591654368784e-4,
            ),
            (
                5,
                10_000,
                0.95,
                1.970349563609188237e-4,
                1.051013718638481879e-3,
            ),
            (
                82,
                10_000,
                0.975,
                6.526863564763727986e-3,
                1.016828050626398997e-2,
            ),
            (3, 20, 0.9, 5.641789624311600132e-2, 3.041868114074787284e-1),
            (
                500,
                1_000_000,
                0.95,
                4.638053461282456775e-4,
                5.383661633179478256e-4,
            ),
            // Few failures in the most trials: `ln (n!)` is 1.7e9 there, and its digits run out.
            (
                1,
                MAX_LIMIT_TRIALS,
                0.95,
                5.129329437439552318e-10,
                4.743864429588649049e-8,
            ),
            (
                20,
                MAX_LIMIT_TRIALS,
                0.975,
                1.221651999975658180e-7,
                3.088837622105292393e-7,
            ),
        ] {
            close(
                failure_rate_lower(failures, trials, confidence).unwrap(),
                lower,
                1e-9,
            );
            close(
                failure_rate_upper(failures, trials, confidence).unwrap(),
                upper,
                1e-9,
            );
        }
    }

    /// One failure in two: at most one means not both, `1 - p^2 = 0.05`. All failing: `p^3 = 0.05`.
    /// What fails and what passes can change places: the limits mirror.
    #[test]
    fn small_counts_match_their_closed_forms() {
        close(
            failure_rate_upper(1, 2, 0.95).unwrap(),
            0.95_f64.sqrt(),
            1e-13,
        );
        close(
            failure_rate_lower(1, 2, 0.95).unwrap(),
            1.0 - 0.95_f64.sqrt(),
            1e-13,
        );
        close(
            failure_rate_lower(3, 3, 0.95).unwrap(),
            det::cbrt(0.05),
            1e-13,
        );
        assert_eq!(failure_rate_upper(3, 3, 0.95), Ok(1.0));
        let passes = 1.0 - failure_rate_lower(993, 1000, 0.99).unwrap();
        close(failure_rate_upper(7, 1000, 0.99).unwrap(), passes, 1e-11);
    }

    /// The largest count allowed: near the middle the limit is the normal approximation's
    /// `0.5 + 1.644854 * sqrt(0.25 / n)` = 0.5000822427, to `1 / n`.
    #[test]
    fn the_most_trials_allowed_still_give_a_limit() {
        let upper = failure_rate_upper(MAX_LIMIT_TRIALS / 2, MAX_LIMIT_TRIALS, 0.95).unwrap();
        assert!((upper - 0.500_082_242_7).abs() < 1e-8, "{upper}");
        let lower = failure_rate_lower(1, MAX_LIMIT_TRIALS, 1.0 - f64::EPSILON).unwrap();
        // n * p = 2.2e-16.
        close(lower, f64::EPSILON / MAX_LIMIT_TRIALS as f64, 1e-6);
    }

    #[test]
    fn counts_and_confidences_without_a_limit_are_refused() {
        for limit in [failure_rate_upper, failure_rate_lower] {
            assert_eq!(limit(0, 0, 0.95), Err(LimitRefused::Trials));
            assert_eq!(limit(0, u64::MAX, 0.95), Err(LimitRefused::Trials));
            assert_eq!(limit(4, 3, 0.95), Err(LimitRefused::Failures));
            for confidence in [f64::NAN, -1.0, 0.0, 0.49, 1.0, f64::INFINITY] {
                assert_eq!(limit(1, 3, confidence), Err(LimitRefused::Confidence));
            }
        }
    }
}
