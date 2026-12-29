//! The local linear equation of a prescribed placement chain, with one term per physical input.
//! The intervals enclose rounding in the equation. They do not bound the error of using it
//! away from its working position. Use [`Chain::range`] for bounds on the original chain.

use super::{Chain, ChainError, Link, Measure};
use crate::interval::Ivl;

/// The unit of a physical input. The reading is always in millimetres.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    /// A translation.
    Millimetre,
    /// A rotation.
    Radian,
}

/// One numbered input of the chain at the working position.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coordinate<Id> {
    /// The caller's identity for the physical quantity, shared across all its uses.
    pub id: Id,
    /// The unit of both the physical value and the chain coordinate.
    pub unit: Unit,
    /// The physical value before scaling.
    pub value: f64,
    /// The signed ratio of chain coordinate to physical value, e.g. 0.5 for a midplane
    /// measured from a fixed wall. A direct input has scale 1.
    pub scale: f64,
}

/// A physical input and its signed effect, summed over its uses.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Term<Id> {
    /// The original physical identity.
    pub id: Id,
    /// The unit of `at`.
    pub unit: Unit,
    /// The physical value at the working position.
    pub at: f64,
    /// The derivative in mm per mm or mm per radian.
    pub coefficient: Ivl,
}

/// The equation `constant + Σ coefficient × input`, in mm.
#[derive(Clone, Debug, PartialEq)]
pub struct Projection<Id> {
    /// The original reading at the working position.
    pub value: Ivl,
    /// The intercept `f(x₀) − J x₀`, including fixed placements.
    pub constant: Ivl,
    /// One term per physical identity in first input order, including zero effects.
    pub terms: Vec<Term<Id>>,
}

/// Why a projection could not be formed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectionError {
    /// The underlying chain refused the reading or the equation overflowed.
    Chain(ChainError),
    /// The input at this index has the wrong unit for a link.
    WrongUnit(usize),
    /// This input names an earlier physical quantity with a different value or unit.
    ConflictingInput(usize),
}

impl std::fmt::Display for ProjectionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Chain(error) => error.fmt(f),
            Self::WrongUnit(i) => write!(f, "input {i} has the wrong unit for its link"),
            Self::ConflictingInput(i) => write!(f, "input {i} changes a shared value or its unit"),
        }
    }
}

impl std::error::Error for ProjectionError {}

impl Chain {
    /// Project at `coordinates` in chain input order. Each working coordinate is the
    /// floating-point product `value * scale`. Links sharing one coordinate are already
    /// combined by [`Chain::effects`]. Different coordinates driven by the same physical
    /// quantity contribute their scaled derivatives to one term. Give them the same ID,
    /// unit and unscaled value. Call this again after changing the working position.
    ///
    /// # Errors
    /// [`ProjectionError`] for inconsistent inputs, a singular measure or nonfinite arithmetic.
    pub fn project<Id: Copy + Eq>(
        &self,
        measure: Measure,
        coordinates: &[Coordinate<Id>],
    ) -> Result<Projection<Id>, ProjectionError> {
        self.check_count(coordinates.len())
            .map_err(ProjectionError::Chain)?;
        for link in self.links() {
            let (index, unit) = match *link {
                Link::Fixed(_) => continue,
                Link::Shift { input, .. } => (input, Unit::Millimetre),
                Link::Turn { input, .. } => (input, Unit::Radian),
            };
            if coordinates.get(index).map(|c| c.unit) != Some(unit) {
                return Err(ProjectionError::WrongUnit(index));
            }
        }
        let at: Vec<_> = coordinates.iter().map(|c| c.value * c.scale).collect();
        let effects = self.effects(measure, &at).map_err(ProjectionError::Chain)?;
        let mut terms: Vec<Term<Id>> = Vec::new();
        for (index, (c, effect)) in coordinates.iter().zip(effects.by_input).enumerate() {
            let coefficient = effect.mul_ulp(Ivl::from(c.scale));
            if let Some(term) = terms.iter_mut().find(|t| t.id == c.id) {
                if term.unit != c.unit || term.at != c.value {
                    return Err(ProjectionError::ConflictingInput(index));
                }
                term.coefficient = term.coefficient.add_ulp(coefficient);
            } else {
                terms.push(Term {
                    id: c.id,
                    unit: c.unit,
                    at: c.value,
                    coefficient,
                });
            }
        }
        let constant = terms.iter().fold(effects.value, |sum, term| {
            sum.sub_ulp(term.coefficient.mul_ulp(Ivl::from(term.at)))
        });
        if !constant.is_finite() {
            return Err(ProjectionError::Chain(ChainError::NotFinite));
        }
        Ok(Projection {
            value: effects.value,
            constant,
            terms,
        })
    }
}

impl<Id> Projection<Id> {
    /// Evaluate the local estimate by physical identity in the requested unit. Using
    /// `f(x₀) + J (x − x₀)` avoids losing the nominal reading to cancellation against
    /// the intercept. Returns `None` for a missing value or nonfinite arithmetic.
    pub fn evaluate(&self, mut input: impl FnMut(&Id, Unit) -> Option<f64>) -> Option<Ivl> {
        let mut sum = self.value;
        for term in &self.terms {
            let delta = Ivl::from(input(&term.id, term.unit)?).sub_ulp(Ivl::from(term.at));
            sum = sum.add_ulp(term.coefficient.mul_ulp(delta));
        }
        sum.is_finite().then_some(sum)
    }
}
