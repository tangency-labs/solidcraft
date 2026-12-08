//! The transcendental functions every SolidCraft crate calls: the kernel's `det`
//! (`cad_geom::det`), which gives every platform the same bits (#13866).
//!
//! `f64::sin`, `f64::exp`, `f64::powf` and the other transcendental methods of `std` call the
//! platform's C library (glibc, Apple's libm, the MSVC CRT, wasm's libm), which round some
//! arguments differently, so a design built on two machines could differ in its last bits. The
//! workspace's `clippy.toml` bans them. Call these instead: the functions (`det::sin(x)`) or, in a
//! chain of methods, [`DetMath`]'s (`x.det_sin()`), which call the same functions. An `f32`
//! goes through the `f64` function and is rounded back, so it is the same on every platform too.

pub use cad_geom::det::*;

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
    /// [`atan2`]: angle of `(x, self)`, as `std`'s `self.atan2(x)`.
    #[must_use]
    fn det_atan2(self, x: Self) -> Self;
    /// [`log`]: the logarithm of `self` to `base`.
    #[must_use]
    fn det_log(self, base: Self) -> Self;
    /// [`powf`]: `self^y`.
    #[must_use]
    fn det_powf(self, y: Self) -> Self;
    /// [`hypot`]: `sqrt(self^2 + y^2)`.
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
