//! A study's input dimension.

use super::refusal::name_refusal;
use super::{Drift, Limit, Limits, Process, VariableRefusal};

/// One dimension of a part, with its limits. Build it with [`Variable::new`], so that a later
/// field with a neutral default breaks no caller.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Variable {
    /// Unique in its study.
    pub name: String,
    pub nominal: f64,
    pub limits: Limits,
    /// How its production spreads. [`Variable::new`] leaves it assumed from the limits.
    pub process: Process,
    /// How far a normal process's mean may move. [`Variable::new`] leaves it at [`Drift::None`].
    pub drift: Drift,
    /// Which random values a simulation draws for it. `None` derives it from the name.
    pub draw_number: Option<u32>,
}

impl Variable {
    #[must_use]
    pub fn new(name: impl Into<String>, nominal: f64, limits: Limits) -> Self {
        Self { name: name.into(), nominal, limits, process: Process::default(), drift: Drift::None, draw_number: None }
    }

    /// Which column of random values a simulation draws for this variable: its own number, or one
    /// made from its name, never its place in the study.
    #[must_use]
    pub fn draw_column(&self) -> u32 {
        self.draw_number.unwrap_or_else(|| name_column(&self.name))
    }

    /// The dimension's size at one of its limits.
    #[must_use]
    pub fn at(&self, limit: Limit) -> f64 {
        self.nominal + self.limits.at(limit)
    }

    pub(super) fn check(&self) -> Result<(), VariableRefusal> {
        if let Some(why) = name_refusal(&self.name) {
            return Err(VariableRefusal::Name(why));
        }
        if !self.nominal.is_finite() {
            return Err(VariableRefusal::Nominal);
        }
        let Limits { lower, upper } = self.limits;
        if !lower.is_finite() || !upper.is_finite() {
            return Err(VariableRefusal::Limits);
        }
        if lower > upper {
            return Err(VariableRefusal::LimitsCrossed { lower, upper });
        }
        self.spread().map(|_| ()).map_err(VariableRefusal::Process)
    }
}

/// The column of random values that belongs to a name (FNV-1a).
pub(super) fn name_column(name: &str) -> u32 {
    name.bytes().fold(0x811C_9DC5, |hash: u32, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193))
}
