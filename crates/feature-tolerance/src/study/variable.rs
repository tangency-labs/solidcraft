//! A study's input dimension.

use super::refusal::name_refusal;
use super::{Limit, Limits, Place, Unit, VariableRefusal};

/// The largest angle a variable may reach, in degrees: two whole turns.
pub const MAX_ANGLE: f64 = 720.0;

/// One dimension of a part, with its limits. Build it with [`Variable::new`], so that a later
/// field with a neutral default breaks no caller.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Variable {
    /// Unique in its study.
    pub name: String,
    pub nominal: f64,
    pub limits: Limits,
    /// What `nominal` and `limits` are in: mm unless set.
    pub unit: Unit,
}

impl Variable {
    #[must_use]
    pub fn new(name: impl Into<String>, nominal: f64, limits: Limits) -> Self {
        Self { name: name.into(), nominal, limits, unit: Unit::default() }
    }

    /// The dimension's size at one of its limits.
    #[must_use]
    pub fn at(&self, limit: Limit) -> f64 {
        self.nominal + self.limits.at(limit)
    }

    /// The dimension's size at a place between its limits, in its own unit.
    #[must_use]
    pub fn size(&self, place: Place) -> f64 {
        match place {
            Place::At(limit) => self.at(limit),
            Place::Inside(size) => size,
        }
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
        if self.unit == Unit::Degree && [self.at(Limit::Lower), self.nominal, self.at(Limit::Upper)].iter().any(|a| a.abs() > MAX_ANGLE) {
            return Err(VariableRefusal::Angle);
        }
        Ok(())
    }
}
