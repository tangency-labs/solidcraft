//! Probabilities of a normally distributed value, accurate far out in the tails.
//!
//! `1 - P(below)` loses every digit once the tail is smaller than a rounding error (about eight
//! standard deviations), and failure rates are tails. Each side is therefore computed as a tail of
//! its own, from the complementary error function: `P(Z > z) = erfc(z / sqrt 2) / 2` (M. Abramowitz
//! and I. A. Stegun, Handbook of Mathematical Functions, 1964, 7.1.2 and 26.2.29).

use crate::det;

/// Why a normal distribution cannot be formed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NormalRefused {
    /// The mean is not a finite number.
    Mean,
    /// The standard deviation is negative or not a finite number.
    Sigma,
}

impl std::fmt::Display for NormalRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Mean => "the mean must be a finite number",
            Self::Sigma => "the standard deviation must be zero or a positive finite number",
        })
    }
}

impl std::error::Error for NormalRefused {}

/// The probability that a standard normal value (mean 0, standard deviation 1) is above `z`. NaN
/// for NaN.
#[must_use]
pub fn standard_normal_above(z: f64) -> f64 {
    0.5 * det::erfc(z * std::f64::consts::FRAC_1_SQRT_2)
}

/// A normal distribution. A standard deviation of zero is a value that never varies.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Normal {
    mean: f64,
    sigma: f64,
}

impl Normal {
    /// The distribution with this mean and standard deviation.
    pub fn new(mean: f64, sigma: f64) -> Result<Self, NormalRefused> {
        if !mean.is_finite() {
            return Err(NormalRefused::Mean);
        }
        if !sigma.is_finite() || sigma < 0.0 {
            return Err(NormalRefused::Sigma);
        }
        Ok(Self { mean, sigma })
    }

    /// The mean.
    #[must_use]
    pub fn mean(&self) -> f64 {
        self.mean
    }

    /// The standard deviation.
    #[must_use]
    pub fn sigma(&self) -> f64 {
        self.sigma
    }

    /// The probability of a value below `limit`. A value that never varies is not below a limit it
    /// sits on. NaN for a NaN limit.
    #[must_use]
    pub fn below(&self, limit: f64) -> f64 {
        self.beyond(self.mean, limit)
    }

    /// The probability of a value above `limit`. A value that never varies is not above a limit it
    /// sits on. NaN for a NaN limit.
    #[must_use]
    pub fn above(&self, limit: f64) -> f64 {
        self.beyond(limit, self.mean)
    }

    /// The probability of being further than `far - near` out on one side of the mean.
    fn beyond(&self, far: f64, near: f64) -> f64 {
        let margin = far - near;
        if margin.is_nan() {
            f64::NAN
        } else if self.sigma > 0.0 {
            // Two numbers can lie further apart than the largest number, their halves cannot.
            let z = if margin.is_finite() {
                margin / self.sigma
            } else {
                2.0 * ((0.5 * far - 0.5 * near) / self.sigma)
            };
            standard_normal_above(z)
        } else if margin < 0.0 {
            1.0
        } else {
            0.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(got: f64, want: f64, relative: f64) {
        assert!((got / want - 1.0).abs() < relative, "{got:e}, not {want:e}");
    }

    /// The reference values are the Mills ratio's continued fraction (Abramowitz and Stegun
    /// 26.2.14) in 80-digit decimal arithmetic. The bound allows for the rounding of `z / sqrt 2`,
    /// which the exponential raises by `z^2`: 37^2 * 1.1e-16 = 1.5e-13.
    #[test]
    fn a_tail_keeps_its_digits_far_out() {
        for (z, tail) in [
            (0.0, 0.5),
            (1.0, 1.58655253931457051415e-1),
            (3.6, 1.59108590157533879665e-4),
            (6.0, 9.86587645037698140701e-10),
            (10.0, 7.61985302416052606597e-24),
            (20.0, 2.75362411860623369508e-89),
            (37.0, 5.72557122252457682268e-300),
        ] {
            close(standard_normal_above(z), tail, 1e-12);
            close(standard_normal_above(-z), 1.0 - tail, 1e-15);
        }
        assert_eq!(standard_normal_above(f64::INFINITY), 0.0);
        assert_eq!(standard_normal_above(f64::NEG_INFINITY), 1.0);
        assert!(standard_normal_above(f64::NAN).is_nan());
    }

    /// Mean 0.4 and sigma 1/6 put the limit 0 at 2.4 sigma (8,198 ppm) and 1 at 3.6 (159 ppm).
    #[test]
    fn an_off_centre_mean_fails_mostly_on_its_near_side() {
        let gap = Normal::new(0.4, 0.166667).unwrap();
        assert_eq!((gap.below(0.0) * 1e6).round(), 8198.0);
        assert_eq!((gap.above(1.0) * 1e6).round(), 159.0);
        close(gap.below(0.4), 0.5, 1e-15);
    }

    /// The limit is two standard deviations of 1e308 from the mean, further than the largest number.
    #[test]
    fn a_margin_past_the_largest_number_is_still_a_number_of_sigmas() {
        let two_sigma = 2.27501319481792072003e-2;
        close(
            Normal::new(-1e308, 1e308).unwrap().above(1e308),
            two_sigma,
            1e-12,
        );
        close(
            Normal::new(1e308, 1e308).unwrap().below(-1e308),
            two_sigma,
            1e-12,
        );
        let narrow = Normal::new(1e308, 1e-5).unwrap();
        assert_eq!(narrow.below(f64::INFINITY), 1.0);
        assert_eq!(narrow.above(f64::INFINITY), 0.0);
    }

    #[test]
    fn a_value_that_never_varies_is_on_one_side_of_a_limit() {
        let fixed = Normal::new(2.0, 0.0).unwrap();
        assert_eq!([1.0, 2.0, 3.0].map(|x| fixed.below(x)), [0.0, 0.0, 1.0]);
        assert_eq!([1.0, 2.0, 3.0].map(|x| fixed.above(x)), [1.0, 0.0, 0.0]);
        assert!(fixed.below(f64::NAN).is_nan() && fixed.above(f64::NAN).is_nan());
    }

    #[test]
    fn numbers_that_form_no_distribution_are_refused() {
        for mean in [f64::NAN, f64::INFINITY] {
            assert_eq!(Normal::new(mean, 1.0), Err(NormalRefused::Mean));
        }
        for sigma in [-1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(Normal::new(0.0, sigma), Err(NormalRefused::Sigma));
        }
    }
}
