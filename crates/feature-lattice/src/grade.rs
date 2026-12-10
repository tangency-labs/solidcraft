//! A value that is constant, or changes linearly between two points: a strut radius or a gyroid
//! level.

use cad_values::Vec3;
use num_rational::BigRational;
use num_traits::{One, Zero};
use serde::{Deserialize, Serialize};
use solidcraft_math::interval::Ivl;

use crate::exact::{q, qv};
use crate::{LatticeError, MAX_COORD};

/// A value that is the same everywhere, or changes linearly along a direction.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Grade {
    /// The same value everywhere.
    Constant {
        /// The value.
        value: f64,
    },
    /// `start` on the plane through `from` normal to `to - from`, `end` on the plane through
    /// `to`, changing linearly between them and held beyond them.
    Linear {
        /// Where the value is `start`, in millimetres.
        from: Vec3,
        /// Where the value is `end`, in millimetres.
        to: Vec3,
        /// The value at `from` and before it.
        start: f64,
        /// The value at `to` and past it.
        end: f64,
    },
}

/// The shortest distance between a linear grade's two points, in millimetres.
const MIN_GRADE_LENGTH: f64 = 1e-3;

impl Grade {
    /// The smallest and the largest value it takes.
    #[must_use]
    pub(super) fn range(&self) -> (f64, f64) {
        match *self {
            Grade::Constant { value } => (value, value),
            Grade::Linear { start, end, .. } => (start.min(end), start.max(end)),
        }
    }

    /// Checks the numbers. `what` names the value in a refusal.
    pub(crate) fn validate(&self, what: &str) -> Result<(), LatticeError> {
        let finite = |v: f64| v.is_finite() && v.abs() <= MAX_COORD;
        match *self {
            Grade::Constant { value } => {
                if !finite(value) {
                    return Err(LatticeError::Parameter(format!("the {what} must be a finite number, not {value}")));
                }
            }
            Grade::Linear { from, to, start, end } => {
                if !(finite(start) && finite(end)) {
                    return Err(LatticeError::Parameter(format!("the {what} at both ends must be finite numbers, not {start} and {end}")));
                }
                if ![from.x, from.y, from.z, to.x, to.y, to.z].into_iter().all(finite) {
                    return Err(LatticeError::Parameter(format!(
                        "the two points of the {what}'s grade must be finite and within {MAX_COORD} mm of the origin"
                    )));
                }
                let (dx, dy, dz) = (to.x - from.x, to.y - from.y, to.z - from.z);
                if !(dx * dx + dy * dy + dz * dz >= MIN_GRADE_LENGTH * MIN_GRADE_LENGTH) {
                    return Err(LatticeError::Parameter(format!(
                        "the two points of the {what}'s grade must be at least {MIN_GRADE_LENGTH} mm apart"
                    )));
                }
            }
        }
        Ok(())
    }

    /// An upper bound on how fast the value changes, per millimetre.
    pub(crate) fn slope(&self) -> f64 {
        match *self {
            Grade::Constant { .. } => 0.0,
            Grade::Linear { from, to, start, end } => {
                let rise = Ivl::from(end) - Ivl::from(start);
                let rise = Ivl::new(0.0, rise.mag());
                let run = Self::direction(from, to).iter().fold(Ivl::from(0.0), |sum, &d| sum + d * d).sqrt();
                (rise / run).hi
            }
        }
    }

    fn direction(from: Vec3, to: Vec3) -> [Ivl; 3] {
        [Ivl::from(to.x) - Ivl::from(from.x), Ivl::from(to.y) - Ivl::from(from.y), Ivl::from(to.z) - Ivl::from(from.z)]
    }

    /// The values it takes at the points of `p`.
    pub(crate) fn at(&self, p: &[Ivl; 3]) -> Ivl {
        match *self {
            Grade::Constant { value } => Ivl::from(value),
            Grade::Linear { from, to, start, end } => {
                let u = Self::direction(from, to);
                let w = [p[0] - Ivl::from(from.x), p[1] - Ivl::from(from.y), p[2] - Ivl::from(from.z)];
                let along = w[0] * u[0] + w[1] * u[1] + w[2] * u[2];
                let length = u[0] * u[0] + u[1] * u[1] + u[2] * u[2];
                let s = along / length;
                // Clamping is monotone, so the clamped ends enclose the clamped values.
                let clamp = |x: f64| if x.is_nan() { x } else { x.clamp(0.0, 1.0) };
                let s = if s.is_finite() { Ivl::new(clamp(s.lo), clamp(s.hi)) } else { Ivl::new(0.0, 1.0) };
                Ivl::from(start) + (Ivl::from(end) - Ivl::from(start)) * s
            }
        }
    }

    /// The exact value at the point `p`.
    pub(crate) fn exact_at(&self, p: &[BigRational; 3]) -> Result<BigRational, LatticeError> {
        match *self {
            Grade::Constant { value } => q(value),
            Grade::Linear { from, to, start, end } => {
                let (from, to) = (qv(from)?, qv(to)?);
                let u: Vec<BigRational> = to.iter().zip(&from).map(|(t, f)| t - f).collect();
                let along: BigRational = p.iter().zip(&from).zip(&u).map(|((x, f), d)| (x - f) * d).sum();
                let length: BigRational = u.iter().map(|d| d * d).sum();
                if length.is_zero() {
                    return Err(LatticeError::Parameter("a grade's two points must differ".into()));
                }
                let s = along / length;
                let s = if s < BigRational::zero() {
                    BigRational::zero()
                } else if s > BigRational::one() {
                    BigRational::one()
                } else {
                    s
                };
                let (start, end) = (q(start)?, q(end)?);
                Ok(&start + (end - &start) * s)
            }
        }
    }
}
