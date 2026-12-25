//! A study's input dimension.

use super::refusal::name_refusal;
use super::{Limit, Limits, Process, VariableRefusal};

/// One dimension of a part, with its limits. Build it with [`Variable::new`], so that a later
/// field with a neutral default breaks no caller.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Variable {
    /// Unique in its study.
    pub name: String,
    pub nominal: f64,
    pub limits: Limits,
    /// How its production spreads. [`Variable::new`] leaves it at [`Process::LimitsOnly`].
    pub process: Process,
    /// The share of the limits' half width, 0 to 1, by which the mean of a normal process may drift
    /// to each side. The rest is left to the spread around it, unless that was measured.
    /// [`Variable::new`] leaves it at 0.
    pub shift_share: f64,
}

impl Variable {
    #[must_use]
    pub fn new(name: impl Into<String>, nominal: f64, limits: Limits) -> Self {
        Self { name: name.into(), nominal, limits, process: Process::LimitsOnly, shift_share: 0.0 }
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
