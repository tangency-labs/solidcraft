//! Limits of a dimension and ranges between two values.

use super::VariableRefusal;

/// How closely nominal size plus deviation must give back a size it was worked out from, in mm.
pub(super) const SIZE_ACCURACY: f64 = 1e-9;

/// One of a dimension's two limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    Lower,
    Upper,
}

impl Limit {
    #[must_use]
    pub fn other(self) -> Self {
        match self {
            Self::Lower => Self::Upper,
            Self::Upper => Self::Lower,
        }
    }
}

/// The allowed deviations from a nominal value, each with its sign: a shaft of 20 mm, -0.02/-0.05
/// has `lower` -0.05 and `upper` -0.02.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Limits {
    pub lower: f64,
    pub upper: f64,
}

impl Limits {
    /// `±tolerance`.
    #[must_use]
    pub fn symmetric(tolerance: f64) -> Self {
        Self { lower: 0.0 - tolerance, upper: tolerance }
    }

    /// The deviations from `nominal` of a dimension given by its smallest and largest size. Refused
    /// where a double cannot hold them: 1 - 1e20 is -1e20, which would turn a size of 1 into 0.
    pub fn between(nominal: f64, smallest: f64, largest: f64) -> Result<Self, VariableRefusal> {
        let deviation = |size: f64| {
            let deviation = size - nominal;
            let kept = (nominal + deviation - size).abs() <= SIZE_ACCURACY;
            if kept { Ok(deviation) } else { Err(VariableRefusal::SizeLost { nominal, size }) }
        };
        Ok(Self { lower: deviation(smallest)?, upper: deviation(largest)? })
    }

    #[must_use]
    pub fn at(self, limit: Limit) -> f64 {
        match limit {
            Limit::Lower => self.lower,
            Limit::Upper => self.upper,
        }
    }
}

/// The lowest and the highest value something takes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Range {
    pub min: f64,
    pub max: f64,
}
