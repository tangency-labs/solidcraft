//! Interval Taylor arithmetic shared by surface fitting and independent checks.
use super::{Reason, Value};
use crate::{
    interval::Ivl as I,
    law::{Error, Scalar},
};
use std::{
    array::from_fn,
    ops::{Add, Mul, Sub},
};

const Z: I = I::new(0., 0.);
const ONE: I = I::new(1., 1.);

/// Univariate Taylor coefficients f^(j)/j! over a parameter box.
#[derive(Clone, Copy)]
pub struct Taylor4(pub [I; 5]);

impl From<f64> for Taylor4 {
    fn from(x: f64) -> Self {
        Self([x.into(), Z, Z, Z, Z])
    }
}
impl Add for Taylor4 {
    type Output = Self;
    fn add(mut self, b: Self) -> Self {
        for (x, y) in self.0.iter_mut().zip(b.0) {
            *x = *x + y;
        }
        self
    }
}
impl Sub for Taylor4 {
    type Output = Self;
    fn sub(mut self, b: Self) -> Self {
        for (x, y) in self.0.iter_mut().zip(b.0) {
            *x = *x - y;
        }
        self
    }
}
impl Mul for Taylor4 {
    type Output = Self;
    fn mul(self, b: Self) -> Self {
        Self(from_fn(|i| {
            self.0
                .into_iter()
                .zip(b.0.into_iter().take(i + 1).rev())
                .fold(Z, |s, (x, y)| s + x * y)
        }))
    }
}
impl Taylor4 {
    fn compose(mut self, f: [I; 5]) -> Self {
        self.0[0] = Z;
        f.into_iter().rev().fold(Self::from(0.), |mut acc, a| {
            acc = acc * self;
            acc.0[0] = a;
            acc
        })
    }
}
impl Value for Taylor4 {
    fn valid(self) -> bool {
        self.0.into_iter().all(I::is_finite)
    }
    fn ln_value(self) -> Result<Self, Reason> {
        let x = self.0[0];
        let y = x.ln_value()?;
        let a = ONE / x;
        let b = a * a;
        // f^(j) / j! for log at x.
        Ok(self.compose([
            y,
            a,
            (Z - b) / I::from(2.),
            b * a / I::from(3.),
            (Z - b * b) / I::from(4.),
        ]))
    }
    fn sqrt_value(self, _: bool) -> Result<Self, Reason> {
        let x = self.0[0];
        let y = x.sqrt_value(true)?;
        // Coefficients of sqrt(x+h), including 1/j! for each order.
        let a = ONE / y;
        let b = a / x;
        let c = b / x;
        Ok(self.compose([
            y,
            a * I::from(0.5),
            b * I::from(-0.125),
            c * I::from(0.0625),
            c / x * I::from(-5. / 128.),
        ]))
    }
    fn exp_value(self) -> Result<Self, Reason> {
        let y = self.0[0].exp_value()?;
        Ok(self.compose([y, y, y / I::from(2.), y / I::from(6.), y / I::from(24.)]))
    }
}

impl Scalar for Taylor4 {
    fn trig(self) -> (Self, Self) {
        let (s, c) = self.0[0].trig();
        (
            self.compose([
                s,
                c,
                (Z - s) * I::from(0.5),
                (Z - c) / I::from(6.),
                s / I::from(24.),
            ]),
            self.compose([
                c,
                Z - s,
                (Z - c) * I::from(0.5),
                s / I::from(6.),
                c / I::from(24.),
            ]),
        )
    }
    fn inv_root(self) -> Result<Self, Error> {
        let x = self.0[0];
        let a = x.inv_root()?;
        let b = a / x;
        let c = b / x;
        let d = c / x;
        Ok(self.compose([
            a,
            b * I::from(-0.5),
            c * I::from(0.375),
            d * I::from(-0.3125),
            d / x * I::from(35. / 128.),
        ]))
    }
}
