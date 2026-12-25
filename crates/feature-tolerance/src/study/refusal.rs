//! Why a study is refused. Each message names the row, counted from 0 as in the request, and its
//! name.

use thiserror::Error;

use super::equation::{MAX_CHAIN_VARIABLES, MAX_LINKS, MAX_TERMS};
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
    #[error("`links` must contain at least 1 link")]
    NoLinks,
    #[error("`links` accepts at most {MAX_LINKS} items")]
    TooManyLinks,
    #[error("`links` may use at most {MAX_CHAIN_VARIABLES} different variables")]
    TooManyChainVariables,
    #[error("links[{link}]: the study has no such variable")]
    NoSuchLinkVariable { link: usize },
    #[error("links[{link}]: `axis` must be finite and have a length")]
    LinkAxis { link: usize },
    #[error("links[{link}]: a shift takes a length, but the variable is an angle")]
    ShiftByAngle { link: usize },
    #[error("links[{link}]: a turn takes an angle, but the variable is a length")]
    TurnByLength { link: usize },
    #[error("`measure`: `direction` must be finite and have a length")]
    MeasureDirection,
    #[error("`measure`: the chain ends on its start at nominal size, where a distance has no direction; measure along a direction instead")]
    NoDirection,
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
