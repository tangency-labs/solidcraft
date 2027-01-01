//! A process whose mean moves over time, and an allowance for planning.
//!
//! A tool wears and a machine is set up again, so the mean of a long run is not where a sample put
//! it. Of a tolerance's half width `t`, a share `m` is given to the mean, which may be anywhere
//! within `m t` of the middle, and the rest `(1 - m) t` to the spread around it. In a sum the first
//! parts add up as in a worst case and the others as independent variation:
//! `sum(m t) + sqrt(sum(((1 - m) t)^2))`. No share leaves the statistical sum, a share of 1 the
//! worst case.

/// How a half width is split.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Drift {
    /// How far the mean may move to each side.
    pub mean: f64,
    /// The half width left for the spread around the mean.
    pub spread: f64,
}

/// Splits `half_width`, of which the mean takes `share` (0 to 1). `None` for another share, or a
/// half width that is negative or not finite.
#[must_use]
pub fn split(half_width: f64, share: f64) -> Option<Drift> {
    ((0.0..=1.0).contains(&share) && half_width.is_finite() && half_width >= 0.0).then_some(Drift {
        mean: share * half_width,
        spread: (1.0 - share) * half_width,
    })
}

/// The half width to plan with: `level` standard deviations, widened by `factor` (at least 1). An
/// allowance from experience, not a statement about how often anything happens. `None` when it is
/// not finite, or for a sigma or level below 0 or a factor below 1.
#[must_use]
pub fn planning_allowance(sigma: f64, level: f64, factor: f64) -> Option<f64> {
    let allowance = factor * (level * sigma);
    (sigma >= 0.0 && level >= 0.0 && factor >= 1.0 && allowance.is_finite()).then_some(allowance)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 0.3 and 0.4: `m 0.7 + (1 - m) 0.5` is 0.5, 0.6 and 0.7 for shares of 0, 0.5 and 1.
    #[test]
    fn a_share_leads_from_the_statistical_sum_to_the_worst_case() {
        for (share, want) in [(0.0, 0.5), (0.5, 0.6), (1.0, 0.7)] {
            let [a, b] = [0.3, 0.4].map(|t| split(t, share).unwrap());
            let sum = a.mean + b.mean + (a.spread * a.spread + b.spread * b.spread).sqrt();
            assert!((sum - want).abs() < 1e-15, "{share}: {sum}");
        }
        for share in [-0.1, 1.1, f64::NAN] {
            assert_eq!(split(1.0, share), None);
        }
        for half_width in [-1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(split(half_width, 0.5), None);
        }
    }

    #[test]
    fn a_planning_allowance_widens_the_statistical_range() {
        assert!((planning_allowance(0.5 / 3.0, 3.0, 1.5).unwrap() - 0.75).abs() < 1e-15);
        assert_eq!(planning_allowance(0.0, 3.0, 1.5), Some(0.0));
        for (sigma, factor) in [
            (0.1, 0.9),
            (-0.1, 1.5),
            (f64::NAN, 1.5),
            (0.1, f64::NAN),
            (1e308, 10.0),
        ] {
            assert_eq!(
                planning_allowance(sigma, 3.0, factor),
                None,
                "{sigma}, {factor}"
            );
        }
    }
}
