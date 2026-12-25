//! Why a study is refused. Each message names the row, counted from 1, or the closing dimension,
//! which messages call a measure as the commands do.

use thiserror::Error;

use super::equation::MAX_TERMS;
use super::limits::SIZE_ACCURACY;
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
    #[error("the nominal size ({nominal:?}) is too far from the size {size:?} to work out their difference to {SIZE_ACCURACY:e} mm")]
    SizeLost { nominal: f64, size: f64 },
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
