//! How variables make up a closing dimension. Each kind is a file of its own.

mod linear;

pub use linear::{Linear, MAX_TERMS, Term};

use super::{Closing, ClosingRefusal, Variable};

/// What every kind of equation can do.
pub trait EquationKind {
    /// The closing dimension's nominal value, its worst case and what each variable adds to it.
    /// The variables have been checked: finite numbers, limits in order.
    fn closing(&self, variables: &[Variable]) -> Result<Closing, ClosingRefusal>;

    /// The closing dimension of one assembly, whose parts have these `sizes`: one a variable, in the
    /// study's order. `closing` is what [`EquationKind::closing`] gave for the equation, so that both
    /// take a variable named several times with the same sensitivity.
    fn value(&self, closing: &Closing, sizes: &[f64]) -> Result<f64, Unbuilt>;

    /// How much work one [`value`](EquationKind::value) is, in terms of a sum (some nanoseconds
    /// each). It bounds how many assemblies a simulation may build.
    fn steps(&self) -> usize;
}

/// Why one assembly of a simulation has no closing dimension. The two are counted apart: parts that
/// do not go together are a failure, a calculation without an answer is not known to be one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unbuilt {
    /// Parts of these sizes do not go together.
    NotAssembled,
    /// The calculation found no answer.
    Unsolved,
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

    fn value(&self, closing: &Closing, sizes: &[f64]) -> Result<f64, Unbuilt> {
        self.kind().value(closing, sizes)
    }

    fn steps(&self) -> usize {
        self.kind().steps()
    }
}
