//! The transcendental functions, called through one module.
//!
//! App crates call these instead of `f64::sin`, `f64::exp`, `f64::powf` and the other
//! transcendental methods of `std` (`clippy.toml` bans those). `std` calls the platform's C
//! maths library, whose last bits differ between Apple's libm, glibc, the MSVC CRT and wasm, so
//! the same design built on two machines could differ (#13866).
//!
//! Each function here is `scx_num::fmath`'s: correctly rounded, in plain IEEE 754 arithmetic, so
//! every platform gets the same bits, the same ones scx's kernel computes with. scx has no
//! `asinh`, `acosh`, `atanh`, `exp_m1`, `ln_1p` or `log(x, base)` yet; those call `std`, as main's
//! `solidcraft_math::det` does for every function.
//!
//! [`DetMath`] gives the same functions as methods of `f64` and `f32` (`a.det_atan2(b)` for
//! `a.atan2(b)`); an `f32` goes through the `f64` function and is rounded back.
//!
//! [`rounding_as_main`] is the one exception: inside it `sin`, `cos`, `sin_cos`, `atan2` and `hypot`
//! round as in SolidCraft's main, to list sketch regions of one size in main's order.
//!
//! `sqrt`, `mul_add`, `abs`, `floor`, `ceil`, `round`, `trunc`, `min`, `max`, `copysign` and
//! `rem_euclid` stay `std`'s: IEEE 754 rounds them correctly, or they are exact.

#![allow(clippy::disallowed_methods)] // the one caller of the methods clippy.toml bans

use scx_num::fmath;

mod as_main;
pub use as_main::rounding_as_main;

/// The correctly rounded IEEE 754 square root.
#[inline]
#[must_use]
pub fn sqrt(x: f64) -> f64 {
    x.sqrt()
}

/// `sin x`, correctly rounded (`scx_num::fmath::sin`).
#[inline]
#[must_use]
pub fn sin(x: f64) -> f64 {
    if as_main::on() { as_main::sin(x) } else { fmath::sin(x) }
}

/// `cos x`, correctly rounded (`scx_num::fmath::cos`).
#[inline]
#[must_use]
pub fn cos(x: f64) -> f64 {
    if as_main::on() { as_main::cos(x) } else { fmath::cos(x) }
}

/// `tan x`, correctly rounded (`scx_num::fmath::tan`).
#[inline]
#[must_use]
pub fn tan(x: f64) -> f64 {
    fmath::tan(x)
}

/// `asin x`, correctly rounded (`scx_num::fmath::asin`).
#[inline]
#[must_use]
pub fn asin(x: f64) -> f64 {
    fmath::asin(x)
}

/// `acos x`, correctly rounded (`scx_num::fmath::acos`).
#[inline]
#[must_use]
pub fn acos(x: f64) -> f64 {
    fmath::acos(x)
}

/// `atan x`, correctly rounded (`scx_num::fmath::atan`).
#[inline]
#[must_use]
pub fn atan(x: f64) -> f64 {
    fmath::atan(x)
}

/// `sinh x`, correctly rounded (`scx_num::fmath::sinh`).
#[inline]
#[must_use]
pub fn sinh(x: f64) -> f64 {
    fmath::sinh(x)
}

/// `cosh x`, correctly rounded (`scx_num::fmath::cosh`).
#[inline]
#[must_use]
pub fn cosh(x: f64) -> f64 {
    fmath::cosh(x)
}

/// `tanh x`, correctly rounded (`scx_num::fmath::tanh`).
#[inline]
#[must_use]
pub fn tanh(x: f64) -> f64 {
    fmath::tanh(x)
}

/// `exp x`, correctly rounded (`scx_num::fmath::exp`).
#[inline]
#[must_use]
pub fn exp(x: f64) -> f64 {
    fmath::exp(x)
}

/// `exp2 x`, correctly rounded (`scx_num::fmath::exp2`).
#[inline]
#[must_use]
pub fn exp2(x: f64) -> f64 {
    fmath::exp2(x)
}

/// `ln x`, correctly rounded (`scx_num::fmath::ln`).
#[inline]
#[must_use]
pub fn ln(x: f64) -> f64 {
    fmath::ln(x)
}

/// `log2 x`, correctly rounded (`scx_num::fmath::log2`).
#[inline]
#[must_use]
pub fn log2(x: f64) -> f64 {
    fmath::log2(x)
}

/// `log10 x`, correctly rounded (`scx_num::fmath::log10`).
#[inline]
#[must_use]
pub fn log10(x: f64) -> f64 {
    fmath::log10(x)
}

/// `cbrt x`, correctly rounded (`scx_num::fmath::cbrt`).
#[inline]
#[must_use]
pub fn cbrt(x: f64) -> f64 {
    fmath::cbrt(x)
}

/// `asinh x`: `std`'s, as scx has no `asinh` yet.
#[inline]
#[must_use]
pub fn asinh(x: f64) -> f64 {
    x.asinh()
}

/// `acosh x`: `std`'s, as scx has no `acosh` yet.
#[inline]
#[must_use]
pub fn acosh(x: f64) -> f64 {
    x.acosh()
}

/// `atanh x`: `std`'s, as scx has no `atanh` yet.
#[inline]
#[must_use]
pub fn atanh(x: f64) -> f64 {
    x.atanh()
}

/// `exp_m1 x`: `std`'s, as scx has no `exp_m1` yet.
#[inline]
#[must_use]
pub fn exp_m1(x: f64) -> f64 {
    x.exp_m1()
}

/// `ln_1p x`: `std`'s, as scx has no `ln_1p` yet.
#[inline]
#[must_use]
pub fn ln_1p(x: f64) -> f64 {
    x.ln_1p()
}

/// `(sin x, cos x)`, correctly rounded.
#[inline]
#[must_use]
pub fn sin_cos(x: f64) -> (f64, f64) {
    if as_main::on() { as_main::sin_cos(x) } else { fmath::sin_cos(x) }
}

/// `atan2(y, x)`, in `[-pi, pi]`, correctly rounded.
#[inline]
#[must_use]
pub fn atan2(y: f64, x: f64) -> f64 {
    if as_main::on() { as_main::atan2(y, x) } else { fmath::atan2(y, x) }
}

/// The logarithm of `x` to `base`: `std`'s, as scx has no `log(x, base)` yet.
#[inline]
#[must_use]
pub fn log(x: f64, base: f64) -> f64 {
    x.log(base)
}

/// `x^y`, correctly rounded.
#[inline]
#[must_use]
pub fn powf(x: f64, y: f64) -> f64 {
    fmath::powf(x, y)
}

/// `x^n` for an integer `n`, rounded once.
#[inline]
#[must_use]
pub fn powi(x: f64, n: i32) -> f64 {
    fmath::powi(x, n)
}

/// `sqrt(x^2 + y^2)` without overflow or underflow in the squares, correctly rounded.
#[inline]
#[must_use]
pub fn hypot(x: f64, y: f64) -> f64 {
    if as_main::on() { as_main::hypot(x, y) } else { fmath::hypot(x, y) }
}

/// `det`'s functions as methods of `f64` and `f32`, so `a.det_atan2(b)` reads as `a.atan2(b)` did.
pub trait DetMath: Copy {
    /// [`sin`].
    #[must_use]
    fn det_sin(self) -> Self;
    /// [`cos`].
    #[must_use]
    fn det_cos(self) -> Self;
    /// [`tan`].
    #[must_use]
    fn det_tan(self) -> Self;
    /// [`asin`].
    #[must_use]
    fn det_asin(self) -> Self;
    /// [`acos`].
    #[must_use]
    fn det_acos(self) -> Self;
    /// [`atan`].
    #[must_use]
    fn det_atan(self) -> Self;
    /// [`sinh`].
    #[must_use]
    fn det_sinh(self) -> Self;
    /// [`cosh`].
    #[must_use]
    fn det_cosh(self) -> Self;
    /// [`tanh`].
    #[must_use]
    fn det_tanh(self) -> Self;
    /// [`asinh`].
    #[must_use]
    fn det_asinh(self) -> Self;
    /// [`acosh`].
    #[must_use]
    fn det_acosh(self) -> Self;
    /// [`atanh`].
    #[must_use]
    fn det_atanh(self) -> Self;
    /// [`exp`].
    #[must_use]
    fn det_exp(self) -> Self;
    /// [`exp2`].
    #[must_use]
    fn det_exp2(self) -> Self;
    /// [`exp_m1`].
    #[must_use]
    fn det_exp_m1(self) -> Self;
    /// [`ln`].
    #[must_use]
    fn det_ln(self) -> Self;
    /// [`ln_1p`].
    #[must_use]
    fn det_ln_1p(self) -> Self;
    /// [`log2`].
    #[must_use]
    fn det_log2(self) -> Self;
    /// [`log10`].
    #[must_use]
    fn det_log10(self) -> Self;
    /// [`cbrt`].
    #[must_use]
    fn det_cbrt(self) -> Self;
    /// [`sin_cos`].
    #[must_use]
    fn det_sin_cos(self) -> (Self, Self);
    /// [`atan2`].
    #[must_use]
    fn det_atan2(self, x: Self) -> Self;
    /// [`log`].
    #[must_use]
    fn det_log(self, base: Self) -> Self;
    /// [`powf`].
    #[must_use]
    fn det_powf(self, y: Self) -> Self;
    /// [`hypot`].
    #[must_use]
    fn det_hypot(self, y: Self) -> Self;
    /// [`powi`].
    #[must_use]
    fn det_powi(self, n: i32) -> Self;
}

impl DetMath for f64 {
    #[inline]
    fn det_sin(self) -> f64 {
        sin(self)
    }
    #[inline]
    fn det_cos(self) -> f64 {
        cos(self)
    }
    #[inline]
    fn det_tan(self) -> f64 {
        tan(self)
    }
    #[inline]
    fn det_asin(self) -> f64 {
        asin(self)
    }
    #[inline]
    fn det_acos(self) -> f64 {
        acos(self)
    }
    #[inline]
    fn det_atan(self) -> f64 {
        atan(self)
    }
    #[inline]
    fn det_sinh(self) -> f64 {
        sinh(self)
    }
    #[inline]
    fn det_cosh(self) -> f64 {
        cosh(self)
    }
    #[inline]
    fn det_tanh(self) -> f64 {
        tanh(self)
    }
    #[inline]
    fn det_asinh(self) -> f64 {
        asinh(self)
    }
    #[inline]
    fn det_acosh(self) -> f64 {
        acosh(self)
    }
    #[inline]
    fn det_atanh(self) -> f64 {
        atanh(self)
    }
    #[inline]
    fn det_exp(self) -> f64 {
        exp(self)
    }
    #[inline]
    fn det_exp2(self) -> f64 {
        exp2(self)
    }
    #[inline]
    fn det_exp_m1(self) -> f64 {
        exp_m1(self)
    }
    #[inline]
    fn det_ln(self) -> f64 {
        ln(self)
    }
    #[inline]
    fn det_ln_1p(self) -> f64 {
        ln_1p(self)
    }
    #[inline]
    fn det_log2(self) -> f64 {
        log2(self)
    }
    #[inline]
    fn det_log10(self) -> f64 {
        log10(self)
    }
    #[inline]
    fn det_cbrt(self) -> f64 {
        cbrt(self)
    }
    #[inline]
    fn det_sin_cos(self) -> (f64, f64) {
        sin_cos(self)
    }
    #[inline]
    fn det_atan2(self, x: f64) -> f64 {
        atan2(self, x)
    }
    #[inline]
    fn det_log(self, base: f64) -> f64 {
        log(self, base)
    }
    #[inline]
    fn det_powf(self, y: f64) -> f64 {
        powf(self, y)
    }
    #[inline]
    fn det_hypot(self, y: f64) -> f64 {
        hypot(self, y)
    }
    #[inline]
    fn det_powi(self, n: i32) -> f64 {
        powi(self, n)
    }
}

// The f64 result rounded to the nearest f32: one more rounding, the same on every platform.
#[allow(clippy::cast_possible_truncation)]
impl DetMath for f32 {
    #[inline]
    fn det_sin(self) -> f32 {
        sin(f64::from(self)) as f32
    }
    #[inline]
    fn det_cos(self) -> f32 {
        cos(f64::from(self)) as f32
    }
    #[inline]
    fn det_tan(self) -> f32 {
        tan(f64::from(self)) as f32
    }
    #[inline]
    fn det_asin(self) -> f32 {
        asin(f64::from(self)) as f32
    }
    #[inline]
    fn det_acos(self) -> f32 {
        acos(f64::from(self)) as f32
    }
    #[inline]
    fn det_atan(self) -> f32 {
        atan(f64::from(self)) as f32
    }
    #[inline]
    fn det_sinh(self) -> f32 {
        sinh(f64::from(self)) as f32
    }
    #[inline]
    fn det_cosh(self) -> f32 {
        cosh(f64::from(self)) as f32
    }
    #[inline]
    fn det_tanh(self) -> f32 {
        tanh(f64::from(self)) as f32
    }
    #[inline]
    fn det_asinh(self) -> f32 {
        asinh(f64::from(self)) as f32
    }
    #[inline]
    fn det_acosh(self) -> f32 {
        acosh(f64::from(self)) as f32
    }
    #[inline]
    fn det_atanh(self) -> f32 {
        atanh(f64::from(self)) as f32
    }
    #[inline]
    fn det_exp(self) -> f32 {
        exp(f64::from(self)) as f32
    }
    #[inline]
    fn det_exp2(self) -> f32 {
        exp2(f64::from(self)) as f32
    }
    #[inline]
    fn det_exp_m1(self) -> f32 {
        exp_m1(f64::from(self)) as f32
    }
    #[inline]
    fn det_ln(self) -> f32 {
        ln(f64::from(self)) as f32
    }
    #[inline]
    fn det_ln_1p(self) -> f32 {
        ln_1p(f64::from(self)) as f32
    }
    #[inline]
    fn det_log2(self) -> f32 {
        log2(f64::from(self)) as f32
    }
    #[inline]
    fn det_log10(self) -> f32 {
        log10(f64::from(self)) as f32
    }
    #[inline]
    fn det_cbrt(self) -> f32 {
        cbrt(f64::from(self)) as f32
    }
    #[inline]
    fn det_sin_cos(self) -> (f32, f32) {
        let (s, c) = sin_cos(f64::from(self));
        (s as f32, c as f32)
    }
    #[inline]
    fn det_atan2(self, x: f32) -> f32 {
        atan2(f64::from(self), f64::from(x)) as f32
    }
    #[inline]
    fn det_log(self, base: f32) -> f32 {
        log(f64::from(self), f64::from(base)) as f32
    }
    #[inline]
    fn det_powf(self, y: f32) -> f32 {
        powf(f64::from(self), f64::from(y)) as f32
    }
    #[inline]
    fn det_hypot(self, y: f32) -> f32 {
        hypot(f64::from(self), f64::from(y)) as f32
    }
    #[inline]
    fn det_powi(self, n: i32) -> f32 {
        powi(f64::from(self), n) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each function agrees with `std`'s to within one unit in the last place: both are within
    /// half an ulp (fmath) or one ulp (the platform's libm) of the true value.
    #[test]
    fn each_function_is_within_an_ulp_of_std() {
        let close = |a: f64, b: f64| (a - b).abs() <= 2.0 * f64::EPSILON * a.abs().max(b.abs()).max(f64::MIN_POSITIVE);
        for &x in &[0.1, 0.5, 0.9, 1.3, 2.0, 7.5] {
            assert!(close(sin(x), x.sin()));
            assert!(close(cos(x), x.cos()));
            assert!(close(tan(x), x.tan()));
            assert!(close(atan(x), x.atan()));
            assert!(close(exp(x), x.exp()));
            assert!(close(ln(x), x.ln()));
            assert!(close(cbrt(x), x.cbrt()));
            assert!(close(powf(x, 1.7), x.powf(1.7)));
            assert!(close(powi(x, 5), x.powi(5)));
            assert!(close(hypot(x, 3.0), x.hypot(3.0)));
            assert!(close(atan2(x, -1.0), x.atan2(-1.0)));
        }
        assert!(close(asin(0.4), 0.4f64.asin()));
        assert!(close(acos(0.4), 0.4f64.acos()));
        assert_eq!(0.5f32.det_sin(), sin(0.5) as f32);
    }
}
