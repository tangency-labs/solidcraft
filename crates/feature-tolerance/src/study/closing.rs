//! The dimension a chain of variables closes with.

use cad_geom::correlation::Correlation;

use super::refusal::name_refusal;
use super::{ClosingRefusal, ClosingSpread, Equation, EquationKind, Limit, Planning, Range, Requirement, Variable, Violation};

/// A dimension that results from others, such as a gap.
#[derive(Debug, Clone, PartialEq)]
pub struct ClosingDimension {
    /// Unique in its study.
    pub name: String,
    pub equation: Equation,
    /// Without one the dimension is evaluated and not checked.
    pub requirement: Option<Requirement>,
}

/// What an equation says about its closing dimension.
#[derive(Debug, Clone, PartialEq)]
pub struct Closing {
    /// With every variable at its nominal value.
    pub nominal: f64,
    /// The worst case: every variable free between its limits.
    pub range: Range,
    /// How far the computed numbers may be from the exact ones for the decimals typed in.
    pub rounding: f64,
    /// One entry a variable the equation names, in the order it first names them.
    pub influences: Vec<Influence>,
}

/// What one variable adds to a closing dimension.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Influence {
    /// The variable's index in the study.
    pub variable: usize,
    /// How far the closing dimension moves for each mm of the variable.
    pub sensitivity: f64,
    /// The variable's limit at which the closing dimension is lowest. It is highest at the other.
    pub min_at: Limit,
    /// How far the variable moves the closing dimension from nominal to its minimum.
    pub to_min: f64,
    /// How far the variable moves the closing dimension from nominal to its maximum.
    pub to_max: f64,
}

/// An evaluated closing dimension.
#[derive(Debug, Clone, PartialEq)]
pub struct ClosingResult {
    pub closing: Closing,
    /// The limits of the requirement that the worst case passes: none, one or both, the lower one
    /// first. Always empty without a requirement.
    pub violations: Vec<Violation>,
    /// How it spreads in production, when at least one of its variables has a known process.
    pub spread: Option<ClosingSpread>,
    /// The range to plan with, when the study has a planning factor and this dimension a spread.
    pub planning: Option<Planning>,
}

impl ClosingDimension {
    pub(super) fn check(&self) -> Result<(), ClosingRefusal> {
        if let Some(why) = name_refusal(&self.name) {
            return Err(ClosingRefusal::Name(why));
        }
        self.requirement.as_ref().map_or(Ok(()), |r| r.check().map_err(ClosingRefusal::Requirement))
    }

    /// `correlation` has one value for each of `variables`; without one they are independent.
    pub(super) fn evaluate(
        &self,
        variables: &[Variable],
        correlation: Option<&Correlation>,
        planning_factor: Option<f64>,
    ) -> Result<ClosingResult, ClosingRefusal> {
        let closing = self.equation.closing(variables)?;
        let violations = self.requirement.map_or_else(Vec::new, |r| r.violations(&closing));
        let spread = ClosingSpread::of(&closing, self.requirement, variables, correlation)?;
        let planning = spread.as_ref().zip(planning_factor).map(|(spread, factor)| Planning::of(spread, factor)).transpose()?;
        Ok(ClosingResult { closing, violations, spread, planning })
    }
}
