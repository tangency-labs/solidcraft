//! Tolerance studies (`tolerance.study.evaluate`, #36586): the nominal value and the worst case of
//! measures (closing dimensions), checked against both limits of their requirements.
//!
//! Reads the definition, evaluates its expressions and writes the reply. The calculation and the
//! check are [`solidcraft_feature_tolerance::study`]'s, which knows variables by their place; ids
//! stay here. A further kind of equation is a field of `StudyEquationInput` and a case of
//! [`equation`].

use std::collections::BTreeMap;

use serde_json::Value;
use solidcraft_doc::DocError;
use solidcraft_doc::expr::{self, Kind, Value as ParameterValue};
use solidcraft_feature_tolerance::study::{
    self, Amount, Axis, Cause, Chain, Check, ClosingDimension, ClosingRefusal, ClosingResult, Equation, Limit, Limits, Linear,
    MAX_CLOSING_DIMENSIONS, MAX_NAME, MAX_VARIABLES, Place, Plane, Read, Requirement, Status, Step, Study, StudyRefusal, Term, Unit, Variable,
    Violation,
    equation::{MAX_STEPS, MAX_TERMS},
};

use super::CommandSpec;
use crate::params::bad;
use crate::schema::tolerance_study::{
    StudyAmountInput, StudyAxis, StudyCause, StudyChainInput, StudyContribution, StudyDefinition, StudyEquationInput, StudyLimit, StudyLimitPair,
    StudyLimitsInput, StudyLinearEstimate, StudyMeasureInput, StudyMeasureReport, StudyNominalInput, StudyPlace, StudyPlane, StudyRange,
    StudyReadInput, StudySides, StudyStatus, StudyStepInput, StudyTarget, StudyUnit, StudyVariableInput, StudyViolation, ToleranceStudyParams,
    ToleranceStudyReply,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CMD: &str = "tolerance.study.evaluate";
/// Longest expression, as every other command takes them.
const MAX_EXPRESSION: usize = 4096;

const CONTRACT: TypedContract<ToleranceStudyParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(
    CMD,
    "Evaluate Tolerance Study",
    crate::checked!("tolerance.study.evaluate", evaluate),
)
.icon("measure")
.noundo()
.read_only()
.contract(&CONTRACT)
.output(output_schema_for::<ToleranceStudyReply>)
.params(
    "definition: {name?, variables: [{id, name?, nominal: {expression: \"30 mm\"|parameter|formula}, limits: {deviations: {lower, upper}}|{sizes: {lower, upper}}|\"exact\"}] (1..=256), measures: [{id, name?, equation: {linear: [{variable: id, factor}] (1..=256), constant?: length} | {chain: {plane?: xy|yz|zx (refuses a step out of it), steps: [{move: {x?, y?, z?: amount}} | {turn: {about: x|y|z, by: amount}}] (1..=256, each seen from where the ones before led; amount: \"100 mm\"|\"90 deg\"|{variable: id, factor? (default 1)}), read: distance|{along: [x,y,z]}}}, requirement?: {lower?, upper?, target?}, reading?: diametral|radial}] (1..=64)}. Lengths are expressions with a unit; an angle such as \"90 deg\" is for the turns of a chain. A positive factor opens the gap. Reaching a limit meets it. A chain's worst_case is guaranteed; a limit between it and `found` is undecided and not met. Refusals name the row or measure. \
     → name?, satisfied, measures: [{id, name, reading?, nominal, worst_case: {lower, upper}, found?: {lower, upper}, linear_estimate?: {constant, lower, upper}, required: {lower?, upper?}, margins: {lower?, upper?}, target?: {value, distance}, status: met|at_limit|violated|undecided|open, violations: [{limit: lower|upper, required, actual, by, nominal_outside, causes: [{variable, name, at: lower|upper|inside, size, shift}]}], undecided?: [lower|upper], contributions: [{variable, name, unit: mm|deg, factor? (per mm or radian), nominal, size_at_lower, size_at_upper, to_lower, to_upper}]}], in mm and degrees",
)];

fn refused(why: StudyRefusal) -> EngineError {
    bad(CMD, why.to_string())
}

/// The design's parameters as they are now, read when the first expression names one.
struct Lengths<'a> {
    session: &'a Session,
    parameters: Option<(BTreeMap<String, ParameterValue>, BTreeMap<String, String>)>,
}

impl Lengths<'_> {
    /// The length in mm that `text` stands for, or why it is none.
    fn read(&mut self, text: &str) -> std::result::Result<f64, String> {
        self.read_in(text, Some(Unit::Millimetre)).map(|(length, _)| length)
    }

    /// The size `text` stands for, in mm or degrees. Without a `unit` to be in, it is an angle if it
    /// says so and a length otherwise.
    fn read_in(&mut self, text: &str, unit: Option<Unit>) -> std::result::Result<(f64, Unit), String> {
        let text = text.trim();
        if text.is_empty() || text.len() > MAX_EXPRESSION {
            return Err(format!("must be a length such as \"30 mm\", at most {MAX_EXPRESSION} bytes long"));
        }
        if self.parameters.is_none() && !expr::references(text).is_empty() {
            let live_driven = self.session.model.state().driven_params();
            self.parameters = Some(self.session.doc.param_values_with(Some(&live_driven)));
        }
        let value = expr::eval_with(text, &|name| {
            let (values, errors) = self.parameters.as_ref().ok_or_else(|| DocError::Expr(format!("unknown parameter `{name}`")))?;
            if let Some(why) = errors.get(name) {
                return Err(DocError::Expr(format!("parameter `{name}` cannot be evaluated: {why}")));
            }
            values.get(name).copied().ok_or_else(|| DocError::Expr(format!("unknown parameter `{name}`")))
        });
        let value = value.map_err(|e| e.to_string())?;
        let unit = unit.unwrap_or(if value.kind() == Some(Kind::Angle) { Unit::Degree } else { Unit::Millimetre });
        let size = match unit {
            Unit::Millimetre => value.to_kind(Kind::Length),
            Unit::Degree => value.to_kind(Kind::Angle).map(f64::to_degrees),
        };
        let size = size.map_err(|e| e.to_string())?;
        if size.is_finite() { Ok((size, unit)) } else { Err("must be finite".into()) }
    }
}

/// The name a row goes by: its own, or its id.
fn name<'a>(id: &'a str, name: Option<&'a String>) -> &'a str {
    name.map_or(id, String::as_str).trim()
}

/// Checks an id's text and that `seen` has none like it, then notes its place.
fn note_id<'a>(id: &'a str, index: usize, row: &str, seen: &mut BTreeMap<&'a str, usize>) -> Result<()> {
    if id.trim().is_empty() || id.chars().nth(MAX_NAME).is_some() {
        return Err(bad(CMD, format!("{row}: `id` must have 1 to {MAX_NAME} characters")));
    }
    if seen.insert(id, index).is_some() {
        return Err(bad(CMD, format!("{row}: another one has the id `{id}`")));
    }
    Ok(())
}

fn variable(input: &StudyVariableInput, row: &str, lengths: &mut Lengths) -> Result<Variable> {
    let mut size = |field: &str, text: &str, unit| lengths.read_in(text, unit).map_err(|why| bad(CMD, format!("{row}: `{field}`: {why}")));
    let StudyNominalInput::Expression(text) = &input.nominal;
    let (nominal, unit) = size("nominal", text, None)?;
    // The limits are of the nominal size's kind.
    let mut size = |field: &str, text: &str| size(field, text, Some(unit)).map(|(size, _)| size);
    let limits = match &input.limits {
        StudyLimitsInput::Exact => Limits::default(),
        StudyLimitsInput::Deviations(StudyLimitPair { lower, upper }) => {
            Limits { lower: size("limits.deviations.lower", lower)?, upper: size("limits.deviations.upper", upper)? }
        }
        StudyLimitsInput::Sizes(StudyLimitPair { lower, upper }) => {
            let (lower, upper) = (size("limits.sizes.lower", lower)?, size("limits.sizes.upper", upper)?);
            // Said here in sizes: the check below would name the deviations.
            if lower > upper {
                return Err(bad(CMD, format!("{row}: the smallest size ({lower}) must be <= the largest size ({upper})")));
            }
            Limits { lower: lower - nominal, upper: upper - nominal }
        }
    };
    let mut variable = Variable::new(name(&input.id, input.name.as_ref()), nominal, limits);
    variable.unit = unit;
    Ok(variable)
}

/// The equation with its variables looked up by id. `measure` names the measure.
fn equation(input: &StudyEquationInput, ids: &BTreeMap<&str, usize>, measure: &str, lengths: &mut Lengths) -> Result<Equation> {
    let linear = match (&input.linear, &input.chain) {
        (Some(linear), None) => linear,
        (None, Some(_)) if input.constant.is_some() => {
            return Err(bad(CMD, format!("{measure}: `constant` belongs to `linear`; in a chain, move by a fixed length")));
        }
        (None, Some(input)) => return chain(input, ids, measure, lengths),
        _ => return Err(bad(CMD, format!("{measure}: `equation` needs either `linear` or `chain`"))),
    };
    if linear.len() > MAX_TERMS {
        return Err(bad(CMD, format!("{measure}: the equation accepts at most {MAX_TERMS} rows")));
    }
    let mut terms = Vec::with_capacity(linear.len());
    for (i, term) in linear.iter().enumerate() {
        let id = term.variable.as_str();
        let &variable = ids.get(id).ok_or_else(|| {
            bad(CMD, format!("{measure}, row {}: variable `{}` is not defined in this study", i.saturating_add(1), study::shown(id)))
        })?;
        terms.push(Term { variable, coefficient: term.factor });
    }
    let constant = match &input.constant {
        Some(text) => lengths.read(text).map_err(|why| bad(CMD, format!("{measure}: `constant`: {why}")))?,
        None => 0.0,
    };
    Ok(Equation::Linear(Linear { terms, constant }))
}

/// A chain with its variables looked up by id and its fixed amounts read.
fn chain(input: &StudyChainInput, ids: &BTreeMap<&str, usize>, measure: &str, lengths: &mut Lengths) -> Result<Equation> {
    if input.steps.len() > MAX_STEPS {
        return Err(bad(CMD, format!("{measure}: {}", ClosingRefusal::TooManySteps)));
    }
    let mut steps = Vec::with_capacity(input.steps.len());
    for (i, step) in input.steps.iter().enumerate() {
        let row = || format!("{measure}, step {}", i.saturating_add(1));
        let mut amount = |field: &str, input: &StudyAmountInput, unit| match input {
            StudyAmountInput::Fixed(text) => {
                let size = lengths.read_in(text, Some(unit));
                size.map(|(size, _)| Amount::Fixed(size)).map_err(|why| bad(CMD, format!("{}: `{field}`: {why}", row())))
            }
            StudyAmountInput::Variable(input) => {
                let id = input.variable.as_str();
                let undefined = || bad(CMD, format!("{}: variable `{}` is not defined in this study", row(), study::shown(id)));
                let &variable = ids.get(id).ok_or_else(undefined)?;
                Ok(Amount::Variable(Term { variable, coefficient: input.factor.unwrap_or(1.0) }))
            }
        };
        steps.push(match step {
            StudyStepInput::Move(by) => {
                let mut along =
                    |axis: &str, input: &Option<StudyAmountInput>| input.as_ref().map(|by| amount(axis, by, Unit::Millimetre)).transpose();
                Step::Move([along("x", &by.x)?, along("y", &by.y)?, along("z", &by.z)?])
            }
            StudyStepInput::Turn(turn) => Step::Turn {
                about: match turn.about {
                    StudyAxis::X => Axis::X,
                    StudyAxis::Y => Axis::Y,
                    StudyAxis::Z => Axis::Z,
                },
                by: amount("by", &turn.by, Unit::Degree)?,
            },
        });
    }
    let plane = input.plane.map(|plane| match plane {
        StudyPlane::Xy => Plane::Xy,
        StudyPlane::Yz => Plane::Yz,
        StudyPlane::Zx => Plane::Zx,
    });
    let read = match input.read {
        StudyReadInput::Distance => Read::Distance,
        StudyReadInput::Along(direction) => Read::Along(direction),
    };
    Ok(Equation::Chain(Chain { plane, steps, read }))
}

/// A measure to evaluate and its target.
fn measure(index: usize, input: &StudyMeasureInput, ids: &BTreeMap<&str, usize>, lengths: &mut Lengths) -> Result<(ClosingDimension, Option<f64>)> {
    let name = name(&input.id, input.name.as_ref());
    let row = study::measure(index, name);
    let equation = equation(&input.equation, ids, &row, lengths)?;
    let (mut requirement, mut target) = (None, None);
    if let Some(input) = &input.requirement {
        let mut length = |field: &str, text: &Option<String>| match text {
            Some(text) => lengths.read(text).map(Some).map_err(|why| bad(CMD, format!("{row}: `requirement.{field}`: {why}"))),
            None => Ok(None),
        };
        let limits = Requirement { min: length("lower", &input.lower)?, max: length("upper", &input.upper)? };
        target = length("target", &input.target)?;
        // A target alone leaves both sides open; nothing at all is the evaluator's to refuse.
        requirement = (target.is_none() || limits != Requirement::default()).then_some(limits);
    }
    Ok((ClosingDimension { name: name.to_string(), equation, requirement }, target))
}

/// The checked definition: the study, and each measure's target.
fn read(definition: &StudyDefinition, lengths: &mut Lengths) -> Result<(Study, Vec<Option<f64>>)> {
    // Before the rows are looked up, so that a huge request costs no more than reading it.
    if definition.variables.len() > MAX_VARIABLES {
        return Err(refused(StudyRefusal::TooManyVariables));
    }
    if definition.measures.len() > MAX_CLOSING_DIMENSIONS {
        return Err(refused(StudyRefusal::TooManyClosingDimensions));
    }
    let mut ids = BTreeMap::new();
    let mut variables = Vec::with_capacity(definition.variables.len());
    for (index, input) in definition.variables.iter().enumerate() {
        let row = study::row(index, name(&input.id, input.name.as_ref()));
        note_id(&input.id, index, &row, &mut ids)?;
        variables.push(variable(input, &row, lengths)?);
    }
    study::check_variables(&variables).map_err(refused)?;

    let mut measure_ids = BTreeMap::new();
    let (mut closing_dimensions, mut targets) = (Vec::new(), Vec::new());
    for (index, input) in definition.measures.iter().enumerate() {
        note_id(&input.id, index, &study::measure(index, name(&input.id, input.name.as_ref())), &mut measure_ids)?;
        let (dimension, target) = measure(index, input, &ids, lengths)?;
        closing_dimensions.push(dimension);
        targets.push(target);
    }
    Ok((Study { variables, closing_dimensions }, targets))
}

fn limit(limit: Limit) -> StudyLimit {
    match limit {
        Limit::Lower => StudyLimit::Lower,
        Limit::Upper => StudyLimit::Upper,
    }
}

fn place(place: Place) -> StudyPlace {
    match place {
        Place::At(Limit::Lower) => StudyPlace::Lower,
        Place::At(Limit::Upper) => StudyPlace::Upper,
        Place::Inside(_) => StudyPlace::Inside,
    }
}

/// `value` of each check, on its side.
fn sides(checks: &[Check], value: impl Fn(&Check) -> f64) -> StudySides {
    let on = |side: Limit| checks.iter().find(|c| c.limit == side).map(&value);
    StudySides { lower: on(Limit::Lower), upper: on(Limit::Upper) }
}

fn status(checks: &[Check]) -> StudyStatus {
    let any = |status: Status| checks.iter().any(|c| c.status == status);
    if checks.is_empty() {
        StudyStatus::Open
    } else if any(Status::Violated) {
        StudyStatus::Violated
    } else if any(Status::Undecided) {
        StudyStatus::Undecided
    } else if any(Status::AtLimit) {
        StudyStatus::AtLimit
    } else {
        StudyStatus::Met
    }
}

/// What the reply says about the definition's variables, by their place.
struct Variables<'a> {
    inputs: &'a [StudyVariableInput],
    checked: &'a [Variable],
}

impl Variables<'_> {
    fn get(&self, index: usize) -> Option<(String, &Variable)> {
        Some((self.inputs.get(index)?.id.clone(), self.checked.get(index)?))
    }

    fn cause(&self, cause: &Cause) -> Option<StudyCause> {
        let (id, variable) = self.get(cause.variable)?;
        Some(StudyCause { variable: id, name: variable.name.clone(), at: place(cause.at), size: variable.size(cause.at), shift: cause.shift })
    }

    fn violation(&self, v: &Violation) -> StudyViolation {
        StudyViolation {
            limit: limit(v.limit),
            required: v.required,
            actual: v.actual,
            by: v.by,
            nominal_outside: v.nominal_outside,
            causes: v.causes.iter().filter_map(|c| self.cause(c)).collect(),
        }
    }
}

fn report(
    input: &StudyMeasureInput,
    dimension: &ClosingDimension,
    target: Option<f64>,
    result: &ClosingResult,
    variables: &Variables,
) -> StudyMeasureReport {
    let ClosingResult { closing, violations, undecided } = result;
    let checks = dimension.requirement.map(|r| r.checks(closing)).unwrap_or_default();
    StudyMeasureReport {
        id: input.id.clone(),
        name: dimension.name.clone(),
        reading: input.reading,
        nominal: closing.nominal,
        worst_case: StudyRange { lower: closing.range.min, upper: closing.range.max },
        found: matches!(dimension.equation, Equation::Chain(_)).then_some(StudyRange { lower: closing.found.min, upper: closing.found.max }),
        linear_estimate: closing.estimate.map(|e| StudyLinearEstimate { constant: e.constant, lower: e.range.min, upper: e.range.max }),
        required: sides(&checks, |c| c.required),
        margins: sides(&checks, |c| c.margin),
        target: target.map(|value| StudyTarget { value, distance: closing.nominal - value }),
        status: status(&checks),
        violations: violations.iter().map(|v| variables.violation(v)).collect(),
        undecided: undecided.iter().copied().map(limit).collect(),
        contributions: closing
            .influences
            .iter()
            .filter_map(|i| {
                let (id, variable) = variables.get(i.variable)?;
                Some(StudyContribution {
                    variable: id,
                    name: variable.name.clone(),
                    unit: match variable.unit {
                        Unit::Millimetre => StudyUnit::Mm,
                        Unit::Degree => StudyUnit::Deg,
                    },
                    factor: i.sensitivity,
                    nominal: variable.nominal,
                    size_at_lower: variable.size(i.min_at),
                    size_at_upper: variable.size(i.max_at),
                    to_lower: i.to_min,
                    to_upper: i.to_max,
                })
            })
            .collect(),
    }
}

fn evaluate(s: &mut Session, p: &Value) -> Result<Value> {
    let ToleranceStudyParams { definition } = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, format!("invalid parameters: {e}")))?;
    let (study, targets) = read(&definition, &mut Lengths { session: s, parameters: None })?;
    let results = study::evaluate(&study).map_err(refused)?;
    for (index, ((dimension, target), result)) in study.closing_dimensions.iter().zip(&targets).zip(&results).enumerate() {
        if target.is_some_and(|target| !(result.closing.nominal - target).is_finite()) {
            let why = study::ClosingRefusal::Overflow;
            return Err(refused(StudyRefusal::Closing { index, name: dimension.name.clone(), why }));
        }
    }
    let variables = Variables { inputs: &definition.variables, checked: &study.variables };
    let reply = ToleranceStudyReply {
        name: definition.name,
        satisfied: results.iter().all(ClosingResult::satisfied),
        measures: definition
            .measures
            .iter()
            .zip(&study.closing_dimensions)
            .zip(targets)
            .zip(&results)
            .map(|(((input, dimension), target), result)| report(input, dimension, target, result, &variables))
            .collect(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Internal(CMD.to_string(), e.to_string()))
}
