//! solidcore's lowest maths (docs/layers.md §1): plain-number functions every crate above may
//! call, with no kernel type and no dependency. Applications may depend on it directly.
//!
//! Today it holds the one-ulp steps certified bounds round outward with (`next_up`,
//! `next_down`), moved here unchanged from `solidcore-nurbs`, which re-exports them.
#![forbid(unsafe_code)]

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
