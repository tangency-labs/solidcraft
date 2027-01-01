//! Why numbers give no thread, in solidcore's terms: the failures of the screw threads
//! ([`crate::threads`]).
//!
//! Upstream: none. The thread module computes screw threads from the rules of their standards:
//! the sizes of each series, their basic dimensions, their limits of size by class and their tap
//! drills. A number that is NaN or infinite is refused as [`ThreadFailure::NotFinite`], and a
//! number outside the range a construction is made for as [`ThreadFailure::OutOfRange`]; numbers
//! that are each in range but do not make a thread together are refused as
//! [`ThreadFailure::Invalid`], with a few words on what is wrong; a thread, size or class that no
//! standard of the module has is [`ThreadFailure::NotFound`]; and numbers so large that the exact
//! arithmetic of a rule would leave its range are [`ThreadFailure::Arithmetic`]. The `Display`
//! here is plain English for logs and tests, the words the thread module has always written.
//!
//! Each records, for difftest only, the status the C++ would report (crate-private
//! `comparison_status`, read through [`crate::SolidError::sm_status`]).
//!
//! | Rust                           | Status difftest compares |
//! |--------------------------------|--------------------------|
//! | [`ThreadFailure::NotFinite`]   | `SM_ERR`                 |
//! | [`ThreadFailure::OutOfRange`]  | `SM_ERR`                 |
//! | [`ThreadFailure::Invalid`]     | `SM_ERR`                 |
//! | [`ThreadFailure::NotFound`]    | `SM_ERR`                 |
//! | [`ThreadFailure::Arithmetic`]  | `SM_ERR`                 |
//!
//! Deviations: not upstream. No failure names an entity. The failure's `operation` path says
//! which module of `crate::threads` refused (`"threads::unified"`, `"threads::pipe::american"`).

use super::{ErrorKind, Reason, SM_ERR};

/// Why a thread could not be given.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ThreadFailure {
    /// A number is NaN or infinite.
    NotFinite {
        /// What the number is (`"diameter"`, `"threads per inch"`).
        what: &'static str,
    },
    /// A number lies outside the range the construction is made for.
    OutOfRange {
        /// What the number is.
        what: &'static str,
        /// The number given.
        value: f64,
        /// The smallest value allowed (exclusive).
        above: f64,
        /// The largest value allowed (inclusive).
        up_to: f64,
    },
    /// The numbers are each in range but do not make a thread together.
    Invalid {
        /// What is wrong, in a few words.
        why: &'static str,
    },
    /// No thread, size or class of that name or those numbers.
    NotFound {
        /// What was looked for.
        what: &'static str,
    },
    /// The exact arithmetic would leave its range (only for absurdly large inputs).
    Arithmetic {
        /// The quantity being worked out.
        what: &'static str,
    },
}

impl ThreadFailure {
    /// The status the C++ would report: [`SM_ERR`] (a comparison detail; nothing upstream).
    pub(crate) const fn comparison_status(&self) -> i32 {
        match self {
            Self::NotFinite { .. }
            | Self::OutOfRange { .. }
            | Self::Invalid { .. }
            | Self::NotFound { .. }
            | Self::Arithmetic { .. } => SM_ERR,
        }
    }

    /// Its stable [`ErrorKind`]: [`ErrorKind::InvalidInput`] for a number that is not finite or
    /// out of range, for numbers that make no thread and for a thread, size or class that no
    /// standard has (each a fact of the numbers or the name given: change them);
    /// [`ErrorKind::Unsupported`] for [`ThreadFailure::Arithmetic`] (numbers so large that the
    /// exact arithmetic of the rules does not hold them).
    #[must_use]
    pub const fn kind(&self) -> ErrorKind {
        match self {
            Self::NotFinite { .. }
            | Self::OutOfRange { .. }
            | Self::Invalid { .. }
            | Self::NotFound { .. } => ErrorKind::InvalidInput,
            Self::Arithmetic { .. } => ErrorKind::Unsupported,
        }
    }
}

impl core::fmt::Display for ThreadFailure {
    #[cold]
    #[inline(never)]
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::NotFinite { what } => write!(f, "the {what} is not a finite number"),
            Self::OutOfRange {
                what,
                value,
                above,
                up_to,
            } => write!(
                f,
                "the {what} {value} is outside the range above {above} up to {up_to}"
            ),
            Self::Invalid { why } => write!(f, "not a thread: {why}"),
            Self::NotFound { what } => write!(f, "no such {what}"),
            Self::Arithmetic { what } => write!(
                f,
                "the {what} cannot be worked out exactly for these numbers"
            ),
        }
    }
}

impl crate::SolidError {
    /// The thread failure behind this error, for a [`crate::SolidError::Failed`] with a
    /// [`Reason::Threads`].
    #[must_use]
    pub fn thread_failure(&self) -> Option<&ThreadFailure> {
        match self {
            Self::Failed(f) => match &f.reason {
                Reason::Threads(t) => Some(t),
                _ => None,
            },
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SolidError;

    /// Every failure: its kind, the status difftest compares, its words, and the error that
    /// carries it.
    #[test]
    fn kinds_words_and_the_error() {
        let failures = [
            (
                ThreadFailure::NotFinite { what: "diameter" },
                ErrorKind::InvalidInput,
                "the diameter is not a finite number",
            ),
            (
                ThreadFailure::OutOfRange {
                    what: "pitch",
                    value: -1.0,
                    above: 0.0,
                    up_to: 100.0,
                },
                ErrorKind::InvalidInput,
                "the pitch -1 is outside the range above 0 up to 100",
            ),
            (
                ThreadFailure::Invalid {
                    why: "the pitch is too coarse for the diameter",
                },
                ErrorKind::InvalidInput,
                "not a thread: the pitch is too coarse for the diameter",
            ),
            (
                ThreadFailure::NotFound { what: "class" },
                ErrorKind::InvalidInput,
                "no such class",
            ),
            (
                ThreadFailure::Arithmetic {
                    what: "pitch diameter",
                },
                ErrorKind::Unsupported,
                "the pitch diameter cannot be worked out exactly for these numbers",
            ),
        ];
        for (f, kind, words) in failures {
            assert_eq!(f.kind(), kind, "{f:?}");
            assert_eq!(f.comparison_status(), SM_ERR, "{f:?}");
            assert_eq!(f.to_string(), words);
            let e = SolidError::new("threads::x", f);
            assert_eq!(e.thread_failure(), Some(&f));
            assert_eq!(e.to_string(), format!("threads::x: {words}"));
            assert_eq!(e.kind(), kind, "{f:?}");
            assert_eq!(e.operation(), "threads::x");
            assert_eq!(e.sm_status(), Some(SM_ERR));
        }
        assert_eq!(SolidError::sm_err("threads::x").thread_failure(), None);
    }
}
