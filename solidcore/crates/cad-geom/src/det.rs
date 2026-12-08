//! The transcendental functions, called through one module.
//!
//! solidcore (as `solidcore::math::det`) and cad-geom's own maths call these instead of `f64::sin`, `f64::exp`, `f64::powf` and the other
//! transcendental methods of `std`. `std` calls the platform's C math library: Apple's libm, glibc
//! (whose `x86_64` build picks an FMA variant by CPU), the MSVC CRT and wasm's libm round some
//! arguments differently, by one to a few ulps, so the same design built on two machines could
//! differ. These call the `libm` crate instead (#13866): a pure-Rust port of musl's libm (most
//! of it from FreeBSD's msun; `cbrt` from CORE-MATH, correctly rounded). `atan2` is this
//! crate's own (`det/atan2.rs`), within one ulp where the libm crate's is off by up to 1.44.
//! Both are plain IEEE 754 `f64` arithmetic, which Rust never contracts into FMA or evaluates at
//! a wider precision on `x86_64`, `aarch64` or `wasm32`. The libm crate's only per-architecture
//! code is `sqrt`, `fma`, `rint`, `floor`, `ceil`, `trunc` and `fabs`, which are exact on every
//! one of them, so every platform gets the same bits.
//! `tests/det_bits.rs` pins a table of results, bit for bit, and CI runs it on Linux, macOS,
//! Windows and wasm32. NaN results compare as NaN, not by payload: wasm does not fix a NaN's bits.
//!
//! `sqrt`, `mul_add`, `abs`, `floor`, `ceil`, `round`, `trunc`, `min`, `max`, `copysign` and
//! `rem_euclid` stay `std`'s: IEEE 754 rounds them correctly, or they are exact, so every
//! platform agrees on them already. (`min` and `max` may return either zero for `-0.0` and
//! `0.0`; a value that must not depend on the sign of a zero compares instead.)
//!
//! Not upstream (SMLib calls the platform's C library). Deviations: none. No recursion.

mod atan2;

/// The correctly rounded IEEE 754 square root, routed through the kernel's math API.
#[inline]
#[must_use]
pub fn sqrt(x: f64) -> f64 {
    x.sqrt()
}

/// `sin x`.
#[inline]
#[must_use]
pub fn sin(x: f64) -> f64 {
    libm::sin(x)
}

/// `cos x`.
#[inline]
#[must_use]
pub fn cos(x: f64) -> f64 {
    libm::cos(x)
}

/// `(sin x, cos x)`.
#[inline]
#[must_use]
pub fn sin_cos(x: f64) -> (f64, f64) {
    libm::sincos(x)
}

/// `tan x`.
#[inline]
#[must_use]
pub fn tan(x: f64) -> f64 {
    libm::tan(x)
}

/// `asin x`, in `[-pi/2, pi/2]`; NaN outside `[-1, 1]`.
#[inline]
#[must_use]
pub fn asin(x: f64) -> f64 {
    libm::asin(x)
}

/// `acos x`, in `[0, pi]`; NaN outside `[-1, 1]`.
#[inline]
#[must_use]
pub fn acos(x: f64) -> f64 {
    libm::acos(x)
}

/// `atan x`, in `[-pi/2, pi/2]`.
#[inline]
#[must_use]
pub fn atan(x: f64) -> f64 {
    libm::atan(x)
}

/// The angle of `(x, y)`, in `[-pi, pi]` (`y.atan2(x)` of `std`: `y` first), within one ulp
/// (the libm crate's own is off by up to 1.44 ulp; `det/atan2.rs` carries the quotient in two
/// doubles and rounds once).
#[inline]
#[must_use]
pub fn atan2(y: f64, x: f64) -> f64 {
    atan2::atan2(y, x)
}

/// `sinh x`.
#[inline]
#[must_use]
pub fn sinh(x: f64) -> f64 {
    libm::sinh(x)
}

/// `cosh x`.
#[inline]
#[must_use]
pub fn cosh(x: f64) -> f64 {
    libm::cosh(x)
}

/// `tanh x`.
#[inline]
#[must_use]
pub fn tanh(x: f64) -> f64 {
    libm::tanh(x)
}

/// `asinh x`.
#[inline]
#[must_use]
pub fn asinh(x: f64) -> f64 {
    libm::asinh(x)
}

/// `acosh x`; NaN below 1.
#[inline]
#[must_use]
pub fn acosh(x: f64) -> f64 {
    libm::acosh(x)
}

/// `atanh x`; NaN outside `[-1, 1]`.
#[inline]
#[must_use]
pub fn atanh(x: f64) -> f64 {
    libm::atanh(x)
}

/// `e^x`.
#[inline]
#[must_use]
pub fn exp(x: f64) -> f64 {
    libm::exp(x)
}

/// `2^x`.
#[inline]
#[must_use]
pub fn exp2(x: f64) -> f64 {
    libm::exp2(x)
}

/// `e^x - 1`, accurate near 0.
#[inline]
#[must_use]
pub fn exp_m1(x: f64) -> f64 {
    libm::expm1(x)
}

/// The natural logarithm.
#[inline]
#[must_use]
pub fn ln(x: f64) -> f64 {
    libm::log(x)
}

/// `ln(1 + x)`, accurate near 0.
#[inline]
#[must_use]
pub fn ln_1p(x: f64) -> f64 {
    libm::log1p(x)
}

/// The base-2 logarithm.
#[inline]
#[must_use]
pub fn log2(x: f64) -> f64 {
    libm::log2(x)
}

/// The base-10 logarithm.
#[inline]
#[must_use]
pub fn log10(x: f64) -> f64 {
    libm::log10(x)
}

/// The logarithm of `x` to `base`: `ln x / ln base`, as `std` computes it.
#[inline]
#[must_use]
pub fn log(x: f64, base: f64) -> f64 {
    libm::log(x) / libm::log(base)
}

/// `x^y`.
#[inline]
#[must_use]
pub fn powf(x: f64, y: f64) -> f64 {
    libm::pow(x, y)
}

/// `x^n` for an integer `n`.
#[inline]
#[must_use]
pub fn powi(x: f64, n: i32) -> f64 {
    // Square and multiply, the order compiler-rt's `__powidf2` (what `f64::powi` calls) uses, so
    // the bits match `std`'s; written out here so no target and no LLVM fold can pick another.
    let mut base = x;
    let mut e = n.unsigned_abs();
    let mut r = 1.0;
    loop {
        if e & 1 != 0 {
            r *= base;
        }
        e >>= 1;
        if e == 0 {
            break;
        }
        base *= base;
    }
    if n < 0 { 1.0 / r } else { r }
}

/// The cube root.
#[inline]
#[must_use]
pub fn cbrt(x: f64) -> f64 {
    libm::cbrt(x)
}

/// `sqrt(x^2 + y^2)` without overflow or underflow in the squares.
#[inline]
#[must_use]
pub fn hypot(x: f64, y: f64) -> f64 {
    libm::hypot(x, y)
}
