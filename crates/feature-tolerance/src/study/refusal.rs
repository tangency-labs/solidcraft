//! Why a study is refused. Each message names the row, counted from 0 as in the request, and its
//! name.

use thiserror::Error;

use super::equation::MAX_TERMS;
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
    #[error("variables[{index}]{}: {why}", quoted(.name))]
    Variable { index: usize, name: String, why: VariableRefusal },
    #[error("closing_dimensions[{index}]{}: {why}", quoted(.name))]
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

/// ` (`name`)`, cut short when it is too long and left out when it is blank.
fn quoted(name: &str) -> String {
    if name.trim().is_empty() {
        return String::new();
    }
    let mut chars = name.chars();
    let mut shown: String = chars.by_ref().take(MAX_NAME).collect();
    if chars.next().is_some() {
        shown.push('…');
    }
    format!(" (`{shown}`)")
}
