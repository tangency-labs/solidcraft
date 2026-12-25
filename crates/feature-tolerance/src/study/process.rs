//! How the production of a dimension spreads, apart from the limits its drawing gives.
//!
//! Limits say which parts are accepted. A process says which parts are made. Neither follows from
//! the other: a process may be off centre, or wider than its limits. A process whose numbers are
//! left out is filled in from the limits, and its [`Spread`] says so.

use cad_geom::process_spread::ProcessKind;
use thiserror::Error;

use super::{Drift, Range, Variable};

/// Standard deviations a normal process fits between its mean and either limit when nobody says.
const DEFAULT_LEVEL: f64 = 3.0;
/// Most standard deviations a normal process may be said to fit there.
const MAX_LEVEL: f64 = 12.0;

/// What is known of a dimension's production. All values are sizes, not deviations.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
#[non_exhaustive]
pub enum Process {
    /// Nothing but that parts keep to the limits: no value is likelier than another, and none can
    /// be drawn.
    #[default]
    LimitsOnly,
    /// A normal distribution. It has no ends, so some parts fall outside the limits.
    Normal {
        /// Default: the middle of the limits.
        mean: Option<f64>,
        spread: NormalSpread,
    },
    /// Between two ends, as after sorting or a stop on the machine.
    Bounded {
        shape: Shape,
        /// Default: the drawing's lower limit.
        min: Option<f64>,
        /// Default: the drawing's upper limit.
        max: Option<f64>,
    },
}

/// How wide a normal process is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NormalSpread {
    /// The measured standard deviation in mm.
    Sigma(f64),
    /// Half the width of the limits is this many standard deviations.
    Level(f64),
}

impl Default for NormalSpread {
    fn default() -> Self {
        Self::Level(DEFAULT_LEVEL)
    }
}

/// Where between its ends a bounded process puts most parts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Shape {
    /// Everywhere alike.
    #[default]
    Uniform,
    /// In the middle, falling in a straight line to none at the ends.
    Triangular,
}

/// Why a process is refused.
#[derive(Debug, Clone, Copy, PartialEq, Error)]
pub enum ProcessRefusal {
    #[error("`mean` must be finite")]
    Mean,
    #[error("`sigma` must be finite and >= 0")]
    Sigma,
    #[error("`sigma_level` must be above 0 and at most {MAX_LEVEL}")]
    Level,
    #[error("`drift` must be finite and >= 0")]
    Drift,
    #[error("`shift_share` must be from 0 to 1")]
    ShiftShare,
    #[error("`shift_share` divides the limits between drift and spread and cannot go with a measured `sigma`: give `drift` in mm instead")]
    ShareOfMeasured,
    #[error("a drifting mean needs a process of kind `normal`")]
    DriftWithoutNormal,
    #[error("`min` and `max` must be finite")]
    Ends,
    #[error("`min` ({min}) must be <= `max` ({max})")]
    EndsCrossed { min: f64, max: f64 },
    #[error("the values overflowed finite double precision")]
    Overflow,
}

/// A process in numbers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spread {
    pub kind: ProcessKind,
    /// The middle of where the mean may be.
    pub mean: f64,
    /// How far the mean may drift from there to each side.
    pub drift: f64,
    /// The standard deviation around the mean, wherever that is.
    pub sigma: f64,
    /// The smallest and the largest size made, for a bounded process.
    pub ends: Option<Range>,
    /// At least one number was not given and came from the drawing's limits.
    pub from_limits: bool,
}

impl Variable {
    /// The process in numbers, `None` when only the limits are known.
    pub fn spread(&self) -> Result<Option<Spread>, ProcessRefusal> {
        if self.drift != Drift::None && !matches!(self.process, Process::Normal { .. }) {
            return Err(ProcessRefusal::DriftWithoutNormal);
        }
        let limits = Range { min: self.nominal + self.limits.lower, max: self.nominal + self.limits.upper };
        let spread = match self.process {
            Process::LimitsOnly => return Ok(None),
            Process::Normal { mean, spread } => {
                if mean.is_some_and(|m| !m.is_finite()) {
                    return Err(ProcessRefusal::Mean);
                }
                if matches!((self.drift, spread), (Drift::Share(_), NormalSpread::Sigma(_))) {
                    return Err(ProcessRefusal::ShareOfMeasured);
                }
                let split = self.drift.split(0.5 * (self.limits.upper - self.limits.lower))?;
                let sigma = match spread {
                    NormalSpread::Sigma(sigma) if sigma.is_finite() && sigma >= 0.0 => sigma,
                    NormalSpread::Sigma(_) => return Err(ProcessRefusal::Sigma),
                    NormalSpread::Level(level) if level > 0.0 && level <= MAX_LEVEL => {
                        ProcessKind::Normal.sigma(split.spread, level).ok_or(ProcessRefusal::Overflow)?
                    }
                    NormalSpread::Level(_) => return Err(ProcessRefusal::Level),
                };
                Spread {
                    kind: ProcessKind::Normal,
                    mean: mean.unwrap_or_else(|| middle(limits)),
                    drift: split.mean,
                    sigma,
                    ends: None,
                    from_limits: mean.is_none() || matches!(spread, NormalSpread::Level(_)),
                }
            }
            Process::Bounded { shape, min, max } => {
                if [min, max].into_iter().flatten().any(|v| !v.is_finite()) {
                    return Err(ProcessRefusal::Ends);
                }
                let ends = Range { min: min.unwrap_or(limits.min), max: max.unwrap_or(limits.max) };
                if ends.min > ends.max {
                    return Err(ProcessRefusal::EndsCrossed { min: ends.min, max: ends.max });
                }
                let kind = match shape {
                    Shape::Uniform => ProcessKind::Uniform,
                    Shape::Triangular => ProcessKind::Triangular,
                };
                // The level is a normal process's only.
                let sigma = kind.sigma(0.5 * (ends.max - ends.min), DEFAULT_LEVEL).ok_or(ProcessRefusal::Overflow)?;
                Spread { kind, mean: middle(ends), drift: 0.0, sigma, ends: Some(ends), from_limits: min.is_none() || max.is_none() }
            }
        };
        if spread.mean.is_finite() { Ok(Some(spread)) } else { Err(ProcessRefusal::Overflow) }
    }
}

fn middle(range: Range) -> f64 {
    0.5 * (range.min + range.max)
}
