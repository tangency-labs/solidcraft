//! Why a study is refused. Each message names the row, counted from 0 as in the request, and its
//! name.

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
    #[error("`closing_dimensions` must contain at least 1 closing dimension")]
    NoClosingDimensions,
    #[error("`closing_dimensions` accepts at most {MAX_CLOSING_DIMENSIONS} items")]
    TooManyClosingDimensions,
    #[error("{}: {why}", row("variables", *.index, .name))]
    Variable { index: usize, name: String, why: VariableRefusal },
    #[error("{}: {why}", row("closing_dimensions", *.index, .name))]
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
    #[error("variables[{first}] has the same name")]
    NameTaken { first: usize },
    #[error("`nominal` must be finite")]
    Nominal,
    #[error("the limits must be finite")]
    Limits,
    #[error("the lower limit ({lower}) must be <= the upper limit ({upper})")]
    LimitsCrossed { lower: f64, upper: f64 },
    #[error("an angle must stay between -{MAX_ANGLE} and {MAX_ANGLE} degrees")]
    Angle,
}

/// Why a closing dimension is refused. An equation kind of its own may add its reasons here.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum ClosingRefusal {
    #[error(transparent)]
    Name(NameRefusal),
    #[error("closing_dimensions[{first}] has the same name")]
    NameTaken { first: usize },
    #[error("`requirement`: {0}")]
    Requirement(RequirementRefusal),
    #[error("`terms` must contain at least 1 term")]
    NoTerms,
    #[error("`terms` accepts at most {MAX_TERMS} items")]
    TooManyTerms,
    #[error("terms[{term}]: the study has no such variable")]
    NoSuchVariable { term: usize },
    #[error("terms[{term}]: `coefficient` must be finite and non-zero")]
    Coefficient { term: usize },
    #[error("terms[{term}]: the variable is an angle; a linear equation adds lengths")]
    TermNotLength { term: usize },
    #[error("`steps` must contain at least 1 step")]
    NoSteps,
    #[error("`steps` accepts at most {MAX_STEPS} steps, a move counted once for each axis it goes along")]
    TooManySteps,
    #[error("`steps` may use at most {MAX_CHAIN_VARIABLES} different variables")]
    TooManyChainVariables,
    #[error("steps[{step}]: the study has no such variable")]
    NoSuchStepVariable { step: usize },
    #[error("steps[{step}]: a fixed amount must be finite")]
    StepSize { step: usize },
    #[error("steps[{step}]: `coefficient` must be finite and non-zero")]
    StepCoefficient { step: usize },
    #[error("steps[{step}]: a move needs `x`, `y` or `z`")]
    EmptyMove { step: usize },
    #[error("steps[{step}]: a move takes a length, but the variable is an angle")]
    MoveByAngle { step: usize },
    #[error("steps[{step}]: a turn takes an angle, but the variable is a length")]
    TurnByLength { step: usize },
    #[error("steps[{step}]: a turn must stay between -{MAX_ANGLE} and {MAX_ANGLE} degrees")]
    TurnTooFar { step: usize },
    #[error("steps[{step}]: a move along {axis} leaves the plane {plane}")]
    MoveLeavesPlane { step: usize, axis: Axis, plane: Plane },
    #[error("steps[{step}]: a turn about {axis} leaves the plane {plane}")]
    TurnLeavesPlane { step: usize, axis: Axis, plane: Plane },
    #[error("`read`: `along` must be finite and have a length")]
    ReadDirection,
    #[error("`read`: `along` leaves the plane {plane}")]
    ReadLeavesPlane { plane: Plane },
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

/// A row as messages name it: ``variables[1] (`Insert`)``. A blank name is left out.
#[must_use]
pub fn row(list: &str, index: usize, name: &str) -> String {
    if name.trim().is_empty() { format!("{list}[{index}]") } else { format!("{list}[{index}] (`{}`)", shown(name)) }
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
