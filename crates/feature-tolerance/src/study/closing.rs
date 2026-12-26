//! The dimension a chain of variables closes with.

use super::refusal::name_refusal;
use super::{ClosingRefusal, Equation, EquationKind, Limit, Place, Range, Requirement, Status, Variable, Violation};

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
    /// The worst case: every variable free between its limits. No variables take the closing
    /// dimension past it.
    pub range: Range,
    /// The lowest and highest values that real sizes within the limits were found to give. Equal to
    /// `range` for a sum; an equation that searches for its worst case may stop with a gap.
    pub found: Range,
    /// How far the computed numbers may be from the exact ones for the decimals typed in.
    pub rounding: f64,
    /// One entry a variable the equation names, in the order it first names them.
    pub influences: Vec<Influence>,
    /// None for a sum, which is its own estimate, and where nothing has a sensitivity.
    pub estimate: Option<Estimate>,
}

/// The straight-line estimate of a closing dimension that is not a sum: `constant` plus each
/// variable times its sensitivity at nominal. It can miss the worst case either way.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Estimate {
    pub constant: f64,
    pub range: Range,
}

/// What one variable adds to a closing dimension.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Influence {
    /// The variable's index in the study.
    pub variable: usize,
    /// How far the closing dimension moves for each mm of the variable, or each radian of an angle.
    /// None where that is undefined: a distance of 0 has no direction to change in.
    pub sensitivity: Option<f64>,
    /// Where the variable is when the closing dimension is lowest.
    pub min_at: Place,
    /// Where the variable is when the closing dimension is highest.
    pub max_at: Place,
    /// How far the variable moves the closing dimension from nominal to its minimum: how far
    /// that minimum is from where it would be with this variable alone back at nominal.
    pub to_min: f64,
    /// The same towards its maximum.
    pub to_max: f64,
}

/// An evaluated closing dimension.
#[derive(Debug, Clone, PartialEq)]
pub struct ClosingResult {
    pub closing: Closing,
    /// The limits of the requirement that the worst case passes: none, one or both, the lower one
    /// first. Always empty without a requirement.
    pub violations: Vec<Violation>,
    /// The limits neither proved kept nor shown passed, the lower one first.
    pub undecided: Vec<Limit>,
}

impl ClosingResult {
    /// Whether every limit of the requirement is proved kept. True without a requirement.
    #[must_use]
    pub fn satisfied(&self) -> bool {
        self.violations.is_empty() && self.undecided.is_empty()
    }
}

impl ClosingDimension {
    pub(super) fn check(&self) -> Result<(), ClosingRefusal> {
        if let Some(why) = name_refusal(&self.name) {
            return Err(ClosingRefusal::Name(why));
        }
        self.requirement.as_ref().map_or(Ok(()), |r| r.check().map_err(ClosingRefusal::Requirement))
    }

    pub(super) fn evaluate(&self, variables: &[Variable]) -> Result<ClosingResult, ClosingRefusal> {
        let closing = self.equation.closing(variables)?;
        if self.requirement.is_some_and(|r| r.overflows(&closing)) {
            return Err(ClosingRefusal::Overflow);
        }
        let violations = self.requirement.map_or_else(Vec::new, |r| r.violations(&closing));
        let checks = self.requirement.map_or_else(Vec::new, |r| r.checks(&closing));
        let undecided = checks.iter().filter(|c| c.status == Status::Undecided).map(|c| c.limit).collect();
        Ok(ClosingResult { closing, violations, undecided })
    }
}
