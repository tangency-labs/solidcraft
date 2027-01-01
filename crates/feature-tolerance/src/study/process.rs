//! How the production of a dimension spreads, apart from the limits its drawing gives (#36588).
//!
//! Limits say which parts are accepted. A process says which parts are made. Neither follows from
//! the other: a process may be off centre, or wider than its limits. Where nothing is known,
//! [`Process::FromLimits`] assumes one, and [`Spread::from_limits`] says so.

use cad_geom::normal_tail::Normal;
use cad_geom::process_spread::ProcessKind;
use thiserror::Error;

use super::{Centre, Drift, Range, Variable};

/// Standard deviations assumed between the middle of the limits and either one.
const DEFAULT_LEVEL: f64 = 3.0;
/// Most standard deviations that may be assumed there.
const MAX_LEVEL: f64 = 12.0;

/// What is known of a dimension's production.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum Process {
    /// Nothing is known, and the limits stand in for it: centred between them.
    FromLimits {
        shape: Shape,
        /// Standard deviations from the middle to a limit. Only [`Shape::Normal`] reads it.
        sigma_level: f64,
    },
    /// A known normal distribution. It has no ends, so some parts fall outside the limits.
    Normal {
        /// How far its mean is from the middle of the limits, in mm, with its sign.
        mean_offset: f64,
        width: NormalWidth,
    },
    /// Between two ends of its own, as sizes in mm: bought or sorted parts.
    Bounded { shape: BoundedShape, lower: f64, upper: f64 },
    /// Only that parts keep to the limits: no size is likelier than another, and none can be drawn.
    LimitsOnly,
}

impl Default for Process {
    fn default() -> Self {
        Self::FromLimits { shape: Shape::Normal, sigma_level: DEFAULT_LEVEL }
    }
}

/// How wide a normal process is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NormalWidth {
    /// The standard deviation in mm.
    StdDev(f64),
    /// The capability Cp: the width of the limits is `6 Cp` standard deviations.
    Cp(f64),
}

/// The shape assumed between limits.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Shape {
    #[default]
    Normal,
    Uniform,
    Triangular,
}

/// Where between its ends a bounded process puts most parts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BoundedShape {
    /// Everywhere alike.
    #[default]
    Uniform,
    /// In the middle, falling in a straight line to none at the ends.
    Triangular,
}

/// Why a process is refused.
#[derive(Debug, Clone, Copy, PartialEq, Error)]
pub enum ProcessRefusal {
    #[error("`mean_offset` must be finite")]
    Offset,
    #[error("`std_dev` must be finite and >= 0")]
    StdDev,
    #[error("`cp` must be finite and > 0")]
    Cp,
    #[error("`cp` needs a lower and an upper limit that differ: give `std_dev` instead")]
    CpWithoutLimits,
    #[error("`sigma_level` must be above 0 and at most {MAX_LEVEL}")]
    Level,
    #[error("`drift` must be finite and >= 0")]
    Drift,
    #[error("`shift_share` must be from 0 to 1")]
    ShiftShare,
    #[error("`shift_share` divides the limits between drift and spread, so it needs a process assumed from them: give `drift` in mm instead")]
    ShareOfKnown,
    #[error("a drifting mean needs a normal process")]
    DriftWithoutNormal,
    #[error("overall data already includes drift: remove the shift and give the measured standard deviation")]
    Overall,
    #[error("a long-term shift needs a normal process without drift or a mean offset")]
    LongTerm,
    #[error("`lower` and `upper` must be finite")]
    Ends,
    #[error("`lower` ({lower}) must be <= `upper` ({upper})")]
    EndsCrossed { lower: f64, upper: f64 },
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
    /// How far `sigma` may be from the exact one. Taken from limits it carries the rounding of the
    /// sizes: 10.03 less 10 is not quite 0.03.
    pub sigma_rounding: f64,
    /// The smallest and the largest size made, when there are any.
    pub ends: Option<Range>,
    /// The process was assumed from the limits.
    pub from_limits: bool,
    /// The share of parts, 0 to 1, below the lower and above the upper limit, with a
    /// drifting mean at its worse end. Only for a normal process; it is stated and not cut off.
    pub outside_limits: Option<(f64, f64)>,
}

impl Variable {
    /// The process in numbers, `None` when only the limits are known.
    pub fn spread(&self) -> Result<Option<Spread>, ProcessRefusal> {
        let limits = Range { min: self.nominal + self.limits.lower, max: self.nominal + self.limits.upper };
        let half = 0.5 * (self.limits.upper - self.limits.lower);
        if matches!((self.drift, self.process), (Drift::Share(_), Process::Normal { .. })) {
            return Err(ProcessRefusal::ShareOfKnown);
        }
        match self.centre {
            Centre::Overall if self.drift != Drift::None || !matches!(self.process, Process::Normal { width: NormalWidth::StdDev(_), .. }) => {
                return Err(ProcessRefusal::Overall);
            }
            Centre::LongTermHigh | Centre::LongTermLow
                if self.drift != Drift::None
                    || !matches!(self.process, Process::FromLimits { shape: Shape::Normal, .. } | Process::Normal { mean_offset: 0.0, .. }) =>
            {
                return Err(ProcessRefusal::LongTerm);
            }
            _ => {}
        }
        let split = self.drift.split(half)?;
        let sigma = |kind: ProcessKind, half: f64, level: f64| kind.sigma(half, level).ok_or(ProcessRefusal::Overflow);
        let (kind, mean, sigma, ends) = match self.process {
            Process::LimitsOnly if self.drift == Drift::None => return Ok(None),
            Process::LimitsOnly => return Err(ProcessRefusal::DriftWithoutNormal),
            Process::FromLimits { shape, sigma_level } => {
                if shape == Shape::Normal && !(sigma_level > 0.0 && sigma_level <= MAX_LEVEL) {
                    return Err(ProcessRefusal::Level);
                }
                let (kind, ends) = match shape {
                    Shape::Normal => (ProcessKind::Normal, None),
                    Shape::Uniform => (ProcessKind::Uniform, Some(limits)),
                    Shape::Triangular => (ProcessKind::Triangular, Some(limits)),
                };
                (kind, middle(limits), sigma(kind, split.spread, sigma_level)?, ends)
            }
            Process::Normal { mean_offset, width } => {
                if !mean_offset.is_finite() {
                    return Err(ProcessRefusal::Offset);
                }
                let sigma = match width {
                    NormalWidth::StdDev(std_dev) if std_dev.is_finite() && std_dev >= 0.0 => std_dev,
                    NormalWidth::StdDev(_) => return Err(ProcessRefusal::StdDev),
                    NormalWidth::Cp(cp) if !(cp.is_finite() && cp > 0.0) => return Err(ProcessRefusal::Cp),
                    NormalWidth::Cp(_) if half == 0.0 => return Err(ProcessRefusal::CpWithoutLimits),
                    NormalWidth::Cp(cp) => sigma(ProcessKind::Normal, half, 3.0 * cp)?,
                };
                (ProcessKind::Normal, middle(limits) + mean_offset, sigma, None)
            }
            Process::Bounded { shape, lower, upper } => {
                if !lower.is_finite() || !upper.is_finite() {
                    return Err(ProcessRefusal::Ends);
                }
                if lower > upper {
                    return Err(ProcessRefusal::EndsCrossed { lower, upper });
                }
                let kind = match shape {
                    BoundedShape::Uniform => ProcessKind::Uniform,
                    BoundedShape::Triangular => ProcessKind::Triangular,
                };
                let ends = Range { min: lower, max: upper };
                (kind, middle(ends), sigma(kind, 0.5 * (upper - lower), DEFAULT_LEVEL)?, Some(ends))
            }
        };
        if self.drift != Drift::None && kind != ProcessKind::Normal {
            return Err(ProcessRefusal::DriftWithoutNormal);
        }
        let mean = match self.centre {
            Centre::AsGiven | Centre::Overall => mean,
            Centre::LongTermHigh => mean + 1.5 * sigma,
            Centre::LongTermLow => mean - 1.5 * sigma,
        };
        let outside_limits = if kind == ProcessKind::Normal {
            let made = |mean: f64| Normal::new(mean, sigma).map_err(|_| ProcessRefusal::Overflow);
            // A part on its limit keeps it, also where rounding moves the size: the mean and the
            // drift are taken from both limits.
            let room = 2.0 * f64::EPSILON * limits.min.abs() + 2.0 * f64::EPSILON * limits.max.abs() + 2.0 * f64::EPSILON * self.nominal.abs();
            // Each with the mean at its worse end.
            Some((made(mean - split.mean)?.below(limits.min - room), made(mean + split.mean)?.above(limits.max + room)))
        } else {
            None
        };
        if !mean.is_finite() {
            return Err(ProcessRefusal::Overflow);
        }
        let from_width = !matches!(self.process, Process::Normal { width: NormalWidth::StdDev(_), .. } | Process::Bounded { .. });
        let sigma_rounding = if from_width && half > 0.0 {
            // Each on its own, so that large sizes don't overflow.
            let sizes: f64 = [self.nominal, self.limits.lower, self.limits.upper].iter().map(|v| f64::EPSILON * v.abs()).sum();
            sigma * (sizes / half).min(1.0)
        } else {
            0.0
        };
        Ok(Some(Spread {
            kind,
            mean,
            drift: split.mean,
            sigma,
            sigma_rounding,
            ends,
            from_limits: matches!(self.process, Process::FromLimits { .. }),
            outside_limits,
        }))
    }
}

/// Halved first, so that large sizes don't overflow.
fn middle(range: Range) -> f64 {
    0.5 * range.min + 0.5 * range.max
}
