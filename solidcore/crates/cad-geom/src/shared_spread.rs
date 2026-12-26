//! Values that vary partly by causes they share, such as two seats machined in one clamping.
//!
//! Each value is its mean plus what each shared cause adds plus something of its own, all
//! independent of each other: `x_i = m_i + sum_k(f_ik s_k z_k) + r_i z_i`. A value's spread is known
//! as a whole, so the shared parts are taken out of it: `r_i^2 = sigma_i^2 - sum_k((f_ik s_k)^2)`.
//! In a weighted sum a shared cause adds one spread, `s_k` times the sum of its factors with their
//! weights: a difference cancels it and a sum adds it up. The variances of the causes and of the
//! values' own parts are then all positive and add up, which a list of correlations cannot offer.

use crate::linear_range::{FactorSum, UNIT};

/// The spread a value has of its own when `shared` are the parts of its standard deviation `sigma`
/// that come from shared causes, in any sign. `rounding` is how far `sigma` may be from the exact one:
/// one taken from two sizes carries their rounding, which is large beside a narrow spread. 0 where
/// the shared parts make up all of it but for rounding. `None` when they are more than it, or a
/// number is negative (`sigma`, `rounding`) or not finite.
#[must_use]
pub fn own_spread(sigma: f64, rounding: f64, shared: &[f64]) -> Option<f64> {
    let numbers = sigma.is_finite() && rounding.is_finite() && shared.iter().all(|s| s.is_finite());
    if !numbers || sigma < 0.0 || rounding < 0.0 {
        return None;
    }
    if sigma == 0.0 {
        return shared.iter().all(|s| *s == 0.0).then_some(0.0);
    }
    // As parts of `sigma`, so no square overflows or vanishes.
    let taken: f64 = shared.iter().map(|s| (s / sigma) * (s / sigma)).sum();
    let left = 1.0 - taken;
    // The rounding of the numbers given, and of a square and an addition for each. An error in
    // `sigma` counts twice in its square. Beyond a millionth it is no longer rounding to forgive.
    let rounding =
        8.0 * (shared.len() as f64 + 1.0) * f64::EPSILON + (2.0 * (rounding / sigma)).min(1e-6);
    if left < -rounding {
        None
    } else if left <= rounding {
        Some(0.0)
    } else {
        Some(sigma * left.sqrt())
    }
}

/// A value that a shared cause acts on, as a weighted sum takes it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Load {
    /// The value's weight in the sum.
    pub weight: f64,
    /// How far `weight` may be from the exact one. One added up from several is off by more than its
    /// own size tells.
    pub rounding: f64,
    /// How far the value moves for each unit of the cause.
    pub factor: f64,
}

/// What a shared cause with the standard deviation `sigma` adds to a weighted sum's spread, with a
/// sign that says nothing. 0 where the `loads` cancel but for rounding, as weights of 0.1, 0.2 and
/// -0.3 do for values that all follow the cause alike.
#[must_use]
pub fn shared_part(sigma: f64, loads: &[Load]) -> f64 {
    let mut sum = FactorSum::default();
    for load in loads {
        let part = load.weight * load.factor;
        // The factor as it is stored and the product round by a `UNIT` each.
        sum.add(
            part,
            load.rounding * load.factor.abs() + 2.0 * UNIT * part.abs(),
        );
    }
    sigma * sum.total().0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A value named with each of `weights`.
    fn load(weights: &[f64], factor: f64) -> Load {
        let mut sum = FactorSum::default();
        for weight in weights {
            sum.add(*weight, UNIT * weight.abs());
        }
        let (weight, rounding) = sum.total();
        Load {
            weight,
            rounding,
            factor,
        }
    }

    /// Seats of 0.02 and 0.01 that share 0.01: the first keeps `sqrt(3e-4)`, the second nothing.
    /// `A - B` is then `sqrt(3e-4)` wide, `A + B` `sqrt(3e-4 + 0.02^2)`.
    #[test]
    fn a_shared_cause_cancels_in_a_difference_and_adds_up_in_a_sum() {
        let own = [0.02, 0.01].map(|sigma| own_spread(sigma, 0.0, &[0.01]).unwrap());
        assert!((own[0] - 3e-4_f64.sqrt()).abs() < 1e-16);
        assert_eq!(own[1], 0.0);
        let sum = |sign: f64| {
            let shared = shared_part(0.01, &[load(&[1.0], 1.0), load(&[sign], 1.0)]);
            (own[0] * own[0] + own[1] * own[1] + shared * shared).sqrt()
        };
        assert!((sum(-1.0) - 3e-4_f64.sqrt()).abs() < 1e-16);
        assert!((sum(1.0) - 7e-4_f64.sqrt()).abs() < 1e-16);
    }

    /// 0.1, 0.2 and -0.3 cancel as weights and as factors, in any order. So does a value named with
    /// 1.1 and -1 beside one of -0.1: that 0.1 is off by 8.9e-17, more than its own size tells.
    #[test]
    fn a_shared_cause_cancels_whatever_rounding_leaves() {
        let [a, b, c] = [0.1, 0.2, -0.3];
        for [a, b, c] in [[a, b, c], [c, b, a], [b, c, a]] {
            let weights = [load(&[a], 1.0), load(&[b], 1.0), load(&[c], 1.0)];
            let factors = [load(&[1.0], a), load(&[1.0], b), load(&[1.0], c)];
            assert_eq!([weights, factors].map(|l| shared_part(0.02, &l)), [0.0; 2]);
        }
        let named_twice = [load(&[1.1, -1.0], 1.0), load(&[-0.1], 1.0)];
        assert_eq!(shared_part(0.02, &named_twice), 0.0);
        // What is left on paper stays.
        let nearly = [load(&[1.0], 1.0), load(&[-0.999_999], 1.0)];
        assert_eq!(shared_part(0.02, &nearly), 0.02 * (1.0 - 0.999_999));
        assert_eq!(shared_part(0.02, &[load(&[1e-9], -0.5)]), 0.02 * -5e-10);
        // So does what passes a double.
        let large = [load(&[1e200], 1e200), load(&[-1.0], 1.0)];
        assert_eq!(shared_part(0.02, &large), f64::INFINITY);
    }

    /// 0.012 and 0.016 make up 0.02 (3, 4, 5) and leave nothing; a millionth more is too much.
    #[test]
    fn shared_parts_are_taken_out_of_the_whole() {
        assert_eq!(own_spread(0.02, 0.0, &[0.012, -0.016]), Some(0.0));
        assert_eq!(own_spread(0.02, 0.0, &[0.012, 0.016_001]), None);
        assert_eq!(own_spread(0.3 / 3.0, 0.0, &[0.1]), Some(0.0));
        assert_eq!(own_spread(0.02, 0.0, &[]), Some(0.02));
        assert_eq!(own_spread(0.0, 0.0, &[0.0]), Some(0.0));
        assert_eq!(own_spread(0.0, 0.0, &[1e-300]), None);
        assert!((own_spread(5e200, 0.0, &[3e200]).unwrap() / 4e200 - 1.0).abs() < 1e-15);
        assert_eq!(own_spread(1e-300, 0.0, &[1e300]), None);
        // 0.01 from sizes of 9.97 and 10.03, off by 2e-16: all of it may be shared, on either side.
        let sigma = 0.5 * ((10.03 - 10.0) - (9.97 - 10.0)) / 3.0;
        for sigma in [sigma, 0.02 - sigma] {
            assert_eq!(own_spread(sigma, 3e-15, &[0.01]), Some(0.0), "{sigma}");
        }
        assert_eq!(own_spread(sigma, 0.0, &[0.01]), None);
        // However large the rounding is said to be, a part in a thousand is none.
        assert_eq!(own_spread(1.0, 1.0, &[1.001]), None);
        assert!(own_spread(1.0, 1.0, &[0.999]).unwrap() > 0.04);
        for bad in [f64::NAN, f64::INFINITY] {
            assert_eq!(own_spread(1.0, bad, &[]), None);
            assert_eq!(own_spread(bad, 0.0, &[]), None);
            assert_eq!(own_spread(1.0, 0.0, &[bad]), None);
        }
        assert_eq!(own_spread(-1.0, 0.0, &[]), None);
        assert_eq!(own_spread(1.0, -1.0, &[]), None);
    }
}
