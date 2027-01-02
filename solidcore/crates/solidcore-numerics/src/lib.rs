//! solidcore's lowest maths (docs/layers.md §1): plain-number functions every crate above may
//! call, with no kernel type and no dependency. Applications may depend on it directly.
//!
//! It holds small dense linear algebra, the one-ulp steps certified bounds round outward with (`next_up`,
//! `next_down`) and `powi`, moved here unchanged from `solidcore-nurbs`, which re-exports them,
//! and scale factors stepped from one ([`quantise_factors`]).
#![forbid(unsafe_code)]

pub mod linalg;
pub mod tangent;

/// The next double above `x` (`f64::next_up` needs Rust 1.86; the MSRV is 1.85). The
/// sign branches prevent integer wrap: positive finite bits are below +infinity's, and
/// negative nonzero bits are above the sign bit. NaN and +infinity are returned as is.
#[must_use]
pub fn next_up(x: f64) -> f64 {
    if x.is_nan() || x == f64::INFINITY {
        x
    } else if x == 0.0 {
        f64::from_bits(1)
    } else if x > 0.0 {
        f64::from_bits(x.to_bits() + 1)
    } else {
        f64::from_bits(x.to_bits() - 1)
    }
}

/// The next double below `x`, using the same MSRV-compatible primitive as
/// [`next_up`]. Both signed zeros step to the negative minimum subnormal;
/// negative infinity and NaN (including its sign and payload) are unchanged.
#[must_use]
pub fn next_down(x: f64) -> f64 {
    if x.is_nan() {
        x
    } else {
        -next_up(-x)
    }
}

/// `x^n` for an integer `n`, the same bits on every target: binary exponentiation from the
/// low bit of `|n|`, then one reciprocal for a negative `n`. These are the products, in the
/// order, of `__powidf2` (compiler-builtins, libgcc), which `f64::powi` calls on Linux and
/// macOS when `n` is not a constant, and of LLVM's expansion of a constant `powi`; on
/// `*-pc-windows-msvc` `f64::powi` calls the C runtime's `pow(x, n as f64)` instead, which
/// rounds differently. The kernel takes it as `det::powi`.
#[must_use]
#[inline]
pub fn powi(x: f64, n: i32) -> f64 {
    let mut base = x;
    let mut e = n.unsigned_abs();
    let mut acc = 1.0_f64;
    loop {
        if e & 1 != 0 {
            acc *= base;
        }
        e >>= 1;
        if e == 0 {
            break;
        }
        base *= base;
    }
    if n < 0 {
        1.0 / acc
    } else {
        acc
    }
}

/// 2^52 steps: beyond it adjacent whole steps cannot be represented reliably.
const MAX_STEPS: f64 = 4_503_599_627_370_496.0;

/// Scale factors stepped to `1 + k * step` for a whole `k`, so a factor of one stays one. A
/// factor that would step to zero or below takes the smallest positive one of the steps
/// instead. `None` for a step that is not finite and positive, or a factor that is not finite.
#[must_use]
pub fn quantise_factors(factors: [f64; 3], step: f64) -> Option<[f64; 3]> {
    if !step.is_finite() || step <= 0.0 {
        return None;
    }
    // The smallest whole `k` with `1 + k * step` above zero. For a step that divides one, such
    // as 1/49, the division can round to a `k` one too low, where `1 + k * step` is zero but for
    // the rounding of the step and of the product: within `f64::EPSILON`, whatever the step.
    let mut lowest = (-1.0 / step).floor() + 1.0;
    if 1.0 + lowest * step <= f64::EPSILON {
        lowest += 1.0;
    }
    let mut out = [1.0; 3];
    for (stepped, factor) in out.iter_mut().zip(factors) {
        if !factor.is_finite() {
            return None;
        }
        let count = ((factor - 1.0) / step).round().max(lowest);
        if count.abs() > MAX_STEPS {
            return None;
        }
        *stepped = 1.0 + count * step;
    }
    out.iter().all(|f| f.is_finite() && *f > 0.0).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_factors_step_from_one_and_stay_positive() {
        let close = |got: [f64; 3], want: [f64; 3]| {
            got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-12)
        };
        // 1.234 is 2.34 steps of 0.1 above one: two steps, 1.2. 0.87 is 1.3 steps below: 0.9.
        // An untouched axis stays exactly one.
        let got = quantise_factors([1.234, 0.87, 1.0], 0.1).unwrap();
        assert!(close(got, [1.2, 0.9, 1.0]), "{got:?}");
        assert_eq!(got[2], 1.0);
        // 1.13 is 0.52 quarter steps above one: 1.25; 2.6 is 6.4 quarter steps: 2.5.
        assert!(close(
            quantise_factors([1.13, 2.6, 1.0], 0.25).unwrap(),
            [1.25, 2.5, 1.0]
        ));
        // 0.04 is 9.6 steps of 0.1 below one; ten would reach zero, so it keeps nine: 0.1. With a
        // step of 0.3 the smallest positive factor is 1 - 3 * 0.3 = 0.1; with a step of 2 it is one.
        assert!(close(quantise_factors([0.04; 3], 0.1).unwrap(), [0.1; 3]));
        assert!(close(quantise_factors([0.001; 3], 0.3).unwrap(), [0.1; 3]));
        assert!(close(quantise_factors([0.2; 3], 2.0).unwrap(), [1.0; 3]));
        // A step of 1/49: 48 steps down is 1/49, the smallest positive factor. The 49th reaches
        // zero (in floating point a rounding error above it), which no scale may take.
        let got = quantise_factors([0.001; 3], 1.0 / 49.0).unwrap();
        assert!(close(got, [1.0 / 49.0; 3]), "{got:?}");
        // In steps of 10^10 the factors around these are 1 - 10^10, one and 1 + 10^10: all three
        // are nearest one, which stays exactly one.
        assert_eq!(quantise_factors([1.0, 0.5, 3.0], 1e10), Some([1.0; 3]));
        // A step of 1/(10^9 + 1): 10^9 steps down is 1 - 10^9/(10^9 + 1), the step itself and the
        // smallest positive factor, though the rounding error at zero is no smaller for it.
        let step = 1.0 / 1_000_000_001.0;
        let got = quantise_factors([0.0; 3], step).unwrap();
        assert!(got.iter().all(|g| (g / step - 1.0).abs() < 1e-6), "{got:?}");
        assert!(quantise_factors([1.0; 3], 0.0).is_none());
        assert!(quantise_factors([1.0; 3], f64::NAN).is_none());
        assert!(quantise_factors([f64::NAN, 1.0, 1.0], 0.1).is_none());
        assert!(quantise_factors([1e300, 1.0, 1.0], 1e-6).is_none());
    }
}
