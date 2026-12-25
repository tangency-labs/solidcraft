//! Tolerance studies: named dimensions with limits, the closing dimensions they add up to, and the
//! requirements those must meet.
//!
//! A [`Variable`] is one dimension with its [`Limits`]. A [`ClosingDimension`] says by an
//! [`Equation`] how variables make up the dimension that results (a gap, an overall length) and may
//! carry a [`Requirement`]. [`evaluate`] gives each closing dimension's nominal value and worst
//! case, checks both limits of its requirement and names the variables behind each violated one.
//!
//! How a dimension comes out of production is a [`Process`], kept apart from its limits: limits say
//! what a drawing allows, a process what is made. Where processes are known, a result also has a
//! [`ClosingSpread`], and [`simulation`] can draw parts and count how assemblies end. The worst case and the requirement check never read a process.
//!
//! Every length is in mm. Variables are named by their index here; names are for messages.
//!
//! # Adding to a study
//!
//! Each addition is a file of its own and touches one line here or in [`equation`]:
//!
//! - **An equation kind** (an angle, a path in space): a file under `study/equation/` with a type
//!   that implements [`EquationKind`], and one variant of [`Equation`]. A [`Closing`] is all that
//!   [`evaluate`] and the requirement check read, so neither changes.
//! - **A temperature** or anything else about a variable: a module beside
//!   [`variable`] with its own type, held by one new field of [`Variable`] that [`Variable::new`]
//!   leaves neutral. Callers build variables with `new`, so none of them breaks.
//! - **A process kind:** a variant of [`Process`] with its [`Spread`].
//! - **A shared effect** says which variables vary together. Only a [`ClosingSpread`] and a simulation
//!   read it.
//! - **A saved record:** the saved type lives in the crate that saves it, with its conversion to a
//!   [`Study`]. The types here have no serialised form, so they can change without a format change.

use std::collections::BTreeMap;

mod closing;
pub mod equation;
mod limits;
mod planning;
mod process;
mod refusal;
mod requirement;
mod shared_effect;
pub mod simulation;
mod spread;
mod variable;

pub use closing::{Closing, ClosingDimension, ClosingResult, Influence};
pub use equation::{Equation, EquationKind, Linear, Term, Unbuilt};
pub use limits::{Limit, Limits, Range};
pub use planning::{MAX_PLANNING_FACTOR, Planning};
pub use process::{NormalSpread, Process, ProcessRefusal, Shape, Spread};
pub use refusal::{ClosingRefusal, StudyRefusal, VariableRefusal, row, shown};
pub use requirement::{Cause, Requirement, RequirementRefusal, Violation};
pub use shared_effect::{MAX_SHARED_EFFECTS, SharedEffect, SharedEffectRefusal};
pub use spread::{ClosingSpread, FailureRates, RANGE_SIGMAS, VarianceShare};
pub use variable::Variable;

/// Most variables of one study.
pub const MAX_VARIABLES: usize = 256;
/// Most closing dimensions of one study.
pub const MAX_CLOSING_DIMENSIONS: usize = 64;
/// Longest name of a variable or closing dimension, in characters.
pub const MAX_NAME: usize = 200;

/// A study as its author states it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Study {
    pub variables: Vec<Variable>,
    pub closing_dimensions: Vec<ClosingDimension>,
    /// Which variables vary together. None: all are independent of each other.
    pub shared_effects: Vec<SharedEffect>,
    /// Widens each closing dimension's statistical range for its [`Planning`], from 1 to
    /// [`MAX_PLANNING_FACTOR`].
    pub planning_factor: Option<f64>,
}

/// Checks a study and evaluates every closing dimension, in the order given.
pub fn evaluate(study: &Study) -> Result<Vec<ClosingResult>, StudyRefusal> {
    check(study)?;
    if study.planning_factor.is_some_and(|factor| !(1.0..=MAX_PLANNING_FACTOR).contains(&factor)) {
        return Err(StudyRefusal::PlanningFactor);
    }
    let pairs = shared_effect::pairs(study)?;
    let all: Vec<usize> = (0..study.variables.len()).collect();
    let correlation = if pairs.is_empty() { None } else { Some(shared_effect::matrix(study, &pairs, &all)?) };
    study
        .closing_dimensions
        .iter()
        .enumerate()
        .map(|(index, dimension)| {
            dimension.evaluate(&study.variables, correlation.as_ref(), study.planning_factor).map_err(|why| StudyRefusal::Closing {
                index,
                name: dimension.name.clone(),
                why,
            })
        })
        .collect()
}

/// The counts, names and numbers that need no equation.
fn check(study: &Study) -> Result<(), StudyRefusal> {
    check_variables(&study.variables)?;
    match study.closing_dimensions.len() {
        0 => return Err(StudyRefusal::NoClosingDimensions),
        1..=MAX_CLOSING_DIMENSIONS => {}
        _ => return Err(StudyRefusal::TooManyClosingDimensions),
    }
    let mut seen = BTreeMap::new();
    for (index, dimension) in study.closing_dimensions.iter().enumerate() {
        let refused = |why| StudyRefusal::Closing { index, name: dimension.name.clone(), why };
        dimension.check().map_err(refused)?;
        if let Some(first) = seen.insert(dimension.name.as_str(), index) {
            return Err(refused(ClosingRefusal::NameTaken { first }));
        }
    }
    Ok(())
}

/// Checks the variables on their own, before a caller looks them up by name.
pub fn check_variables(variables: &[Variable]) -> Result<(), StudyRefusal> {
    match variables.len() {
        0 => return Err(StudyRefusal::NoVariables),
        1..=MAX_VARIABLES => {}
        _ => return Err(StudyRefusal::TooManyVariables),
    }
    let mut seen = BTreeMap::new();
    for (index, variable) in variables.iter().enumerate() {
        let refused = |why| StudyRefusal::Variable { index, name: variable.name.clone(), why };
        variable.check().map_err(refused)?;
        if let Some(first) = seen.insert(variable.name.as_str(), index) {
            return Err(refused(VariableRefusal::NameTaken { first }));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
