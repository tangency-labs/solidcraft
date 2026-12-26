//! Solves a study for one of its variables: what it must be, how far it must adjust or how much
//! tolerance it may have, so that a closing dimension keeps to its requirement in the worst case.
//!
//! [`solve`] changes no study. The maths is [`cad_geom::linear_solve`]'s. Whether a choice works is
//! decided by the same check as [`super::evaluate`], so the two never disagree.

use cad_geom::linear_range::{self, linear_range};
use cad_geom::linear_solve::{self, Band, Bounds, Rest, Window};
use thiserror::Error;

use super::{
    ClosingDimension, ClosingRefusal, Equation, EquationKind, Limits, Range, Requirement, Study, StudyRefusal, Variable, measure, row, shown,
};

/// Most values a variable may be chosen from.
pub const MAX_CHOICES: usize = 1000;

/// What to find for the variable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Find {
    /// The nominal size that serves every assembly. The variable's own limits count around it, the
    /// nominal size it has in the study does not.
    Setting,
    /// The way it must adjust when it is set anew in each assembly. Its own limits are how exactly
    /// it can be set, and its nominal size in the study does not count.
    Travel,
    /// The tolerance that is left for it, and the nominal size that uses it best. Neither its limits
    /// nor its nominal size in the study count.
    Tolerance,
}

/// The sizes a variable can be given. A plain evaluation takes no notice of it.
#[derive(Debug, Clone, PartialEq)]
pub enum Adjust {
    /// These sizes only.
    Choices(Vec<f64>),
    /// Any size between two ends or, with a step, `from`, `from + step` and so on.
    Travel { from: f64, to: f64, step: Option<f64> },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Solution {
    Setting(Setting),
    Travel(Travel),
    Tolerance(Tolerance),
}

impl Solution {
    /// Whether its differences are numbers: two finite ones can be further apart than a double holds.
    fn is_finite(&self) -> bool {
        let (numbers, choices): ([Option<f64>; 5], &[Choice]) = match self {
            Self::Setting(s) => {
                let (low, high) = s.missing.unzip();
                ([Some(s.short_by), low, high, s.best, s.closest], &s.choices)
            }
            Self::Travel(t) => {
                let m = t.missing;
                ([Some(t.short_by), m.map(|m| m.low), m.map(|m| m.high), m.map(|m| m.between), None], &[])
            }
            Self::Tolerance(t) => ([Some(t.short_by), t.band.map(|b| b.width), None, None, None], &[]),
        };
        numbers.into_iter().chain(choices.iter().map(|c| c.misses_by)).flatten().all(f64::is_finite)
    }
}

/// The sizes that serve every assembly.
#[derive(Debug, Clone, PartialEq)]
pub struct Setting {
    /// The lowest and the highest size that does, available or not. `None` when none does.
    pub values: Option<(Option<f64>, Option<f64>)>,
    /// How much wider the worst case is than the requirement allows, 0 when it is not.
    pub short_by: f64,
    /// The size with which both limits of the requirement are passed equally far, when none serves.
    pub closest: Option<f64>,
    /// What a travel lacks at its low and its high end. `None` without one.
    pub missing: Option<(f64, f64)>,
    /// One entry a size that can be chosen, in the order given.
    pub choices: Vec<Choice>,
    /// The size to take. Of single sizes the one that works and is nearest to the middle of `values`,
    /// of a travel the middle of what it shares with `values`.
    pub best: Option<f64>,
}

/// One size that can be chosen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Choice {
    pub size: f64,
    /// The closing dimension's worst case with it.
    pub range: Range,
    /// How far that passes the requirement, on its worse side. `None` when it keeps to it.
    pub misses_by: Option<f64>,
}

/// How far the variable must adjust.
#[derive(Debug, Clone, PartialEq)]
pub struct Travel {
    /// How much wider the setting error alone is than the requirement allows, 0 when it is not.
    /// Above 0 no travel serves.
    pub short_by: f64,
    /// The sizes one of which serves every assembly, so that nothing has to adjust.
    pub one_setting: Option<(Option<f64>, Option<f64>)>,
    /// The shortest way that serves when one size does not: from the lower to the higher end.
    pub way: Option<(f64, f64)>,
    /// What the available sizes lack. `None` when any size is available.
    pub missing: Option<Missing>,
    /// Each size that can be chosen, in the order given, and whether it serves some assembly.
    pub choices: Vec<(f64, bool)>,
}

/// What the available sizes lack to serve every assembly, 0 for nothing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Missing {
    pub low: f64,
    pub high: f64,
    /// Of the assembly between two sizes that neither serves: how far the nearer one is off.
    pub between: f64,
}

/// The tolerance left for the variable.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tolerance {
    /// The lowest and the highest actual size the variable may have. `None` when there is none.
    pub sizes: Option<(Option<f64>, Option<f64>)>,
    /// The same with both ends closed: the nominal size that uses them best and the ± tolerance it
    /// leaves. `None` when there is none or nothing limits it on one side.
    pub band: Option<Band>,
    /// How much wider the other variables alone are than the requirement allows, 0 when not.
    pub short_by: f64,
}

/// Why a study is not solved.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum SolveRefusal {
    #[error(transparent)]
    Study(#[from] StudyRefusal),
    #[error("the study has no such variable or measure")]
    NoSuchRow,
    #[error("{dimension}: `requirement` is needed to solve for a variable")]
    NoRequirement { dimension: String },
    #[error("{dimension}: `{variable}` has the factor 0, so no setting can change the result")]
    Independent { variable: String, dimension: String },
    #[error("{dimension}: only a linear equation can be solved")]
    NotLinear { dimension: String },
    #[error("{variable}: `adjust`: {why}")]
    Adjust { variable: String, why: AdjustRefusal },
    #[error("{variable}: the answer overflowed finite double precision")]
    Overflow { variable: String },
}

/// Why the sizes a variable can be given are refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum AdjustRefusal {
    #[error("`choices` must contain at least 1 size")]
    Empty,
    #[error("at most {MAX_CHOICES} sizes can be tried")]
    TooMany,
    #[error("choices[{0}] must be finite")]
    Choice(usize),
    #[error("`from`, `to` and `step` must be finite")]
    NotFinite,
    #[error("`step` must be > 0")]
    Step,
    #[error("`from` must be <= `to`")]
    Backwards,
}

impl Adjust {
    /// The number of steps after the first size. A travel without steps has none.
    fn steps(&self) -> Result<usize, AdjustRefusal> {
        match self {
            Self::Choices(sizes) => match sizes.len() {
                0 => Err(AdjustRefusal::Empty),
                1..=MAX_CHOICES => sizes.iter().position(|s| !s.is_finite()).map_or(Ok(sizes.len() - 1), |i| Err(AdjustRefusal::Choice(i))),
                _ => Err(AdjustRefusal::TooMany),
            },
            &Self::Travel { from, to, step } => {
                if ![from, to, step.unwrap_or(1.0)].iter().all(|v| v.is_finite()) {
                    return Err(AdjustRefusal::NotFinite);
                }
                if from > to {
                    return Err(AdjustRefusal::Backwards);
                }
                let Some(step) = step else { return Ok(0) };
                if step <= 0.0 {
                    return Err(AdjustRefusal::Step);
                }
                // 0.2 to 0.3 by 0.05 is 1.9999999999999996 steps in doubles, and 2 on paper. Each end is
                // off by half an epsilon of itself, more with a unit's factor.
                let rounding = 16.0 * f64::EPSILON * from.abs().max(to.abs()) / step;
                let steps = (to - from) / step + rounding.min(0.5);
                if steps < MAX_CHOICES as f64 { Ok(steps as usize) } else { Err(AdjustRefusal::TooMany) }
            }
        }
    }

    /// Checks the numbers.
    pub fn check(&self) -> Result<(), AdjustRefusal> {
        self.steps().map(|_| ())
    }

    /// The single sizes, in the order given. Empty for a travel without steps.
    fn sizes(&self) -> Result<Vec<f64>, AdjustRefusal> {
        let steps = self.steps()?;
        Ok(match self {
            Self::Choices(sizes) => sizes.clone(),
            &Self::Travel { from, to, step: Some(step) } => (0..=steps).map(|i| (from + i as f64 * step).min(to)).collect(),
            Self::Travel { step: None, .. } => Vec::new(),
        })
    }
}

/// Solves the study's closing dimension `closing` for its variable `variable`, both by index.
/// `adjust` are the sizes that variable can be given; [`Find::Tolerance`] takes no notice of them.
/// The other closing dimensions are checked for form and play no part.
pub fn solve(study: &Study, closing: usize, variable: usize, find: Find, adjust: Option<&Adjust>) -> Result<Solution, SolveRefusal> {
    super::check(study)?;
    let dimension = study.closing_dimensions.get(closing).ok_or(SolveRefusal::NoSuchRow)?;
    let solved = study.variables.get(variable).ok_or(SolveRefusal::NoSuchRow)?;
    let variable_row = || row(variable, &solved.name);
    let dimension_row = || measure(closing, &dimension.name);
    let refused = |why| StudyRefusal::Closing { index: closing, name: dimension.name.clone(), why };
    let overflow = || SolveRefusal::Overflow { variable: variable_row() };

    let requirement = dimension.requirement.ok_or_else(|| SolveRefusal::NoRequirement { dimension: dimension_row() })?;
    let window = Window { min: requirement.min, max: requirement.max };
    let coefficients = coefficients(&dimension.equation, variable).ok_or_else(|| SolveRefusal::NotLinear { dimension: dimension_row() })?;
    let independent = || SolveRefusal::Independent { variable: shown(&solved.name), dimension: dimension_row() };
    if linear_solve::cancels(&coefficients) {
        return Err(independent());
    }
    let whole = dimension.equation.closing(&study.variables).map_err(refused)?;
    let c = whole.influences.iter().find(|i| i.variable == variable).ok_or_else(independent)?.sensitivity;

    // What the requirement asks of the variable's size when it has these limits.
    let bounds = |limits: Limits| -> Result<Bounds, SolveRefusal> {
        let mut variables = study.variables.clone();
        if let Some(v) = variables.get_mut(variable) {
            (v.nominal, v.limits) = (0.0, limits);
        }
        let closing = dimension.equation.closing(&variables).map_err(refused)?;
        let rest = Rest { min: closing.range.min, max: closing.range.max, rounding: closing.rounding };
        linear_solve::bounds(rest, c, window).ok_or_else(overflow)
    };
    let adjust_refused = |why| SolveRefusal::Adjust { variable: variable_row(), why };
    let sizes = adjust.map_or(Ok(Vec::new()), Adjust::sizes).map_err(adjust_refused)?;
    let solution = match find {
        Find::Setting => {
            let choices = choices(&study.variables, dimension, requirement, variable, sizes).map_err(refused)?;
            Solution::Setting(setting(bounds(solved.limits)?, c, choices, adjust))
        }
        Find::Travel => {
            // Of one assembly nothing varies but the setting error, and no other number counts.
            let Limits { lower, upper } = solved.limits;
            let terms: Vec<_> = coefficients.iter().map(|&coefficient| linear_range::Term { input: 0, coefficient }).collect();
            let error = linear_range(0.0, &[linear_range::Input { nominal: 0.0, lower, upper }], &terms).ok_or_else(overflow)?;
            let error = Rest { min: error.min, max: error.max, rounding: error.rounding };
            let one = linear_solve::bounds(error, c, window).ok_or_else(overflow)?;
            // From one assembly to the next only the others vary: the setting error widens what each
            // asks for, but not how far that moves.
            let all = Bounds { slide: bounds(Limits::default())?.slide, ..bounds(solved.limits)? };
            Solution::Travel(travel(all, one, c, &sizes, adjust))
        }
        Find::Tolerance => {
            let bounds = bounds(Limits::default())?;
            Solution::Tolerance(Tolerance { sizes: bounds.one_for_all(), band: bounds.band(), short_by: bounds.short_by() * c.abs() })
        }
    };
    if solution.is_finite() { Ok(solution) } else { Err(overflow()) }
}

/// The variables that decide the answer: how far each moves the closing dimension between its limits,
/// the widest first. The solved one's own limits count except where its tolerance is asked for.
pub fn deciding(study: &Study, closing: usize, variable: usize, find: Find) -> Result<Vec<(usize, f64)>, SolveRefusal> {
    let dimension = study.closing_dimensions.get(closing).ok_or(SolveRefusal::NoSuchRow)?;
    let refused = |why| StudyRefusal::Closing { index: closing, name: dimension.name.clone(), why };
    let influences = dimension.equation.closing(&study.variables).map_err(refused)?.influences;
    let widths = influences.iter().map(|i| (i.variable, i.to_max - i.to_min));
    let mut deciding: Vec<_> = widths.filter(|&(v, width)| width > 0.0 && (v != variable || find != Find::Tolerance)).collect();
    deciding.sort_by(|a, b| b.1.total_cmp(&a.1));
    Ok(deciding)
}

fn setting(bounds: Bounds, c: f64, choices: Vec<Choice>, adjust: Option<&Adjust>) -> Setting {
    let values = bounds.one_for_all();
    let ends = match adjust {
        // The last step need not reach `to`.
        Some(&Adjust::Travel { from, to, .. }) => Some((from, choices.last().map_or(to, |last| last.size))),
        _ => None,
    };
    let missing = ends.filter(|_| values.is_some()).map(|(from, to)| bounds.missing(from, to));
    let middle = bounds.middle();
    let best = if choices.is_empty() {
        // The middle of what both the requirement and the travel leave.
        values.filter(|_| missing.is_none_or(|m| m == (0.0, 0.0))).map(|(min, max)| match ends {
            None => middle,
            Some((from, to)) => {
                let (min, max) = (min.map_or(from, |min| min.max(from)), max.map_or(to, |max| max.min(to)));
                f64::midpoint(min, max)
            }
        })
    } else {
        let works = choices.iter().filter(|c| c.misses_by.is_none()).map(|c| c.size);
        works.min_by(|a, b| (a - middle).abs().total_cmp(&(b - middle).abs()))
    };
    Setting { closest: values.is_none().then_some(middle), values, short_by: bounds.short_by() * c.abs(), missing, choices, best }
}

/// `all` is asked over all assemblies, `one` of a single one.
fn travel(all: Bounds, one: Bounds, c: f64, sizes: &[f64], adjust: Option<&Adjust>) -> Travel {
    let short_by = one.short_by() * c.abs();
    if short_by > 0.0 {
        return Travel { short_by, one_setting: None, way: None, missing: None, choices: sizes.iter().map(|&s| (s, false)).collect() };
    }
    let one_setting = all.one_for_all();
    let way = if one_setting.is_none() { all.max.zip(all.min) } else { None };
    let mut ascending = sizes.to_vec();
    ascending.sort_by(f64::total_cmp);
    let ends = match adjust {
        Some(&Adjust::Travel { from, to, step: None }) => Some((from, to)),
        _ => ascending.first().copied().zip(ascending.last().copied()),
    };
    let room = one.min.zip(one.max).map_or(0.0, |(min, max)| (max - min).max(0.0));
    let missing = ends.map(|(from, to)| {
        let (low, high) = all.missing(from, to);
        // With one limit a single size serves all, so there is nothing between two of them.
        let between = if all.max.is_some() { all.missing_between(&ascending, room) } else { 0.0 };
        Missing { low, high, between }
    });
    Travel { short_by, one_setting, way, missing, choices: sizes.iter().map(|&s| (s, all.serves_some(s))).collect() }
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

fn choices(
    variables: &[Variable],
    dimension: &ClosingDimension,
    requirement: Requirement,
    variable: usize,
    sizes: Vec<f64>,
) -> Result<Vec<Choice>, ClosingRefusal> {
    let mut variables = variables.to_vec();
    sizes
        .into_iter()
        .map(|size| {
            if let Some(v) = variables.get_mut(variable) {
                v.nominal = size;
            }
            let closing = dimension.equation.closing(&variables)?;
            let misses_by = requirement.violations(&closing).iter().map(|v| v.by).reduce(f64::max);
            Ok(Choice { size, range: closing.range, misses_by })
        })
        .collect()
}

#[cfg(test)]
mod tests;
