//! The transcendental functions, each the `std` method of the same name (as the kernel's `det`
//! module calls them), so a call reads the same as it did there. The crate calls these instead of
//! the `std` methods directly, so one module decides where the bits come from.

/// `sin x`.
pub(crate) fn sin(x: f64) -> f64 {
    x.sin()
}

/// `cos x`.
pub(crate) fn cos(x: f64) -> f64 {
    x.cos()
}

/// `(sin x, cos x)`.
pub(crate) fn sin_cos(x: f64) -> (f64, f64) {
    x.sin_cos()
}

/// `tan x`.
pub(crate) fn tan(x: f64) -> f64 {
    x.tan()
}

/// `asin x`.
pub(crate) fn asin(x: f64) -> f64 {
    x.asin()
}

/// `acos x`.
pub(crate) fn acos(x: f64) -> f64 {
    x.acos()
}

/// `atan x`.
pub(crate) fn atan(x: f64) -> f64 {
    x.atan()
}

/// `atan2(y, x)`.
pub(crate) fn atan2(y: f64, x: f64) -> f64 {
    y.atan2(x)
}

/// `e^x`.
pub(crate) fn exp(x: f64) -> f64 {
    x.exp()
}

/// The natural logarithm of `x`.
pub(crate) fn ln(x: f64) -> f64 {
    x.ln()
}

/// The base-10 logarithm of `x`.
pub(crate) fn log10(x: f64) -> f64 {
    x.log10()
}

/// `x^y`.
pub(crate) fn powf(x: f64, y: f64) -> f64 {
    x.powf(y)
}

/// `x^n`.
pub(crate) fn powi(x: f64, n: i32) -> f64 {
    x.powi(n)
}

/// The cube root of `x`.
pub(crate) fn cbrt(x: f64) -> f64 {
    x.cbrt()
}

/// `√(x² + y²)` without overflow.
pub(crate) fn hypot(x: f64, y: f64) -> f64 {
    x.hypot(y)
}
