//! A study at other temperatures than the one its dimensions are given at (#36599).
//!
//! Each variable has a typed coefficient of expansion or says that it does not grow
//! ([`Expansion`]). A [`TemperatureCase`] gives the reference temperature, a shared temperature and
//! temperatures for single variables, each fixed or a range. The variables of one entry warm
//! together, and so do all variables without an entry. Two entries vary on their own.
//!
//! [`evaluate_at`] scales each dimension and its limits by `1 + expansion x (T - reference)`, finds
//! the temperatures at which each closing dimension is lowest and highest, checks the requirement
//! there and gives the temperatures at which a limit is reached. The maths is
//! [`cad_geom::thermal_range`]'s, which proves that no temperature between is worse.

use std::collections::BTreeMap;

use cad_geom::linear_range::{self, Input};
use cad_geom::thermal_range::{Span, ThermalEnd, ThermalInput, ThermalLengths, growth};
use thiserror::Error;

use super::{
    Check, Closing, ClosingDimension, ClosingRefusal, ClosingResult, Equation, EquationKind, Limit, Limits, Linear, MAX_VARIABLES, Requirement,
    Study, StudyRefusal, Variable, Violation, row, shown,
};

/// The temperature drawings give sizes at, in °C, unless they say otherwise.
pub const DEFAULT_REFERENCE: f64 = 20.0;
/// The lowest temperature accepted, in °C: absolute zero.
pub const MIN_TEMPERATURE: f64 = -273.15;
/// The highest temperature accepted, in °C.
pub const MAX_TEMPERATURE: f64 = 2000.0;
/// The largest coefficient of expansion accepted, with either sign, per kelvin. Solids stay far
/// below it, so it also catches a value typed in µm/(m·K).
pub const MAX_EXPANSION: f64 = 1e-3;
/// Most entries of [`TemperatureCase::others`].
pub const MAX_OTHER_TEMPERATURES: usize = MAX_VARIABLES;
/// A temperature read from °F or K and turned into °C is this close to the one typed in: three
/// roundings of numbers below 4096 are off by at most 3 x 2^-42 = 7e-13.
const TEMPERATURE_ERROR: f64 = 1e-12;

/// How a variable grows with temperature.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Expansion {
    /// By its author's decision it does not grow.
    None,
    /// By this linear coefficient, per kelvin.
    PerKelvin(f64),
}

impl Expansion {
    fn per_kelvin(self) -> f64 {
        match self {
            Self::None => 0.0,
            Self::PerKelvin(value) => value,
        }
    }
}

/// What a temperature is given in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TemperatureUnit {
    Celsius,
    Fahrenheit,
    Kelvin,
}

impl TemperatureUnit {
    #[must_use]
    pub fn to_celsius(self, value: f64) -> f64 {
        match self {
            Self::Celsius => value,
            Self::Fahrenheit => (value - 32.0) / 1.8,
            Self::Kelvin => value - 273.15,
        }
    }
}

/// A temperature in °C, or a range of them. A fixed one has `min` equal to `max`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Temperatures {
    pub min: f64,
    pub max: f64,
}

impl Temperatures {
    #[must_use]
    pub fn fixed(at: f64) -> Self {
        Self { min: at, max: at }
    }
}

/// Variables with a temperature other than the shared one.
#[derive(Debug, Clone, PartialEq)]
pub struct OtherTemperature {
    /// Their indices in the study. They warm together, as dimensions of one part do.
    pub variables: Vec<usize>,
    pub temperatures: Temperatures,
}

/// The temperatures a study is evaluated at.
#[derive(Debug, Clone, PartialEq)]
pub struct TemperatureCase {
    /// The temperature the study's dimensions are given at.
    pub reference: f64,
    /// What every variable has that `others` does not name.
    pub shared: Temperatures,
    pub others: Vec<OtherTemperature>,
}

/// Why a study cannot be evaluated at the case's temperatures.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum TemperatureRefusal {
    #[error(transparent)]
    Study(#[from] StudyRefusal),
    #[error("`reference_temperature`: {0}")]
    Reference(TemperaturesRefusal),
    #[error("`temperature`: {0}")]
    Shared(TemperaturesRefusal),
    #[error("`other_temperatures` accepts at most {MAX_OTHER_TEMPERATURES} items")]
    TooManyOthers,
    #[error("{}: {why}", entry(*.index))]
    Other { index: usize, why: OtherRefusal },
    #[error("{}: {why}", row(*.index, .name))]
    Variable { index: usize, name: String, why: ExpansionRefusal },
}

/// Why a temperature is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum TemperaturesRefusal {
    #[error("a temperature must be between {MIN_TEMPERATURE} °C (absolute zero) and {MAX_TEMPERATURE} °C")]
    OutOfBounds,
    #[error("`from` must be <= `to`")]
    Backwards,
}

/// Why an entry of [`TemperatureCase::others`] is refused.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum OtherRefusal {
    #[error("`variables` must name at least 1 variable")]
    NoVariables,
    #[error("the study has no such variable")]
    NoSuchVariable,
    #[error("entry {} already gives a temperature for `{}`", .first + 1, shown(.name))]
    Repeated { first: usize, name: String },
    #[error(transparent)]
    Temperatures(TemperaturesRefusal),
}

/// Why a variable cannot be evaluated at another temperature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ExpansionRefusal {
    #[error("no expansion data. Enter a value or set it to `none`")]
    Missing,
    #[error("`per_k` must be between -{MAX_EXPANSION} and {MAX_EXPANSION} per kelvin (12 µm/(m·K) is 0.000012)")]
    OutOfBounds,
    #[error("at the case's temperatures this `per_k` would shrink the dimension to nothing")]
    Vanishes,
}

/// An entry of [`TemperatureCase::others`] as messages name it, counted from 1.
#[must_use]
pub fn entry(index: usize) -> String {
    format!("`other_temperatures`, entry {}", index.saturating_add(1))
}

/// Which variables warm together: those with the shared temperature, or those of one entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Shared,
    /// The index into [`TemperatureCase::others`].
    Other(usize),
}

/// A variable's temperatures and its nominal size there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VariableAt {
    pub group: Group,
    pub temperatures: Temperatures,
    /// Its nominal size at the lowest temperature.
    pub nominal_at_min: f64,
    /// Its nominal size at the highest temperature.
    pub nominal_at_max: f64,
}

/// The lowest or the highest value of a closing dimension over all temperatures and tolerances.
#[derive(Debug, Clone, PartialEq)]
pub struct Extreme {
    pub value: f64,
    /// The value there with every variable at its nominal size.
    pub nominal: f64,
    /// The temperatures at which it occurs, one entry a group the equation names.
    pub temperatures: Vec<(Group, f64)>,
    /// How far each variable's growth from the reference temperature moves `nominal`, by the
    /// variable's index, in the equation's order.
    pub growth: Vec<(usize, f64)>,
    /// The study's variables at these temperatures.
    pub variables: Vec<Variable>,
    /// How the value stands to the requirement's limit on this side, if it has one.
    pub check: Option<Check>,
    /// The violated limit with the variables behind it.
    pub violation: Option<Violation>,
}

/// The temperature at which a closing dimension reaches a limit of its requirement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Crossing {
    pub limit: Limit,
    pub required: f64,
    /// Whether the nominal value reaches it, or the worst case.
    pub nominal: bool,
    /// Whose temperature. The other groups stay where they are at this side's [`Extreme`].
    pub group: Group,
    pub temperature: f64,
    /// Whether the limit is violated above this temperature, or below it.
    pub violated_above: bool,
}

/// A closing dimension at the case's temperatures.
#[derive(Debug, Clone, PartialEq)]
pub struct ClosingAt {
    /// At the reference temperature.
    pub reference: ClosingResult,
    pub min: Extreme,
    pub max: Extreme,
    /// The lower limit's first, and of each limit the worst case's before the nominal value's.
    /// Empty when a variable of the equation has no expansion data.
    pub crossings: Vec<Crossing>,
}

/// A study at a case's temperatures.
#[derive(Debug, Clone, PartialEq)]
pub struct StudyAt {
    pub variables: Vec<VariableAt>,
    pub closing_dimensions: Vec<ClosingAt>,
}

/// Checks a study and a case and evaluates every closing dimension at the case's temperatures.
pub fn evaluate_at(study: &Study, case: &TemperatureCase) -> Result<StudyAt, TemperatureRefusal> {
    let reference = super::evaluate(study)?;
    let (lengths, variables) = lengths(study, case)?;
    let closing_dimensions = study
        .closing_dimensions
        .iter()
        .zip(reference)
        .enumerate()
        .map(|(index, (dimension, reference))| {
            closing_at(study, &lengths, dimension, reference).map_err(|why| StudyRefusal::Closing { index, name: dimension.name.clone(), why }.into())
        })
        .collect::<Result<_, TemperatureRefusal>>()?;
    Ok(StudyAt { variables, closing_dimensions })
}

fn in_bounds(temperature: f64) -> bool {
    (MIN_TEMPERATURE..=MAX_TEMPERATURE).contains(&temperature)
}

fn check(temperatures: Temperatures) -> Result<(), TemperaturesRefusal> {
    let Temperatures { min, max } = temperatures;
    if !in_bounds(min) || !in_bounds(max) {
        return Err(TemperaturesRefusal::OutOfBounds);
    }
    if min > max { Err(TemperaturesRefusal::Backwards) } else { Ok(()) }
}

/// The group's place in [`ThermalLengths::groups`]: the shared temperature first.
fn place(group: Group) -> usize {
    match group {
        Group::Shared => 0,
        Group::Other(index) => index + 1,
    }
}

/// Which entry of `others` each variable has, by the variable's index.
fn entries(study: &Study, others: &[OtherTemperature]) -> Result<BTreeMap<usize, usize>, TemperatureRefusal> {
    if others.len() > MAX_OTHER_TEMPERATURES {
        return Err(TemperatureRefusal::TooManyOthers);
    }
    let mut found = BTreeMap::new();
    for (index, other) in others.iter().enumerate() {
        let refused = |why| TemperatureRefusal::Other { index, why };
        check(other.temperatures).map_err(|why| refused(OtherRefusal::Temperatures(why)))?;
        if other.variables.is_empty() {
            return Err(refused(OtherRefusal::NoVariables));
        }
        for &variable in &other.variables {
            let name = &study.variables.get(variable).ok_or_else(|| refused(OtherRefusal::NoSuchVariable))?.name;
            if let Some(first) = found.insert(variable, index) {
                return Err(refused(OtherRefusal::Repeated { first, name: name.clone() }));
            }
        }
    }
    Ok(found)
}

/// Checks the case and joins it with the study's variables.
fn lengths(study: &Study, case: &TemperatureCase) -> Result<(ThermalLengths, Vec<VariableAt>), TemperatureRefusal> {
    check(Temperatures::fixed(case.reference)).map_err(TemperatureRefusal::Reference)?;
    check(case.shared).map_err(TemperatureRefusal::Shared)?;
    let entries = entries(study, &case.others)?;
    let at_reference = Temperatures::fixed(case.reference);
    // Without data nothing is known of a case that differs from the reference temperature.
    let differs =
        case.others.iter().any(|o| o.temperatures != at_reference) || (case.shared != at_reference && entries.len() < study.variables.len());

    let mut inputs = Vec::with_capacity(study.variables.len());
    let mut variables = Vec::with_capacity(study.variables.len());
    for (index, variable) in study.variables.iter().enumerate() {
        let refused = |why| TemperatureRefusal::Variable { index, name: variable.name.clone(), why };
        let group = entries.get(&index).map_or(Group::Shared, |&entry| Group::Other(entry));
        let temperatures = match group {
            Group::Shared => case.shared,
            Group::Other(entry) => case.others.get(entry).map_or(case.shared, |o| o.temperatures),
        };
        if differs && variable.expansion.is_none() {
            return Err(refused(ExpansionRefusal::Missing));
        }
        let expansion = variable.expansion.map_or(0.0, Expansion::per_kelvin);
        if !(-MAX_EXPANSION..=MAX_EXPANSION).contains(&expansion) {
            return Err(refused(ExpansionRefusal::OutOfBounds));
        }
        let nominal =
            |at| growth(expansion, case.reference, at).map(|factor| variable.nominal * factor).ok_or_else(|| refused(ExpansionRefusal::Vanishes));
        variables.push(VariableAt { group, temperatures, nominal_at_min: nominal(temperatures.min)?, nominal_at_max: nominal(temperatures.max)? });
        let Limits { lower, upper } = variable.limits;
        inputs.push(ThermalInput { length: Input { nominal: variable.nominal, lower, upper }, expansion, group: place(group) });
    }
    let groups = std::iter::once(case.shared).chain(case.others.iter().map(|o| o.temperatures));
    let groups = groups.map(|t| Span { min: t.min, max: t.max }).collect();
    Ok((ThermalLengths { inputs, reference: case.reference, groups, temperature_error: TEMPERATURE_ERROR }, variables))
}

/// The sum behind an equation. The search for the worst temperatures relies on it: along other
/// equations the closing dimension is no straight line in a temperature. A further kind must say
/// here what holds for it.
fn linear(equation: &Equation) -> &Linear {
    match equation {
        Equation::Linear(linear) => linear,
    }
}

fn closing_at(study: &Study, lengths: &ThermalLengths, dimension: &ClosingDimension, reference: ClosingResult) -> Result<ClosingAt, ClosingRefusal> {
    let Linear { terms, constant } = linear(&dimension.equation);
    let terms: Vec<linear_range::Term> = terms.iter().map(|t| linear_range::Term { input: t.variable, coefficient: t.coefficient }).collect();
    let range = lengths.range(*constant, &terms).ok_or(ClosingRefusal::Overflow)?;
    let influences = &reference.closing.influences;
    // The groups the equation names.
    let mut groups: Vec<Group> = influences
        .iter()
        .filter_map(|i| lengths.inputs.get(i.variable))
        .map(|input| input.group.checked_sub(1).map_or(Group::Shared, Group::Other))
        .collect();
    groups.sort_unstable();
    groups.dedup();
    let known = influences.iter().all(|i| study.variables.get(i.variable).is_some_and(|v| v.expansion.is_some()));

    let mut crossings = Vec::new();
    let mut side = |limit: Limit, end: &ThermalEnd| -> Result<Extreme, ClosingRefusal> {
        let mut variables = study.variables.clone();
        for (variable, length) in variables.iter_mut().zip(&end.lengths) {
            variable.nominal = length.nominal;
            variable.limits = Limits { lower: length.lower, upper: length.upper };
        }
        let closing = Closing { rounding: end.sum.rounding, ..dimension.equation.closing(&variables)? };
        let asked = dimension.requirement.unwrap_or_default();
        let (value, required, only) = match limit {
            Limit::Lower => (closing.range.min, asked.min, Requirement { min: asked.min, max: None }),
            Limit::Upper => (closing.range.max, asked.max, Requirement { min: None, max: asked.max }),
        };
        if let Some(required) = required.filter(|_| known) {
            for (nominal, value, slopes) in [(false, value, &end.slopes), (true, closing.nominal, &end.nominal_slopes)] {
                crossings.extend(groups.iter().filter_map(|&group| {
                    let slope = slopes.get(place(group)).copied().flatten()?;
                    let temperature = lengths.crossing(end, (value, slope), place(group), required).filter(|&t| in_bounds(t))?;
                    let violated_above = (slope > 0.0) == (limit == Limit::Upper);
                    Some(Crossing { limit, required, nominal, group, temperature, violated_above })
                }));
            }
        }
        let growth = influences
            .iter()
            .filter_map(|i| {
                Some((i.variable, i.sensitivity * (end.lengths.get(i.variable)?.nominal - study.variables.get(i.variable)?.nominal) + 0.0))
            })
            .collect();
        Ok(Extreme {
            value,
            nominal: closing.nominal,
            temperatures: groups.iter().filter_map(|&g| Some((g, *end.temperatures.get(place(g))?))).collect(),
            growth,
            variables,
            check: only.checks(&closing).pop(),
            violation: only.violations(&closing).pop(),
        })
    };
    let min = side(Limit::Lower, &range.low)?;
    let max = side(Limit::Upper, &range.high)?;
    Ok(ClosingAt { reference, min, max, crossings })
}

#[cfg(test)]
mod tests;
