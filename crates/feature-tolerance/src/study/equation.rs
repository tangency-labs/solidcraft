//! How variables make up a closing dimension. Each kind is a file of its own.

mod linear;

pub use linear::{Linear, MAX_TERMS, Term};

use super::{Closing, ClosingRefusal, Variable};

/// What every kind of equation can do.
pub trait EquationKind {
    /// The closing dimension's nominal value, its worst case and what each variable adds to it.
    /// The variables have been checked: finite numbers, limits in order.
    fn closing(&self, variables: &[Variable]) -> Result<Closing, ClosingRefusal>;
}

/// The equation of a closing dimension.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Equation {
    /// A sum of variables, each with a coefficient.
    Linear(Linear),
}

impl Equation {
    fn kind(&self) -> &dyn EquationKind {
        match self {
            Self::Linear(linear) => linear,
        }
    }
}

impl EquationKind for Equation {
    fn closing(&self, variables: &[Variable]) -> Result<Closing, ClosingRefusal> {
        self.kind().closing(variables)
    }
}
