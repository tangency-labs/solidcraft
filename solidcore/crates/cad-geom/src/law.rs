//! Compiled surface charts in local millimetres. Angles are radians.
//! One formula supplies scalar, second derivative and interval evaluation.

mod fit;
pub mod runtime;
pub use fit::{SplineFace, fit};

use crate::{
    det,
    interval::{Ivl, sin_cos_certified},
};
use serde::{Deserialize, Serialize};
use std::{
    f64::consts::TAU,
    ops::{Add, Mul, Sub},
};

/// Actual partial derivatives, including the diagonal Hessian entries.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Jet {
    /// Function value.
    pub value: f64,
    /// First u partial.
    pub u: f64,
    /// First v partial.
    pub v: f64,
    /// Second u partial.
    pub uu: f64,
    /// Mixed partial.
    pub uv: f64,
    /// Second v partial.
    pub vv: f64,
}
impl From<f64> for Jet {
    fn from(value: f64) -> Self {
        Self {
            value,
            ..Self::default()
        }
    }
}
impl Jet {
    fn chain(self, value: f64, d: f64, h: f64) -> Self {
        Self {
            value,
            u: d * self.u,
            v: d * self.v,
            uu: d * self.uu + h * self.u * self.u,
            uv: d * self.uv + h * self.u * self.v,
            vv: d * self.vv + h * self.v * self.v,
        }
    }
    fn finite(self) -> bool {
        [self.value, self.u, self.v, self.uu, self.uv, self.vv]
            .into_iter()
            .all(f64::is_finite)
    }
}
impl Add for Jet {
    type Output = Self;
    fn add(self, b: Self) -> Self {
        Self {
            value: self.value + b.value,
            u: self.u + b.u,
            v: self.v + b.v,
            uu: self.uu + b.uu,
            uv: self.uv + b.uv,
            vv: self.vv + b.vv,
        }
    }
}
impl Sub for Jet {
    type Output = Self;
    fn sub(self, b: Self) -> Self {
        self + b.chain(-b.value, -1., 0.)
    }
}
impl Mul for Jet {
    type Output = Self;
    fn mul(self, b: Self) -> Self {
        let a = self;
        Self {
            value: a.value * b.value,
            u: a.u * b.value + a.value * b.u,
            v: a.v * b.value + a.value * b.v,
            uu: a.uu * b.value + 2. * a.u * b.u + a.value * b.uu,
            uv: a.uv * b.value + a.u * b.v + a.v * b.u + a.value * b.uv,
            vv: a.vv * b.value + 2. * a.v * b.v + a.value * b.vv,
        }
    }
}

/// Arithmetic needed by the compiled formulas.
pub trait Scalar:
    Copy + From<f64> + Add<Output = Self> + Sub<Output = Self> + Mul<Output = Self>
{
    /// Sine and cosine in that order.
    fn trig(self) -> (Self, Self);
    /// Square with a nonnegative range for intervals.
    #[must_use]
    fn square(self) -> Self {
        self * self
    }
    /// Reciprocal square root on strictly positive inputs.
    fn inv_root(self) -> Result<Self, Error>;
}
impl Scalar for f64 {
    fn trig(self) -> (Self, Self) {
        det::sin_cos(self)
    }
    fn inv_root(self) -> Result<Self, Error> {
        if self > 0. && self.is_finite() {
            Ok(1. / det::sqrt(self))
        } else {
            Err(Error::Domain)
        }
    }
}
impl Scalar for Jet {
    fn trig(self) -> (Self, Self) {
        let (s, c) = self.value.trig();
        (self.chain(s, c, -s), self.chain(c, -s, -c))
    }
    fn inv_root(self) -> Result<Self, Error> {
        let a = self.value.inv_root()?;
        Ok(self.chain(a, -0.5 * a / self.value, 0.75 * a / self.value / self.value))
    }
}
impl Scalar for Ivl {
    fn trig(self) -> (Self, Self) {
        let clamp = |a: Ivl| Ivl::new(a.lo.max(-1.), a.hi.min(1.));
        let (s, c) = sin_cos_certified(self);
        (clamp(s), clamp(c))
    }
    fn square(self) -> Self {
        Ivl::square(self)
    }
    fn inv_root(self) -> Result<Self, Error> {
        if self.is_positive() && self.is_finite() {
            Ok(Self::from(1.) / self.sqrt_ulp())
        } else {
            Err(Error::Domain)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
/// Evaluation and construction failures.
pub enum Error {
    /// Invalid parameter domain.
    Domain,
    /// Invalid dimensions or chart.
    Parameters,
    /// Frequency exceeds limit.
    Budget,
    /// Nonfinite result.
    NonFinite,
    /// Degenerate normal.
    Singular,
}

/// A rectangular parameter chart.
pub trait Patch {
    /// Closed intervals for u and v.
    fn domain(&self) -> [[f64; 2]; 2];
    /// Raw formula for validated coordinates.
    fn formula<T: runtime::Value>(&self, u: T, v: T) -> Result<[T; 3], Error>;
    /// Validate a closed parameter rectangle.
    fn check(&self, cell: [[f64; 2]; 2]) -> Result<(), Error> {
        for ([a, b], [lo, hi]) in cell.into_iter().zip(self.domain()) {
            if !(lo <= a && a <= b && b <= hi) {
                return Err(Error::Domain);
            }
        }
        Ok(())
    }
    /// Evaluate position only.
    fn point(&self, u: f64, v: f64) -> Result<[f64; 3], Error> {
        self.check([[u, u], [v, v]])?;
        let p = self.formula(u, v)?;
        p.into_iter()
            .all(f64::is_finite)
            .then_some(p)
            .ok_or(Error::NonFinite)
    }
    /// Evaluate position and partials through order two.
    fn derivatives(&self, u: f64, v: f64) -> Result<[Jet; 3], Error> {
        self.check([[u, u], [v, v]])?;
        let p = self.formula(Jet { u: 1., ..u.into() }, Jet { v: 1., ..v.into() })?;
        p.into_iter()
            .all(Jet::finite)
            .then_some(p)
            .ok_or(Error::NonFinite)
    }
    /// Enclose the image of a parameter rectangle.
    fn bounds(&self, cell: [[f64; 2]; 2]) -> Result<[Ivl; 3], Error> {
        self.check(cell)?;
        let [u, v] = cell.map(|[a, b]| Ivl::new(a, b));
        let p = self.formula(u, v)?;
        p.into_iter()
            .all(Ivl::is_finite)
            .then_some(p)
            .ok_or(Error::NonFinite)
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "family", deny_unknown_fields)]
/// Versioned local geometry before validation.
pub enum Recipe {
    #[serde(rename = "torus.v1")]
    /// Helically modulated ring.
    Torus {
        /// Ring radius in mm.
        major: f64,
        /// Mean tube radius in mm.
        minor: f64,
        /// Signed modulation in mm.
        amplitude: f64,
        /// Waves around the ring.
        n: u8,
        /// Signed waves around the tube.
        m: i8,
        /// Phase in radians.
        phase: f64,
    },
    #[serde(rename = "sphere.v1")]
    /// Radial harmonic.
    Sphere {
        /// Mean radius in mm.
        radius: f64,
        /// Signed modulation in mm.
        amplitude: f64,
        /// Harmonic degree.
        k: u8,
        /// Phase in radians.
        phase: f64,
    },
    /// Azimuth harmonic plus an independent latitude ripple.
    #[serde(rename = "latitude.v1")]
    Latitude {
        /// Base radius in millimetres.
        radius: f64,
        /// Azimuth amplitude in millimetres.
        amplitude: f64,
        /// Azimuth harmonic degree.
        k: u8,
        /// Azimuth phase in radians.
        phase: f64,
        /// Equatorial amplitude of the latitude ripple in millimetres.
        elevation: f64,
        /// Number of periods from south to north.
        bands: u8,
    },
}

/// Only validated recipes can be evaluated. Sphere faces are +X,-X,+Y,-Y,+Z,-Z.
#[derive(Clone, Copy, Debug)]
pub struct Chart(Recipe, u8);
impl Recipe {
    /// Validate dimensions and select a chart.
    pub fn chart(self, face: u8) -> Result<Chart, Error> {
        let (r, a, phase) = match self {
            Self::Torus {
                major,
                minor,
                amplitude,
                n,
                m,
                phase,
            } => {
                if face != 0 || n == 0 || !(major <= 1e6 && major - minor - amplitude.abs() > 1e-5)
                {
                    return Err(Error::Parameters);
                }
                if n > 32 || m.unsigned_abs() > 32 {
                    return Err(Error::Budget);
                }
                (minor, amplitude, phase)
            }
            Self::Sphere {
                radius,
                amplitude,
                k,
                phase,
            }
            | Self::Latitude {
                radius,
                amplitude,
                k,
                phase,
                ..
            } => {
                if let Self::Latitude {
                    elevation, bands, ..
                } = self
                {
                    let clearance = radius - amplitude.abs() - elevation.abs();
                    if !clearance.is_finite() || clearance <= 1e-5 || bands == 0 {
                        return Err(Error::Parameters);
                    }
                    if bands > 16 {
                        return Err(Error::Budget);
                    }
                }
                if face >= 6 || k == 0 {
                    return Err(Error::Parameters);
                }
                if k > 32 {
                    return Err(Error::Budget);
                }
                (radius, amplitude, phase)
            }
        };
        if !(r <= 1e6 && r - a.abs() > 1e-5 && phase.abs() <= 1e6) {
            return Err(Error::Parameters);
        }
        Ok(Chart(self, face))
    }
}
impl Patch for Chart {
    fn domain(&self) -> [[f64; 2]; 2] {
        match self.0 {
            Recipe::Torus { .. } => [[0., TAU]; 2],
            _ => [[-1., 1.]; 2],
        }
    }
    fn formula<T: Scalar>(&self, u: T, v: T) -> Result<[T; 3], Error> {
        let c = T::from;
        Ok(match self.0 {
            Recipe::Torus {
                major,
                minor,
                amplitude,
                n,
                m,
                phase,
            } => {
                let (su, cu) = u.trig();
                let (sv, cv) = v.trig();
                let rho = c(minor)
                    + c(amplitude)
                        * (c(f64::from(n)) * u + c(f64::from(m)) * v + c(phase))
                            .trig()
                            .1;
                let r = c(major) + rho * cv;
                [r * cu, r * su, rho * sv]
            }
            Recipe::Sphere {
                radius,
                amplitude,
                k,
                phase,
            }
            | Recipe::Latitude {
                radius,
                amplitude,
                k,
                phase,
                ..
            } => {
                let one = c(1.);
                let zero = c(0.);
                let scale = (one + u.square() + v.square()).inv_root()?;
                let d = cube(self.1, u, v, one, zero).map(|x| x * scale);
                let [x, y, z] = d;
                let (mut a, mut b) = (one, zero);
                for _ in 0..k {
                    (a, b) = (a * x - b * y, a * y + b * x);
                }
                let (s, p) = c(phase).trig();
                let mut r = c(radius) + c(amplitude) * (a * p - b * s);
                if let Recipe::Latitude {
                    elevation, bands, ..
                } = self.0
                {
                    // T_bands(cos(2 latitude)) avoids asin at either pole.
                    let envelope = one - z.square();
                    let t = c(2.) * envelope - one;
                    let (mut prev, mut current) = (one, t);
                    for _ in 1..bands {
                        (prev, current) = (current, c(2.) * t * current - prev);
                    }
                    r = r + c(elevation) * envelope * current;
                }
                d.map(|x| r * x)
            }
        })
    }
}

// Use the same frame for evaluation and exact integer corner identities.
fn cube<T: Copy + Sub<Output = T>>(face: u8, u: T, v: T, one: T, zero: T) -> [T; 3] {
    match face {
        0 => [one, u, v],
        1 => [zero - one, zero - u, v],
        2 => [zero - u, one, v],
        3 => [u, zero - one, v],
        4 => [u, v, one],
        _ => [zero - u, v, zero - one],
    }
}

fn control(j: [Jet; 3], du: f64, dv: f64) -> [f64; 3] {
    j.map(|x| x.value + du * x.u + dv * x.v + du * dv * x.uv)
}

/// Unit normal in increasing chart orientation.
pub fn normal(p: [Jet; 3]) -> Result<[f64; 3], Error> {
    crate::vector::unit(crate::vector::cross(p.map(|j| j.u), p.map(|j| j.v))).ok_or(Error::Singular)
}

/// Tensor cubic Bezier controls in [u][v] order. The two inward
/// increments at each corner have opposite signs at opposite ends.
/// Interpolation alone supplies no error certificate.
pub fn hermite(p: &impl Patch, cell: [[f64; 2]; 2]) -> Result<[[[f64; 3]; 4]; 4], Error> {
    p.check(cell)?;
    let [[a, b], [c, d]] = cell;
    if a == b || c == d {
        return Err(Error::Domain);
    }
    let row = |s: f64, t: f64| -> Result<_, Error> {
        let column = |u: f64, v: f64| -> Result<_, Error> {
            let j = p.derivatives(u, v)?;
            let du = if u == a { s } else { -s };
            let dv = if v == c { t } else { -t };
            Ok(control(j, du, dv))
        };
        Ok([column(a, c)?, column(a, d)?, column(b, c)?, column(b, d)?])
    };
    let s = (b - a) / 3.;
    let t = (d - c) / 3.;
    let [a0, a3, b0, b3] = row(0., 0.)?;
    let [a1, a2, b1, b2] = row(0., t)?;
    let [c0, c3, d0, d3] = row(s, 0.)?;
    let [c1, c2, d1, d2] = row(s, t)?;
    let net = [
        [a0, a1, a2, a3],
        [c0, c1, c2, c3],
        [d0, d1, d2, d3],
        [b0, b1, b2, b3],
    ];
    net.iter()
        .flatten()
        .flatten()
        .all(|x| x.is_finite())
        .then_some(net)
        .ok_or(Error::NonFinite)
}

/// Visit a conforming rectangular subdivision in chart order. A caller can
/// interrupt at any patch. The caller chooses counts and verifies accuracy.
pub fn visit_grid(
    recipe: Recipe,
    counts: [u16; 2],
    mut visit: impl FnMut(u8, [[f64; 2]; 2], [[[f64; 3]; 4]; 4]) -> Result<(), Error>,
) -> Result<(), Error> {
    let [nu, nv] = counts;
    let faces = match recipe {
        Recipe::Torus { .. } => 1,
        Recipe::Sphere { .. } | Recipe::Latitude { .. } if nu == nv => 6,
        _ => return Err(Error::Parameters),
    };
    if nu == 0 || nv == 0 || u64::from(nu) * u64::from(nv) * u64::from(faces) > 65536 {
        return Err(Error::Budget);
    }
    for face in 0..faces {
        let chart = recipe.chart(face)?;
        let [u, v] = chart.domain();
        let span = |[lo, hi]: [f64; 2], i: u16, n: u16| {
            [i, i + 1].map(|j| {
                if j == n {
                    hi
                } else {
                    lo + (hi - lo) * (f64::from(j) / f64::from(n))
                }
            })
        };
        for i in 0..nu {
            for j in 0..nv {
                let cell = [span(u, i, nu), span(v, j, nv)];
                visit(face, cell, hermite(&chart, cell)?)?;
            }
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    struct Saddle;
    impl Patch for Saddle {
        fn domain(&self) -> [[f64; 2]; 2] {
            [[-1., 1.]; 2]
        }
        fn formula<T: Scalar>(&self, u: T, v: T) -> Result<[T; 3], Error> {
            Ok([u, v, u * u - v * v])
        }
    }
    fn close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-10 * b.abs().max(1.), "{a} != {b}");
    }
    fn check(p: &impl Patch) {
        let cell = p.domain();
        let bounds = p.bounds(cell).unwrap();
        for u in [0., 0.25, 0.5, 0.71, 1.] {
            for v in [0., 0.35, 0.5, 1.] {
                let [[a, b], [c, d]] = cell;
                let (u, v) = (a + (b - a) * u, c + (d - c) * v);
                let j = p.derivatives(u, v).unwrap();
                normal(j).unwrap();
                for ((x, y), z) in p.point(u, v).unwrap().into_iter().zip(j).zip(bounds) {
                    close(x, y.value);
                    assert!(z.lo <= x && x <= z.hi);
                }
            }
        }
    }
    #[test]
    fn saddle_interpolates() {
        check(&Saddle);
        let [_, _, z] = Saddle.derivatives(0.2, -0.3).unwrap();
        assert_eq!([z.uu, z.uv, z.vv], [2., 0., -2.]);
        let net = hermite(&Saddle, Saddle.domain()).unwrap();
        close(net[1][1][2], 0.);
        close(net[0][1][2], 4. / 3.);
    }
    fn torus(m: i8) -> Recipe {
        Recipe::Torus {
            major: 30.,
            minor: 10.,
            amplitude: 3.,
            n: 7,
            m,
            phase: 0.,
        }
    }
    #[test]
    fn mixed_and_seams() {
        for m in [-2, 0, 2, 32] {
            let p = torus(m).chart(0).unwrap();
            check(&p);
            let [x, y, z] = p.derivatives(0., 0.).unwrap();
            close(x.uv, -21. * f64::from(m));
            close(x.uu, -190.);
            close(y.u, 43.);
            close(z.v, 13.);
            for (u, v) in [(TAU, 0.), (0., TAU), (TAU, TAU)] {
                for (a, b) in p.derivatives(u, v).unwrap().into_iter().zip([x, y, z]) {
                    for (l, r) in [
                        (a.value, b.value),
                        (a.u, b.u),
                        (a.v, b.v),
                        (a.uu, b.uu),
                        (a.uv, b.uv),
                        (a.vv, b.vv),
                    ] {
                        close(l, r);
                    }
                }
            }
        }
    }
    #[test]
    fn atlas() {
        let recipe = Recipe::Sphere {
            radius: 25.,
            amplitude: 5.,
            k: 5,
            phase: 0.,
        };
        for face in 0..6 {
            let p = recipe.chart(face).unwrap();
            check(&p);
            let [x, y, z] = p.derivatives(0., 0.).unwrap();
            if face == 4 {
                close(x.u, 25.);
                close(y.v, 25.);
                close(z.uu, -25.);
                close(z.vv, -25.);
            }
        }
        for t in [-1., -0.4, 0., 1.] {
            let a = recipe.chart(0).unwrap().derivatives(1., t).unwrap();
            let b = recipe.chart(2).unwrap().derivatives(-1., t).unwrap();
            for (x, y) in a.into_iter().zip(b) {
                close(x.value, y.value);
                close(x.v, y.v);
            }
            for (x, y) in normal(a).unwrap().into_iter().zip(normal(b).unwrap()) {
                close(x, y);
            }
        }
    }
    #[test]
    fn hostile() {
        assert!(torus(i8::MIN).chart(0).is_err());
        assert!(torus(2).chart(1).is_err());
        assert!(Saddle.point(f64::NAN, 0.).is_err());
        assert!(hermite(&Saddle, [[0., 0.]; 2]).is_err());
        assert!(Ivl::new(-1., 1.).inv_root().is_err());
        assert!(normal([Jet::default(); 3]).is_err());
    }

    #[test]
    fn sampled_grid_errors() {
        use crate::bezier::{HPoint, bezier_point};
        let cases = [
            torus(2),
            torus(-2),
            Recipe::Torus {
                major: 30.,
                minor: 10.,
                amplitude: 0.,
                n: 7,
                m: 2,
                phase: 0.,
            },
            Recipe::Torus {
                major: 34.,
                minor: 10.,
                amplitude: 3.5,
                n: 5,
                m: 3,
                phase: TAU / 12.,
            },
            Recipe::Sphere {
                radius: 25.,
                amplitude: 0.,
                k: 5,
                phase: 0.,
            },
            Recipe::Sphere {
                radius: 25.,
                amplitude: 5.,
                k: 5,
                phase: 0.,
            },
            Recipe::Sphere {
                radius: 25.,
                amplitude: 6.,
                k: 3,
                phase: TAU / 8.,
            },
            Recipe::Sphere {
                radius: 25.,
                amplitude: 4.,
                k: 8,
                phase: 0.,
            },
            Recipe::Latitude {
                radius: 25.,
                amplitude: 5.,
                k: 5,
                phase: 0.,
                elevation: 3.,
                bands: 5,
            },
        ];
        for recipe in cases {
            let counts = match recipe {
                Recipe::Torus { .. } => [96, 64],
                _ => [32, 32],
            };
            let mut worst = 0_f64;
            visit_grid(recipe, counts, |face, [[a, b], [c, d]], net| {
                let p = recipe.chart(face)?;
                for (s, t) in [(0.5, 0.5), (0.25, 0.75), (0., 0.5), (0.5, 1.)] {
                    let rows =
                        net.map(|r| bezier_point(&r.map(|x| HPoint::weighted(x.into(), 1.)), t));
                    let fit = bezier_point(&rows, s).project().unwrap();
                    let target = p.point(a + s * (b - a), c + t * (d - c))?;
                    let err = [fit.x, fit.y, fit.z]
                        .into_iter()
                        .zip(target)
                        .map(|(x, y)| (x - y) * (x - y))
                        .sum::<f64>()
                        .sqrt();
                    worst = worst.max(err);
                }
                Ok(())
            })
            .unwrap();
            eprintln!("{recipe:?} sampled max {worst:.9} mm");
            assert!(worst <= 0.005);
        }
    }
    #[test]
    fn rejects_unbounded_grid_before_evaluation() {
        assert_eq!(
            visit_grid(torus(2), [u16::MAX; 2], |_, _, _| panic!()),
            Err(Error::Budget)
        );
    }

    #[test]
    fn sphere_first_partials_from_directional_power_rule() {
        let recipe = Recipe::Sphere {
            radius: 25.,
            amplitude: 6.,
            k: 3,
            phase: TAU / 8.,
        };
        let x = [1., 0., 0.];
        let y = [0., 1., 0.];
        let z = [0., 0., 1.];
        let nx = [-1., 0., 0.];
        let ny = [0., -1., 0.];
        let nz = [0., 0., -1.];
        for (id, (n, a, b)) in [
            (x, y, z),
            (nx, ny, z),
            (y, nx, z),
            (ny, x, z),
            (z, x, y),
            (nz, nx, y),
        ]
        .into_iter()
        .enumerate()
        {
            let patch = recipe.chart(id as u8).unwrap();
            for (s, t) in [(0., 0.), (0.37, -0.24), (1., -1.), (-1., 0.)] {
                let p = patch.derivatives(s, t).unwrap();
                let len = (1. + s * s + t * t).sqrt();
                let d: [f64; 3] = std::array::from_fn(|i| (n[i] + s * a[i] + t * b[i]) / len);
                let [dx, dy, _] = d;
                let h = (dx * dx * dx - 3. * dx * dy * dy - 3. * dx * dx * dy + dy * dy * dy)
                    * std::f64::consts::FRAC_1_SQRT_2;
                let r = 25. + 6. * h;
                for (axis, q, deriv) in [(a, s, p.map(|j| j.u)), (b, t, p.map(|j| j.v))] {
                    let dd: [f64; 3] = std::array::from_fn(|i| (axis[i] - d[i] * q / len) / len);
                    let dr = 18.
                        * std::f64::consts::FRAC_1_SQRT_2
                        * ((dx * dx - dy * dy) * (dd[0] - dd[1]) - 2. * dx * dy * (dd[0] + dd[1]));
                    for i in 0..3 {
                        close(p[i].value, r * d[i]);
                        close(deriv[i], dr * d[i] + r * dd[i]);
                    }
                }
            }
        }
    }

    #[test]
    fn phase_and_reflection_symmetries() {
        let base = torus(2).chart(0).unwrap();
        let reverse = torus(-2).chart(0).unwrap();
        let phase = Recipe::Torus {
            major: 30.,
            minor: 10.,
            amplitude: -3.,
            n: 7,
            m: 2,
            phase: TAU / 2.,
        }
        .chart(0)
        .unwrap();
        for (u, v) in [(0.2, 0.7), (3.2, 5.), (TAU, 0.)] {
            let [x, y, z] = base.point(u, v).unwrap();
            for (a, b) in reverse
                .point(u, TAU - v)
                .unwrap()
                .into_iter()
                .zip([x, y, -z])
            {
                close(a, b);
            }
            for (a, b) in phase.point(u, v).unwrap().into_iter().zip([x, y, z]) {
                close(a, b);
            }
        }
    }

    #[test]
    fn polynomial_and_trig_hessians() {
        let u = Jet {
            value: 2.,
            u: 1.,
            ..Jet::default()
        };
        let v = Jet {
            value: 3.,
            v: 1.,
            ..Jet::default()
        };
        let h = u * u * v * v * v;
        assert_eq!(
            [h.value, h.u, h.v, h.uu, h.uv, h.vv],
            [108., 108., 108., 54., 108., 72.]
        );
        let (s, c) = (Jet::from(3.) * u - Jet::from(2.) * v).trig();
        assert_eq!([s.u, s.v, c.uu, c.uv, c.vv], [3., -2., -9., 6., -4.]);
        assert_eq!((u * v).uv, 1.);
    }

    #[test]
    fn elevation_tapers_at_both_poles() {
        let recipe = Recipe::Latitude {
            radius: 25.,
            amplitude: 5.,
            k: 5,
            phase: 0.,
            elevation: 3.,
            bands: 5,
        };
        for face in 0..6 {
            check(&recipe.chart(face).unwrap());
        }
        for (face, sign) in [(4, 1.), (5, -1.)] {
            let p = recipe.chart(face).unwrap().derivatives(0., 0.).unwrap();
            close(p[2].value, sign * 25.);
            close(p[2].u, 0.);
            close(p[2].v, 0.);
            close(normal(p).unwrap()[2], sign);
        }
        for t in [-1_f64, -0.7, 0., 0.31, 1.] {
            let lat = det::atan(t);
            let c = det::cos(lat);
            let expected = 25. + 5. * det::powi(c, 5) + 3. * det::powi(c, 2) * det::cos(10. * lat);
            let [x, _, z] = recipe.chart(0).unwrap().point(0., t).unwrap();
            close(det::hypot(x, z), expected);
        }
    }
}
