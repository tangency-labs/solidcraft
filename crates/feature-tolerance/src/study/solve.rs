//! Solves a study for one of its variables: what it must be, how far it must adjust or how much it
//! may deviate, so that a closing dimension keeps to its requirement in the worst case.
//!
//! [`solve`] changes no study. Each [`Find`] is one kind of question with its own [`Solution`];
//! the maths is [`cad_geom::linear_solve`]'s. Whether a choice works is decided by the same check
//! as [`super::evaluate`], so the two never disagree.

use cad_geom::linear_solve::{self, Allowance, Fixed, Rest, Travel, Window};
use thiserror::Error;

use super::{
    Closing, ClosingDimension, ClosingRefusal, Equation, EquationKind, Limits, Range, Requirement, Study, StudyRefusal, Variable, row,
};

/// Most values a setting may be chosen from.
pub const MAX_CHOICES: usize = 1000;

/// What to find for the variable.
#[derive(Debug, Clone, PartialEq)]
pub enum Find {
    /// The nominal value, one for all assemblies. The variable's own limits count around it. The
    /// nominal value it has in the study does not.
    Setting { available: Option<Available> },
    /// The way it must adjust when it is set anew in each assembly. Its own limits are how exactly
    /// it can be set, and its nominal value in the study does not count.
    Travel,
    /// The tolerance it may have around the nominal value it has in the study. Its limits there do
    /// not count.
    Tolerance,
}

/// The values a setting can take.
#[derive(Debug, Clone, PartialEq)]
pub enum Available {
    List(Vec<f64>),
    /// `from`, `from + step` and so on, up to `to`.
    Steps {
        from: f64,
        to: f64,
        step: f64,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Solution {
    Setting(Setting),
    Travel(Travel),
    Tolerance(Allowance),
}

/// The settings that keep to the requirement.
#[derive(Debug, Clone, PartialEq)]
pub struct Setting {
    /// Every value, whether it is available or not.
    pub values: Fixed,
    /// The value in the middle, or the one at the limit when the other side is open.
    pub best: f64,
    /// One entry an available value, in the order given. Empty when any value is.
    pub choices: Vec<Choice>,
    /// The index of the choice to take: of those that work, or of all when none does, the one
    /// nearest to `best`.
    pub best_choice: Option<usize>,
}

/// One available value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Choice {
    pub value: f64,
    /// The closing dimension's worst case with it.
    pub range: Range,
    /// How far that passes the requirement, on its worse side. `None` when it keeps to it.
    pub misses_by: Option<f64>,
}

/// Why a study is not solved.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum SolveRefusal {
    #[error(transparent)]
    Study(#[from] StudyRefusal),
    #[error("`solve`: the study has no such variable or closing dimension")]
    NoSuchRow,
    #[error("{dimension}: `requirement` is needed to solve for a variable")]
    NoRequirement { dimension: String },
    #[error("{variable}: {dimension} does not depend on it")]
    Independent { variable: String, dimension: String },
    #[error("{dimension}: only a linear equation can be solved")]
    NotLinear { dimension: String },
    #[error("`solve.available`: {0}")]
    Available(AvailableRefusal),
    #[error("{variable}: the answer overflowed finite double precision")]
    Overflow { variable: String },
}

/// Why a list of choices is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum AvailableRefusal {
    #[error("`values` must contain at least 1 value")]
    Empty,
    #[error("at most {MAX_CHOICES} values can be tried")]
    TooMany,
    #[error("values[{0}] must be finite")]
    Value(usize),
    #[error("`from`, `to` and `step` must be finite")]
    Steps,
    #[error("`step` must be > 0")]
    Step,
    #[error("`from` must be <= `to`")]
    Crossed,
}

/// Solves the study's closing dimension `closing` for its variable `variable`, both by index. The
/// other closing dimensions are checked for form and play no part.
pub fn solve(study: &Study, closing: usize, variable: usize, find: &Find) -> Result<Solution, SolveRefusal> {
    super::check(study)?;
    let dimension = study.closing_dimensions.get(closing).ok_or(SolveRefusal::NoSuchRow)?;
    let name = study.variables.get(variable).ok_or(SolveRefusal::NoSuchRow)?.name.as_str();
    let names = || (row("variables", variable, name), row("closing_dimensions", closing, &dimension.name));
    let refused = |why| StudyRefusal::Closing { index: closing, name: dimension.name.clone(), why };
    let overflow = || SolveRefusal::Overflow { variable: names().0 };

    let requirement = dimension.requirement.ok_or_else(|| SolveRefusal::NoRequirement { dimension: names().1 })?;
    let window = Window { min: requirement.min, max: requirement.max };
    let whole = dimension.equation.closing(&study.variables).map_err(refused)?;
    let coefficients = coefficients(&dimension.equation, variable).ok_or_else(|| SolveRefusal::NotLinear { dimension: names().1 })?;
    let own = whole.influences.iter().find(|i| i.variable == variable).filter(|_| !linear_solve::cancels(&coefficients));
    let own = own.ok_or_else(|| {
        let (variable, dimension) = names();
        SolveRefusal::Independent { variable, dimension }
    })?;

    // The study again, with other numbers for the one variable.
    let with = |nominal: Option<f64>, limits: Option<Limits>| -> Result<Rest, SolveRefusal> {
        let mut variables = study.variables.clone();
        if let Some(v) = variables.get_mut(variable) {
            v.nominal = nominal.unwrap_or(v.nominal);
            v.limits = limits.unwrap_or(v.limits);
        }
        let closing = dimension.equation.closing(&variables).map_err(refused)?;
        Ok(Rest { min: closing.range.min, max: closing.range.max, rounding: closing.rounding })
    };
    match find {
        Find::Setting { available } => {
            let values = linear_solve::fixed(with(Some(0.0), None)?, own.sensitivity, window).ok_or_else(overflow)?;
            let available = available.as_ref().map_or(Ok(Vec::new()), values_of).map_err(SolveRefusal::Available)?;
            let choices = choices(&study.variables, dimension, requirement, variable, available).map_err(refused)?;
            let best = middle(values);
            Ok(Solution::Setting(Setting { values, best, best_choice: best_choice(&choices, best), choices }))
        }
        Find::Travel => {
            let rest = with(Some(0.0), Some(Limits::default()))?;
            let own_range = Rest { min: own.to_min, max: own.to_max, rounding: with(Some(0.0), None)?.rounding };
            linear_solve::travel(rest, own_range, own.sensitivity, window).map(Solution::Travel).ok_or_else(overflow)
        }
        Find::Tolerance => {
            linear_solve::allowance(with(None, Some(Limits::default()))?, own.sensitivity, window).map(Solution::Tolerance).ok_or_else(overflow)
        }
    }
}

/// The factors a linear equation takes the variable with. A new kind of equation needs a way of its
/// own to be solved; until it has one this is `None` and it is refused.
fn coefficients(equation: &Equation, variable: usize) -> Option<Vec<f64>> {
    match equation {
        Equation::Linear(linear) => Some(linear.terms.iter().filter(|t| t.variable == variable).map(|t| t.coefficient).collect()),
        #[allow(unreachable_patterns)]
        _ => None,
    }
}

fn middle(values: Fixed) -> f64 {
    match values {
        Fixed::Between { min: Some(min), max: Some(max) } => f64::midpoint(min, max),
        Fixed::Between { min, max } => min.or(max).unwrap_or(0.0),
        Fixed::TooWide { closest, .. } => closest,
    }
}

fn values_of(available: &Available) -> Result<Vec<f64>, AvailableRefusal> {
    match available {
        Available::List(values) => {
            if values.is_empty() {
                return Err(AvailableRefusal::Empty);
            }
            if values.len() > MAX_CHOICES {
                return Err(AvailableRefusal::TooMany);
            }
            values.iter().position(|v| !v.is_finite()).map_or_else(|| Ok(values.clone()), |i| Err(AvailableRefusal::Value(i)))
        }
        &Available::Steps { from, to, step } => {
            if ![from, to, step].iter().all(|v| v.is_finite()) {
                return Err(AvailableRefusal::Steps);
            }
            if step <= 0.0 {
                return Err(AvailableRefusal::Step);
            }
            if from > to {
                return Err(AvailableRefusal::Crossed);
            }
            // 0.2 to 0.3 by 0.05 is 1.9999999999999996 steps in doubles, and 2 on paper.
            let steps = (to - from) / step + 1e-9;
            if steps.is_nan() || steps >= MAX_CHOICES as f64 {
                return Err(AvailableRefusal::TooMany);
            }
            Ok((0..=steps as usize).map(|i| (from + i as f64 * step).min(to)).collect())
        }
    }
}

fn choices(
    variables: &[Variable],
    dimension: &ClosingDimension,
    requirement: Requirement,
    variable: usize,
    values: Vec<f64>,
) -> Result<Vec<Choice>, ClosingRefusal> {
    let mut variables = variables.to_vec();
    values
        .into_iter()
        .map(|value| {
            if let Some(v) = variables.get_mut(variable) {
                v.nominal = value;
            }
            let closing = dimension.equation.closing(&variables)?;
            let misses_by = requirement.violations(&closing).iter().map(|v| v.by).reduce(f64::max);
            Ok(Choice { value, range: closing.range, misses_by })
        })
        .collect()
}

fn best_choice(choices: &[Choice], best: f64) -> Option<usize> {
    let some_work = choices.iter().any(|c| c.misses_by.is_none());
    let to_take = choices.iter().enumerate().filter(|(_, c)| !some_work || c.misses_by.is_none());
    to_take.min_by(|(_, a), (_, b)| (a.value - best).abs().total_cmp(&(b.value - best).abs())).map(|(i, _)| i)
}

#[cfg(test)]
mod tests;
