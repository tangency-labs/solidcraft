//! A study's input dimension.

use super::refusal::name_refusal;
use super::{Drift, Limit, Limits, Process, VariableRefusal};

/// What the stated process already covers, or a separate long-term scenario.
/// The conventional shift fixes the centre for this case. It adds no variance.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Centre {
    #[default]
    AsGiven,
    /// The observed spread already includes drift.
    Overall,
    LongTermLow,
    LongTermHigh,
}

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
    pub centre: Centre,
    /// Which random values a simulation draws for it. `None` makes it from the name.
    pub draw_number: Option<u32>,
}

impl Variable {
    #[must_use]
    pub fn new(name: impl Into<String>, nominal: f64, limits: Limits) -> Self {
        Self { name: name.into(), nominal, limits, process: Process::default(), drift: Drift::None, centre: Centre::default(), draw_number: None }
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
        if ![Limit::Lower, Limit::Upper].iter().all(|limit| self.at(*limit).is_finite()) {
            return Err(VariableRefusal::Overflow);
        }
        self.spread().map(|_| ()).map_err(VariableRefusal::Process)
    }
}
