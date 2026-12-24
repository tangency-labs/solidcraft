//! solidcore's lowest maths (docs/layers.md §1): plain-number functions every crate above may
//! call, with no kernel type and no dependency. Applications may depend on it directly.
//!
//! It provides small dense linear algebra and the one-ulp steps for certified bounds (`next_up`,
//! `next_down`) and `powi`, moved here unchanged from `solidcore-nurbs`, which re-exports them.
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
