//! The gear crate's error: a gear function's refusal, with the typed reason.

use solidcraft_feature_shaft_spline::{Refused, TeethFailure};

/// A gear function's refusal: the function and the typed failure it names. A refusal from a
/// shaft-spline function the gear crate calls is mapped into it where gear calls that function.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Error {
    /// The function that refuses.
    pub operation: &'static str,
    /// Why.
    pub failure: TeethFailure,
}

/// A gear function's answer.
pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    /// The refusal of `operation` for `failure`.
    #[must_use]
    pub fn teeth(operation: &'static str, failure: TeethFailure) -> Self {
        Self { operation, failure }
    }

    /// The typed failure behind the refusal.
    #[must_use]
    pub fn teeth_failure(&self) -> Option<&TeethFailure> {
        Some(&self.failure)
    }

    /// The function that refuses.
    #[must_use]
    pub fn operation(&self) -> &'static str {
        self.operation
    }
}

impl From<Refused> for Error {
    fn from(r: Refused) -> Self {
        Self { operation: r.operation, failure: r.failure }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.operation, self.failure)
    }
}

impl std::error::Error for Error {}
