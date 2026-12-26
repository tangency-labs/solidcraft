//! Why a study is refused. Each message names the row, counted from 1, or the closing dimension,
//! which messages call a measure as the commands do.

use thiserror::Error;

use super::equation::{Axis, MAX_CHAIN_VARIABLES, MAX_STEPS, MAX_TERMS, Plane};
use super::variable::MAX_ANGLE;
use super::{MAX_CLOSING_DIMENSIONS, MAX_NAME, MAX_VARIABLES, RequirementRefusal};

#[derive(Debug, Clone, PartialEq, Error)]
pub enum StudyRefusal {
    #[error("`variables` must contain at least 1 variable")]
    NoVariables,
    #[error("`variables` accepts at most {MAX_VARIABLES} items")]
    TooManyVariables,
    #[error("`measures` must contain at least 1 measure")]
    NoClosingDimensions,
    #[error("`measures` accepts at most {MAX_CLOSING_DIMENSIONS} items")]
    TooManyClosingDimensions,
    #[error("{}: {why}", row(*.index, .name))]
    Variable { index: usize, name: String, why: VariableRefusal },
    #[error("{}: {why}", measure(*.index, .name))]
    Closing { index: usize, name: String, why: ClosingRefusal },
}

/// Why a name is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum NameRefusal {
    #[error("`name` must not be empty")]
    Empty,
    #[error("`name` must have at most {MAX_NAME} characters")]
    TooLong,
}

#[derive(Debug, Clone, PartialEq, Error)]
pub enum VariableRefusal {
    #[error(transparent)]
    Name(NameRefusal),
    #[error("row {} has the same name", .first + 1)]
    NameTaken { first: usize },
    #[error("`nominal` must be finite")]
    Nominal,
    #[error("the limits must be finite")]
    Limits,
    #[error("the lower limit ({lower}) must be <= the upper limit ({upper})")]
    LimitsCrossed { lower: f64, upper: f64 },
    #[error("the sizes at the limits overflowed finite double precision")]
    Overflow,
    #[error("an angle must stay between -{MAX_ANGLE} and {MAX_ANGLE} degrees")]
    Angle,
}

/// Why a closing dimension is refused. An equation kind of its own may add its reasons here.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum ClosingRefusal {
    #[error(transparent)]
    Name(NameRefusal),
    #[error("measure {} has the same name", .first + 1)]
    NameTaken { first: usize },
    #[error("`requirement`: {0}")]
    Requirement(RequirementRefusal),
    #[error("the equation must have at least 1 row")]
    NoTerms,
    #[error("the equation accepts at most {MAX_TERMS} rows")]
    TooManyTerms,
    #[error("row {}: the variable is not defined in this study", .term + 1)]
    NoSuchVariable { term: usize },
    #[error("row {}: the factor must be finite and non-zero", .term + 1)]
    Coefficient { term: usize },
    #[error("row {}: the variable is an angle, but a sum takes lengths", .term + 1)]
    TermNotLength { term: usize },
    #[error("`steps` must contain at least 1 step")]
    NoSteps,
    #[error("`steps` accepts at most {MAX_STEPS} steps, a move counted once for each axis it goes along")]
    TooManySteps,
    #[error("`steps` may use at most {MAX_CHAIN_VARIABLES} different variables")]
    TooManyChainVariables,
    #[error("step {}: the variable is not defined in this study", .step + 1)]
    NoSuchStepVariable { step: usize },
    #[error("step {}: a fixed amount must be finite", .step + 1)]
    StepSize { step: usize },
    #[error("step {}: the factor must be finite and non-zero", .step + 1)]
    StepCoefficient { step: usize },
    #[error("step {}: a move needs `x`, `y` or `z`", .step + 1)]
    EmptyMove { step: usize },
    #[error("step {}: a move takes a length, but the variable is an angle", .step + 1)]
    MoveByAngle { step: usize },
    #[error("step {}: a turn takes an angle, but the variable is a length", .step + 1)]
    TurnByLength { step: usize },
    #[error("step {}: a turn must stay between -{MAX_ANGLE} and {MAX_ANGLE} degrees", .step + 1)]
    TurnTooFar { step: usize },
    #[error("step {}: a move along {axis} leaves the plane {plane}", .step + 1)]
    MoveLeavesPlane { step: usize, axis: Axis, plane: Plane },
    #[error("step {}: a turn about {axis} leaves the plane {plane}", .step + 1)]
    TurnLeavesPlane { step: usize, axis: Axis, plane: Plane },
    #[error("the chain is too long or its numbers are too large to check to a millionth of a millimetre")]
    TooCoarse,
    #[error("`read`: `along` must be finite and have a length")]
    ReadDirection,
    #[error("`read`: `along` leaves the plane {plane}")]
    ReadLeavesPlane { plane: Plane },
    #[error("the fixed length must be finite")]
    Constant,
    #[error("the values overflowed finite double precision")]
    Overflow,
}

pub(super) fn name_refusal(name: &str) -> Option<NameRefusal> {
    if name.trim().is_empty() {
        Some(NameRefusal::Empty)
    } else if name.chars().nth(MAX_NAME).is_some() {
        Some(NameRefusal::TooLong)
    } else {
        None
    }
}

/// A variable's row as messages name it: ``row 2 `Insert` ``. A blank name is left out.
#[must_use]
pub fn row(index: usize, name: &str) -> String {
    let number = index.saturating_add(1);
    if name.trim().is_empty() { format!("row {number}") } else { format!("row {number} `{}`", shown(name)) }
}

/// A closing dimension as messages name it: ``measure `Gap` ``, or by its place without a name.
#[must_use]
pub fn measure(index: usize, name: &str) -> String {
    if name.trim().is_empty() { format!("measure {}", index.saturating_add(1)) } else { format!("measure `{}`", shown(name)) }
}

/// A name as messages show it: cut short when it is longer than a name may be.
#[must_use]
pub fn shown(name: &str) -> String {
    let mut chars = name.chars();
    let mut shown: String = chars.by_ref().take(MAX_NAME).collect();
    if chars.next().is_some() {
        shown.push('…');
    }
    shown
}
