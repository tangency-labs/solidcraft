//! Limits of a dimension and ranges between two values.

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
