//! The transcendental functions, called through one module.
//!
//! solidcore (as `solidcore::math::det`) and cad-geom's own maths call these instead of `f64::sin`, `f64::exp`, `f64::powf` and the other
//! transcendental methods of `std`. Each one calls the `std` method of the same name, so it
//! returns the bits `std` returns. `std` calls the platform's C math library: Apple's libm, glibc
//! (whose `x86_64` build picks an FMA variant by CPU), the MSVC CRT and wasm's libm round some
//! arguments differently, by one to a few ulps, so the same design built on two machines can
//! differ. With every call here, one pinned libm behind these functions gives every platform the
//! same bits (#13866).
//!
//! In a chain of methods, [`DetMath`] gives the same functions as methods of `f64` and `f32`
//! (`a.det_atan2(b)` for `a.atan2(b)`); an `f32` goes through the `f64` function and is rounded
//! back, so it is the same on every platform too.
//!
//! `sqrt`, `mul_add`, `abs`, `floor`, `ceil`, `round`, `trunc`, `min`, `max`, `copysign` and
//! `rem_euclid` stay `std`'s: IEEE 754 rounds them correctly, or they are exact, so every
//! platform agrees on them already. (`min` and `max` may return either zero for `-0.0` and
//! `0.0`; a value that must not depend on the sign of a zero compares instead.)
//!
//! Not upstream (SMLib calls the platform's C library). Deviations: none. No recursion.

#![allow(clippy::disallowed_methods)] // the one caller of the methods clippy.toml bans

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
    x.sin()
}

/// `cos x`.
#[inline]
#[must_use]
pub fn cos(x: f64) -> f64 {
    x.cos()
}

/// `(sin x, cos x)`.
#[inline]
#[must_use]
pub fn sin_cos(x: f64) -> (f64, f64) {
    x.sin_cos()
}

/// `tan x`.
#[inline]
#[must_use]
pub fn tan(x: f64) -> f64 {
    x.tan()
}

/// `asin x`, in `[-pi/2, pi/2]`; NaN outside `[-1, 1]`.
#[inline]
#[must_use]
pub fn asin(x: f64) -> f64 {
    x.asin()
}

/// `acos x`, in `[0, pi]`; NaN outside `[-1, 1]`.
#[inline]
#[must_use]
pub fn acos(x: f64) -> f64 {
    x.acos()
}

/// `atan x`, in `[-pi/2, pi/2]`.
#[inline]
#[must_use]
pub fn atan(x: f64) -> f64 {
    x.atan()
}

/// The angle of `(x, y)`, in `[-pi, pi]` (`y.atan2(x)` of `std`: `y` first).
#[inline]
#[must_use]
pub fn atan2(y: f64, x: f64) -> f64 {
    y.atan2(x)
}

/// `sinh x`.
#[inline]
#[must_use]
pub fn sinh(x: f64) -> f64 {
    x.sinh()
}

/// `cosh x`.
#[inline]
#[must_use]
pub fn cosh(x: f64) -> f64 {
    x.cosh()
}

/// `tanh x`.
#[inline]
#[must_use]
pub fn tanh(x: f64) -> f64 {
    x.tanh()
}

/// `asinh x`.
#[inline]
#[must_use]
pub fn asinh(x: f64) -> f64 {
    x.asinh()
}

/// `acosh x`; NaN below 1.
#[inline]
#[must_use]
pub fn acosh(x: f64) -> f64 {
    x.acosh()
}

/// `atanh x`; NaN outside `[-1, 1]`.
#[inline]
#[must_use]
pub fn atanh(x: f64) -> f64 {
    x.atanh()
}

/// `e^x`.
#[inline]
#[must_use]
pub fn exp(x: f64) -> f64 {
    x.exp()
}

/// `2^x`.
#[inline]
#[must_use]
pub fn exp2(x: f64) -> f64 {
    x.exp2()
}

/// `e^x - 1`, accurate near 0.
#[inline]
#[must_use]
pub fn exp_m1(x: f64) -> f64 {
    x.exp_m1()
}

/// The natural logarithm.
#[inline]
#[must_use]
pub fn ln(x: f64) -> f64 {
    x.ln()
}

/// `ln(1 + x)`, accurate near 0.
#[inline]
#[must_use]
pub fn ln_1p(x: f64) -> f64 {
    x.ln_1p()
}

/// The base-2 logarithm.
#[inline]
#[must_use]
pub fn log2(x: f64) -> f64 {
    x.log2()
}

/// The base-10 logarithm.
#[inline]
#[must_use]
pub fn log10(x: f64) -> f64 {
    x.log10()
}

/// The logarithm of `x` to `base`.
#[inline]
#[must_use]
pub fn log(x: f64, base: f64) -> f64 {
    x.log(base)
}

/// `x^y`.
#[inline]
#[must_use]
pub fn powf(x: f64, y: f64) -> f64 {
    x.powf(y)
}

/// `x^n` for an integer `n`: `solidcore_numerics::powi`, binary exponentiation, which needs no libm.
/// Not `f64::powi`: with an exponent that is not a constant that calls `__powidf2` on Linux
/// and macOS but the C runtime's `pow` on `*-pc-windows-msvc`, and the two round differently.
#[inline]
#[must_use]
pub fn powi(x: f64, n: i32) -> f64 {
    solidcore_numerics::powi(x, n)
}

/// The cube root.
#[inline]
#[must_use]
pub fn cbrt(x: f64) -> f64 {
    x.cbrt()
}

/// `sqrt(x^2 + y^2)` without overflow or underflow in the squares.
#[inline]
#[must_use]
pub fn hypot(x: f64, y: f64) -> f64 {
    x.hypot(y)
}

/// [`hypot`] in `f32`: `std`'s `f32` hypot, whose bits can differ from [`DetMath::det_hypot`]'s
/// (that one goes through `f64`). For screen distances that must keep the bits they had.
#[inline]
#[must_use]
pub fn hypot_f32(x: f32, y: f32) -> f32 {
    x.hypot(y)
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

#[cfg(test)]
mod tests {
    use super::*;

    /// `powi` with a run-time exponent is the same bits on every target. These are the bits of
    /// `f64::powi` on x86_64-unknown-linux-gnu, where it calls `__powidf2` (binary
    /// exponentiation). On x86_64-pc-windows-msvc `f64::powi` calls the C runtime's
    /// `pow(x, n as f64)` instead and gives `...dab7`, `...851b` and `...adb3` for the three.
    #[test]
    fn powi_is_the_same_bits_on_every_target() {
        let cases = [
            (0x3fb9_fb71_fbc5_de9d_u64, 7, 0x3e7d_c71d_726e_dab6_u64),
            (0x3fb9_fb71_fbc5_de9d, 17, 0x3c6d_aa38_9047_851a),
            (0x3fba_5ea1_87a2_ecc3, -7, 0x415f_00dd_63c4_adb6),
        ];
        for (x, n, want) in cases {
            let got = powi(f64::from_bits(x), std::hint::black_box(n));
            assert_eq!(got.to_bits(), want, "{x:#x} ^ {n}");
        }
        assert_eq!(powi(-3.0, std::hint::black_box(0)), 1.0);
        assert_eq!(
            powi(2.0, std::hint::black_box(-1023)),
            f64::from_bits(1 << 51)
        );
        // 2^1074 overflows, so its reciprocal is zero, as `__powidf2` gives it.
        assert_eq!(powi(2.0, std::hint::black_box(-1074)), 0.0);
    }

    /// Where `f64::powi` is `__powidf2`, `powi` agrees with it bit for bit.
    #[cfg(not(target_env = "msvc"))]
    #[test]
    fn powi_is_powidf2_where_std_calls_it() {
        let mut x = 0.1_f64;
        for _ in 0..1000 {
            x = x * 1.0137 + 0.000123;
            for n in -20..=40 {
                let std = std::hint::black_box(x).powi(std::hint::black_box(n));
                assert_eq!(powi(x, n).to_bits(), std.to_bits(), "{x:e} ^ {n}");
            }
        }
    }
}
