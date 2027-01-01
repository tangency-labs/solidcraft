//! Samples that follow one another from a seed, the normal distribution's probability, and quantiles
//! and spread of samples. How wide a tolerance spreads is [`ProcessKind::sigma`]'s. Its `Draws` give
//! each trial its own numbers; here each sample takes the next ones of a single sequence, an order
//! that published results depend on.
//!
//! Plain numbers in and out, and the same bits on every platform: `ln`, `cos` and `exp` are
//! [`crate::det`]'s, everything else is `+ - * /` and `sqrt`, which IEEE 754 rounds one way only.
//! The order of operations is part of the result (a tolerance stack's replies are pinned to the
//! last bit), so do not regroup a formula here.
//!
//! Sources: G. L. Steele, D. Lea & C. H. Flood, *Fast splittable pseudorandom number generators*,
//! OOPSLA 2014 (`SplitMix64`); G. E. P. Box & M. E. Muller, *A Note on the Generation of Random
//! Normal Deviates*, Ann. Math. Statist. 29(2), 1958; M. Abramowitz & I. A. Stegun, *Handbook of
//! Mathematical Functions*, NBS Applied Mathematics Series 55, 1964, eq. 7.1.26 (error function
//! rational approximation).

use crate::det::DetMath;
use crate::process_spread::{GOLDEN, ProcessKind, mix};

/// One `SplitMix64` sequence, its numbers taken one after another, bit-identical on every platform.
/// The step and the mixing are [`process_spread`](crate::process_spread)'s; only the order of the
/// draws is its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    /// The generator for `seed`. Equal seeds give equal sequences.
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    /// The next 64 random bits.
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(GOLDEN);
        mix(self.state)
    }

    /// Uniform sample strictly inside `(0, 1)`, so its logarithm is always finite.
    pub fn next_open_unit(&mut self) -> f64 {
        const SCALE: f64 = 1.0 / ((1u64 << 53) as f64);
        let bits = self.next_u64() >> 11;
        (bits as f64 + 0.5) * SCALE
    }

    /// Standard normal `N(0, 1)` sample (Box-Muller, two draws a sample).
    pub fn next_normal(&mut self) -> f64 {
        let u1 = self.next_open_unit();
        let u2 = self.next_open_unit();
        (-2.0 * u1.det_ln()).sqrt() * (std::f64::consts::TAU * u2).det_cos()
    }

    /// One sample's distance from the middle of a tolerance that reaches `half` to each side.
    /// `sigma` is the kind's standard deviation ([`ProcessKind::sigma`]); only
    /// [`ProcessKind::Normal`] reads it. A tolerance without width draws nothing.
    pub fn sample(&mut self, kind: ProcessKind, half: f64, sigma: f64) -> f64 {
        if half == 0.0 {
            return 0.0;
        }
        match kind {
            ProcessKind::Normal => self.next_normal() * sigma,
            ProcessKind::Uniform => (2.0 * self.next_open_unit() - 1.0) * half,
            ProcessKind::Triangular => {
                // The sum of two independent U(0, 1) minus 1 has the symmetric triangular density
                // on [-1, 1], with variance 1/6.
                let t = self.next_open_unit() + self.next_open_unit() - 1.0;
                t * half
            }
        }
    }
}

/// Complementary error function by Abramowitz & Stegun eq. 7.1.26 (absolute error below 1.5e-7 for
/// every real `x`).
fn erfc_approx(x: f64) -> f64 {
    let ax = x.abs();
    let t = 1.0 / (1.0 + 0.327_591_1 * ax);
    let poly = t
        * (0.254_829_592
            + t * (-0.284_496_736
                + t * (1.421_413_741 + t * (-1.453_152_027 + t * 1.061_405_429))));
    let r = poly * (-ax * ax).det_exp();
    if x >= 0.0 { r } else { 2.0 - r }
}

/// Standard normal probability `P(Z <= z)`, to within 7.5e-8. 0 for a NaN.
///
/// Kept for [`crate::tolerance_stack`], whose published replies hold this approximation to the last
/// bit. Anything new takes [`crate::normal_tail`], which is accurate far out in the tails as well.
#[must_use]
pub fn normal_cdf(z: f64) -> f64 {
    if z.is_nan() {
        return 0.0;
    }
    (0.5 * erfc_approx(-z / std::f64::consts::SQRT_2)).clamp(0.0, 1.0)
}

/// Quantile `q` (0 to 1) of samples sorted from low to high, linear between neighbours. 0 for no
/// samples.
#[must_use]
pub fn quantile(sorted: &[f64], q: f64) -> f64 {
    let n = sorted.len();
    if n == 0 {
        return 0.0;
    }
    if n == 1 {
        return sorted.first().copied().unwrap_or(0.0);
    }
    let pos = q.clamp(0.0, 1.0) * (n - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = (lo + 1).min(n - 1);
    let frac = pos - lo as f64;
    let a = sorted.get(lo).copied().unwrap_or(0.0);
    let b = sorted.get(hi).copied().unwrap_or(a);
    a + frac * (b - a)
}

/// The mean and the sample standard deviation (divided by `n - 1`; 0 for one sample), summed in the
/// order given. `(0, 0)` for no samples.
#[must_use]
pub fn mean_and_std_dev(samples: &[f64]) -> (f64, f64) {
    let n = samples.len();
    if n == 0 {
        return (0.0, 0.0);
    }
    // From a plain zero: `Iterator::sum` starts at -0.0, which samples of -0.0 would keep.
    let mean = samples.iter().fold(0.0, |sum, x| sum + x) / n as f64;
    if n == 1 {
        return (mean, 0.0);
    }
    let squares: f64 = samples
        .iter()
        .map(|&x| {
            let d = x - mean;
            d * d
        })
        .sum();
    (mean, (squares / (n - 1) as f64).sqrt())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Vigna's published test vector for seed 0 (`splitmix64.c`).
    #[test]
    fn splitmix64_gives_its_reference_sequence() {
        let mut rng = SplitMix64::new(0);
        let got = [rng.next_u64(), rng.next_u64(), rng.next_u64()];
        assert_eq!(
            got,
            [
                0xE220_A839_7B1D_CDAF,
                0x6E78_9E6A_A1B9_65F4,
                0x06C4_5D18_8009_454F
            ]
        );
    }

    /// The approximation stays within its published bound at tabulated probabilities.
    #[test]
    fn normal_cdf_is_within_its_bound() {
        for (z, want) in [
            (0.0, 0.5),
            (-1.0, 0.158_655_253_931_457_05),
            (1.0, 0.841_344_746_068_542_9),
            (-2.0, 0.022_750_131_948_179_21),
            (-3.0, 0.001_349_898_031_630_094_6),
        ] {
            assert!((normal_cdf(z) - want).abs() <= 7.5e-8, "z = {z}");
        }
        assert_eq!(normal_cdf(f64::INFINITY), 1.0);
        assert_eq!(normal_cdf(f64::NEG_INFINITY), 0.0);
        assert_eq!(normal_cdf(f64::NAN), 0.0);
    }

    /// A bounded tolerance's samples stay in it.
    #[test]
    fn bounded_samples_stay_in_the_band() {
        for kind in [ProcessKind::Uniform, ProcessKind::Triangular] {
            let mut rng = SplitMix64::new(3);
            assert!((0..1000).all(|_| rng.sample(kind, 0.25, 0.0).abs() <= 0.25));
        }
    }

    /// A band without width takes no draw, so it cannot shift the samples of the next row.
    #[test]
    fn an_empty_band_draws_nothing() {
        let mut rng = SplitMix64::new(9);
        for kind in [
            ProcessKind::Normal,
            ProcessKind::Uniform,
            ProcessKind::Triangular,
        ] {
            assert_eq!(rng.sample(kind, 0.0, 0.0), 0.0);
        }
        assert_eq!(rng, SplitMix64::new(9));
    }

    /// Hand-worked: 1, 2, 4, 9 has mean 4 and squares 9 + 4 + 0 + 25 = 38.
    #[test]
    fn samples_are_summed_up_by_hand_values() {
        let samples = [1.0, 2.0, 4.0, 9.0];
        assert_eq!(quantile(&samples, 0.5), 3.0);
        assert_eq!(quantile(&samples, 0.0), 1.0);
        assert_eq!(quantile(&samples, 1.0), 9.0);
        assert_eq!(mean_and_std_dev(&samples), (4.0, (38.0_f64 / 3.0).sqrt()));
        assert_eq!(quantile(&[], 0.5), 0.0);
        assert_eq!(quantile(&[7.0], 0.9), 7.0);
        assert_eq!(mean_and_std_dev(&[]), (0.0, 0.0));
        let (mean, spread) = mean_and_std_dev(&[-0.0]);
        assert!(mean == 0.0 && mean.is_sign_positive() && spread == 0.0);
    }
}
