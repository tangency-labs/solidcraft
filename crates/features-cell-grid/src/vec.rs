//! The plane vector the cell grid planner computes with ([`Vec2`]), the few helpers it needs
//! beyond its own methods, and the ring indices of a closed polygon. (The cross product is
//! [`crate::profile::cross2`].)
//!
//! [`Vec2`]'s formulas are the ones the planner computed with before it left the kernel
//! (solidcore's plane vector), in the same operation order and with the same guards (a division
//! by a negligible number leaves the vector as it is), so every result keeps its bits; [`det`]
//! forwards to `std` as the kernel's does.

use std::ops::{Add, AddAssign, Div, Mul, MulAssign, Neg, Sub, SubAssign};

/// A number this small, relative to a component, is zero.
const EFF_ZERO: f64 = 1.0e-12;

/// A point or direction in the plane.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Vec2 {
    /// x.
    pub x: f64,
    /// y.
    pub y: f64,
}

/// The coordinate an unset point carries.
const UNDEF_DOUBLE: f64 = 1.23456e-61;

impl Vec2 {
    /// The zero vector.
    pub const ZERO: Self = Self::new(0.0, 0.0);
    /// An unset point.
    pub const UNDEF: Self = Self::new(UNDEF_DOUBLE, UNDEF_DOUBLE);

    /// The vector of `x`, `y`.
    #[must_use]
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
    /// `|self|²`.
    #[must_use]
    pub fn length_squared(self) -> f64 {
        (self.x * self.x) + (self.y * self.y)
    }
    /// `|self|` (`0` for a sum of squares not above zero).
    #[must_use]
    pub fn length(self) -> f64 {
        let s = (self.x * self.x) + (self.y * self.y);
        if s <= 0.0 { 0.0 } else { s.sqrt() }
    }
    /// `self · o`.
    #[must_use]
    pub fn dot(self, o: Self) -> f64 {
        (self.x * o.x) + (self.y * o.y)
    }
    /// `|self - o|`.
    #[must_use]
    pub fn distance(self, o: Self) -> f64 {
        (self - o).length()
    }
}

impl Neg for Vec2 {
    type Output = Self;
    fn neg(self) -> Self {
        Self::new(-self.x, -self.y)
    }
}

impl Add for Vec2 {
    type Output = Self;
    fn add(self, o: Self) -> Self {
        Self::new(self.x + o.x, self.y + o.y)
    }
}

impl Sub for Vec2 {
    type Output = Self;
    fn sub(self, o: Self) -> Self {
        Self::new(self.x - o.x, self.y - o.y)
    }
}

impl Mul<f64> for Vec2 {
    type Output = Self;
    fn mul(self, d: f64) -> Self {
        Self::new(self.x * d, self.y * d)
    }
}

impl Mul<Vec2> for f64 {
    type Output = Vec2;
    fn mul(self, v: Vec2) -> Vec2 {
        Vec2::new(v.x * self, v.y * self)
    }
}

impl Div<f64> for Vec2 {
    type Output = Self;
    fn div(self, d: f64) -> Self {
        if d.abs() < self.x.abs() * EFF_ZERO {
            return self;
        }
        if d.abs() < self.y.abs() * EFF_ZERO {
            return self;
        }
        Self::new(self.x / d, self.y / d)
    }
}

impl AddAssign for Vec2 {
    fn add_assign(&mut self, o: Self) {
        self.x += o.x;
        self.y += o.y;
    }
}

impl SubAssign for Vec2 {
    fn sub_assign(&mut self, o: Self) {
        self.x -= o.x;
        self.y -= o.y;
    }
}

impl MulAssign<f64> for Vec2 {
    fn mul_assign(&mut self, d: f64) {
        self.x *= d;
        self.y *= d;
    }
}

/// The transcendental functions, each the `std` method of the same name (as the kernel's `det`
/// module calls them).
pub(crate) mod det {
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
    /// `atan2(y, x)`.
    pub(crate) fn atan2(y: f64, x: f64) -> f64 {
        y.atan2(x)
    }
    /// `acos x`.
    #[cfg(test)]
    pub(crate) fn acos(x: f64) -> f64 {
        x.acos()
    }
    /// `√(x² + y²)` without overflow.
    pub(crate) fn hypot(x: f64, y: f64) -> f64 {
        x.hypot(y)
    }
    /// `x^y`.
    #[cfg(test)]
    pub(crate) fn powf(x: f64, y: f64) -> f64 {
        x.powf(y)
    }
    /// `x^n`.
    pub(crate) fn powi(x: f64, n: i32) -> f64 {
        x.powi(n)
    }
}

/// Plane-vector operations the planner uses that [`Vec2`] lacks.
pub(crate) trait Vec2Ext: Sized {
    /// The unit vector, `None` when the length is not a finite number above 1e-9.
    fn normalized(self) -> Option<Vec2>;
    /// Whether both components are finite.
    fn is_finite(&self) -> bool;
}

impl Vec2Ext for Vec2 {
    fn normalized(self) -> Option<Vec2> {
        let l = self.length();
        (l > 1e-9 && l.is_finite()).then(|| self / l)
    }
    fn is_finite(&self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}

/// The index after `k` in a ring of `n` (0 after the last).
pub(crate) fn ring_next(k: usize, n: usize) -> usize {
    if k + 1 >= n { 0 } else { k + 1 }
}

/// The index before `k` in a ring of `n` (the last before 0).
pub(crate) fn ring_prev(k: usize, n: usize) -> usize {
    if k == 0 { n.saturating_sub(1) } else { k - 1 }
}
