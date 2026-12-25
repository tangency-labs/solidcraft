//! A study at other temperatures than the one its dimensions are given at (#36599).
//!
//! Each variable has a typed coefficient of expansion and may name the part it belongs to
//! ([`Thermal`]). A [`TemperatureCase`] gives the reference temperature, a shared temperature and
//! temperatures of single parts, each fixed or a range. Parts without a temperature of their own
//! share one: a shared range warms them together. A part with its own range varies on its own.
//!
//! [`evaluate_at`] scales each dimension and its limits by `1 + expansion x (T - reference)`, finds
//! the temperatures at which each closing dimension is lowest and highest, checks the requirement
//! there and gives the temperatures at which a limit is reached. The maths is
//! [`cad_geom::thermal_range`]'s.

use std::collections::BTreeMap;

use cad_geom::linear_range::{self, Input};
use cad_geom::thermal_range::{Span, ThermalEnd, ThermalInput, ThermalLengths, growth};
use thiserror::Error;

use super::refusal::name_refusal;
use super::{
    Closing, ClosingDimension, ClosingRefusal, ClosingResult, Equation, EquationKind, Limit, Limits, Linear, MAX_NAME, Requirement, Study,
    StudyRefusal, Variable, Violation, row,
};

/// The temperature drawings give sizes at, in °C, unless they say otherwise.
pub const DEFAULT_REFERENCE: f64 = 20.0;
/// The lowest temperature accepted, in °C: absolute zero.
pub const MIN_TEMPERATURE: f64 = -273.15;
/// The highest temperature accepted, in °C.
pub const MAX_TEMPERATURE: f64 = 2000.0;
/// The largest coefficient of expansion accepted, with either sign, in µm/(m·K).
pub const MAX_EXPANSION: f64 = 1000.0;
/// Most parts with a temperature of their own.
pub const MAX_PART_TEMPERATURES: usize = 256;

/// What a variable needs to be evaluated at another temperature.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Thermal {
    /// The part the dimension belongs to. Without one it has the shared temperature.
    pub part: Option<String>,
    /// Linear coefficient of expansion in µm/(m·K), which is 1e-6/K.
    pub expansion: Option<f64>,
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

/// A part with a temperature of its own.
#[derive(Debug, Clone, PartialEq)]
pub struct PartTemperature {
    pub part: String,
    pub temperatures: Temperatures,
}

/// The temperatures a study is evaluated at.
#[derive(Debug, Clone, PartialEq)]
pub struct TemperatureCase {
    /// The temperature the study's dimensions are given at.
    pub reference: f64,
    /// What every variable has whose part is not in `parts`.
    pub shared: Temperatures,
    pub parts: Vec<PartTemperature>,
}

/// Why a study cannot be evaluated at the case's temperatures.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum TemperatureRefusal {
    #[error(transparent)]
    Study(#[from] StudyRefusal),
    #[error("`reference_temperature` must be between {MIN_TEMPERATURE} and {MAX_TEMPERATURE} °C")]
    Reference,
    #[error("`temperature`: {0}")]
    Shared(TemperaturesRefusal),
    #[error("`part_temperatures` accepts at most {MAX_PART_TEMPERATURES} items")]
    TooManyParts,
    #[error("{}: {why}", row("part_temperatures", *.index, .part))]
    Part { index: usize, part: String, why: PartRefusal },
    #[error("{}: {why}", row("variables", *.index, .name))]
    Variable { index: usize, name: String, why: ThermalRefusal },
}

/// Why a temperature is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum TemperaturesRefusal {
    #[error("a temperature must be between {MIN_TEMPERATURE} and {MAX_TEMPERATURE} °C")]
    OutOfBounds,
    #[error("`min` must be <= `max`")]
    Crossed,
}

/// Why a part's temperature is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum PartRefusal {
    #[error("`part` must have 1 to {MAX_NAME} characters")]
    Name,
    #[error("part_temperatures[{first}] gives the same part")]
    Repeated { first: usize },
    #[error("no variable belongs to this part")]
    Unknown,
    #[error(transparent)]
    Temperatures(TemperaturesRefusal),
}

/// Why a variable cannot be evaluated at another temperature.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ThermalRefusal {
    #[error("`part` must have 1 to {MAX_NAME} characters")]
    Part,
    #[error("`expansion` is missing: give its coefficient of expansion in µm/(m·K)")]
    NoExpansion,
    #[error("`expansion` must be between -{MAX_EXPANSION} and {MAX_EXPANSION} µm/(m·K)")]
    Expansion,
    #[error("at the case's temperatures this `expansion` would shrink the dimension to nothing")]
    Vanishes,
}

/// Which variables warm together: those that share the case's temperature, or one of its parts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Shared,
    /// The index into [`TemperatureCase::parts`].
    Part(usize),
}

/// A variable's temperatures and its nominal size there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VariableAt {
    pub group: Group,
    pub temperatures: Temperatures,
    /// Its coefficient of expansion in µm/(m·K).
    pub expansion: f64,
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
    /// The study's variables at these temperatures.
    pub variables: Vec<Variable>,
    /// The requirement's limit on this side, when the value passes it.
    pub violation: Option<Violation>,
}

/// The temperature at which the worst case reaches a limit of the requirement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Crossing {
    pub limit: Limit,
    pub required: f64,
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
    /// The lower limit's first.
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
    if min > max { Err(TemperaturesRefusal::Crossed) } else { Ok(()) }
}

/// The group's place in [`ThermalLengths::groups`]: the shared temperature first.
fn place(group: Group) -> usize {
    match group {
        Group::Shared => 0,
        Group::Part(part) => part + 1,
    }
}

/// Checks the case and joins it with the study's variables.
fn lengths(study: &Study, case: &TemperatureCase) -> Result<(ThermalLengths, Vec<VariableAt>), TemperatureRefusal> {
    if !in_bounds(case.reference) {
        return Err(TemperatureRefusal::Reference);
    }
    check(case.shared).map_err(TemperatureRefusal::Shared)?;
    if case.parts.len() > MAX_PART_TEMPERATURES {
        return Err(TemperatureRefusal::TooManyParts);
    }
    // Each part with its row, and whether a variable belongs to it.
    let mut parts: BTreeMap<&str, (usize, bool)> = BTreeMap::new();
    let refused = |index: usize, why| {
        let part = case.parts.get(index).map(|p| p.part.clone()).unwrap_or_default();
        TemperatureRefusal::Part { index, part, why }
    };
    for (index, part) in case.parts.iter().enumerate() {
        if name_refusal(&part.part).is_some() {
            return Err(refused(index, PartRefusal::Name));
        }
        check(part.temperatures).map_err(|why| refused(index, PartRefusal::Temperatures(why)))?;
        if let Some((first, _)) = parts.insert(&part.part, (index, false)) {
            return Err(refused(index, PartRefusal::Repeated { first }));
        }
    }

    let mut inputs = Vec::with_capacity(study.variables.len());
    let mut variables = Vec::with_capacity(study.variables.len());
    for (index, variable) in study.variables.iter().enumerate() {
        let refused = |why| TemperatureRefusal::Variable { index, name: variable.name.clone(), why };
        let mut group = Group::Shared;
        let mut temperatures = case.shared;
        if let Some(part) = &variable.thermal.part {
            if name_refusal(part).is_some() {
                return Err(refused(ThermalRefusal::Part));
            }
            if let Some((at, used)) = parts.get_mut(part.as_str()) {
                *used = true;
                group = Group::Part(*at);
                temperatures = case.parts.get(*at).map_or(temperatures, |p| p.temperatures);
            }
        }
        let expansion = variable.thermal.expansion.ok_or_else(|| refused(ThermalRefusal::NoExpansion))?;
        if !(-MAX_EXPANSION..=MAX_EXPANSION).contains(&expansion) {
            return Err(refused(ThermalRefusal::Expansion));
        }
        let per_kelvin = expansion / 1e6;
        let nominal =
            |at| growth(per_kelvin, case.reference, at).map(|factor| variable.nominal * factor).ok_or_else(|| refused(ThermalRefusal::Vanishes));
        variables.push(VariableAt {
            group,
            temperatures,
            expansion,
            nominal_at_min: nominal(temperatures.min)?,
            nominal_at_max: nominal(temperatures.max)?,
        });
        let Limits { lower, upper } = variable.limits;
        inputs.push(ThermalInput { length: Input { nominal: variable.nominal, lower, upper }, expansion: per_kelvin, group: place(group) });
    }
    if let Some(&(index, _)) = parts.values().filter(|(_, used)| !used).min() {
        return Err(refused(index, PartRefusal::Unknown));
    }
    let groups = std::iter::once(case.shared).chain(case.parts.iter().map(|p| p.temperatures));
    let groups = groups.map(|t| Span { min: t.min, max: t.max }).collect();
    Ok((ThermalLengths { inputs, reference: case.reference, groups }, variables))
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
    let terms: Vec<linear_range::Term> =
        linear(&dimension.equation).terms.iter().map(|t| linear_range::Term { input: t.variable, coefficient: t.coefficient }).collect();
    let range = lengths.range(&terms).ok_or(ClosingRefusal::Overflow)?;
    // The groups the equation names.
    let mut groups: Vec<Group> = reference
        .closing
        .influences
        .iter()
        .filter_map(|i| lengths.inputs.get(i.variable))
        .map(|input| input.group.checked_sub(1).map_or(Group::Shared, Group::Part))
        .collect();
    groups.sort_unstable();
    groups.dedup();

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
        if let Some(required) = required {
            crossings.extend(groups.iter().filter_map(|&group| {
                let temperature = lengths.crossing(end, value, place(group), required).filter(|&t| in_bounds(t))?;
                let rises = end.slopes.get(place(group)).copied().flatten()? > 0.0;
                Some(Crossing { limit, required, group, temperature, violated_above: rises == (limit == Limit::Upper) })
            }));
        }
        Ok(Extreme {
            value,
            nominal: closing.nominal,
            temperatures: groups.iter().filter_map(|&g| Some((g, *end.temperatures.get(place(g))?))).collect(),
            variables,
            violation: only.violations(&closing).pop(),
        })
    };
    let min = side(Limit::Lower, &range.low)?;
    let max = side(Limit::Upper, &range.high)?;
    Ok(ClosingAt { reference, min, max, crossings })
}

#[cfg(test)]
mod tests;
