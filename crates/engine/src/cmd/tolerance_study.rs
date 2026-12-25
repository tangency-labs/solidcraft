//! Tolerance studies (`tolerance.study.evaluate`, #36586): the nominal value and the worst case of
//! measures (closing dimensions), checked against both limits of their requirements.
//!
//! Reads the definition, evaluates its expressions and writes the reply. The calculation and the
//! check are [`solidcraft_feature_tolerance::study`]'s, which knows variables by their place; ids
//! stay here. A further kind of equation is a field of `StudyEquationInput` and a case of
//! [`equation`].

use std::collections::BTreeMap;

use serde_json::Value;
use solidcraft_doc::drawing_view::Pose;
use solidcraft_feature_tolerance::study::{
    self, Cause, Check, ClosingDimension, ClosingResult, Equation, Limit, Limits, Linear, MAX_CLOSING_DIMENSIONS, MAX_NAME, MAX_VARIABLES,
    Requirement, Status, Study, StudyRefusal, Term, Variable, Violation, equation::MAX_TERMS,
};

use super::CommandSpec;
use super::tolerance_source::Sources;
use super::tolerance_study_inputs::configuration;
use super::tolerance_study_saved::{at_place, definition_of, saved};
use crate::params::bad;
use crate::schema::tolerance_study::{
    StudyCause, StudyContribution, StudyDefinition, StudyEquationInput, StudyInputUsed, StudyLimit, StudyLimitPair, StudyLimitsInput,
    StudyMeasureInput, StudyMeasureReport, StudyMethod, StudyNominalInput, StudyRange, StudySides, StudyStatus, StudyTarget, StudyVariableInput,
    StudyViolation, ToleranceStudyParams, ToleranceStudyReply,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CMD: &str = "tolerance.study.evaluate";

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
    "study: id|name (a saved one) with an optional case: id, or definition: {name?, variables: [{id, name?, nominal: {expression: \"30 mm\"|parameter|formula}|{drawing_dimension: {drawing, dimension, member?}}, limits: {deviations: {lower, upper}}|{sizes: {lower, upper}}|\"exact\"}] (1..=256), measures: [{id, name?, equation: {linear: [{variable: id, factor}] (1..=256), constant?: length}, requirement?: {lower?, upper?, target?}, reading?: diametral|radial}] (1..=64)}. Lengths are expressions with a unit. A positive factor opens the gap. Reaching a limit meets it. Refusals name the row or measure. \
     → study?, name?, case?: {id, name, joints?, errors?}, satisfied, inputs: [{variable, name, nominal, lower, upper}], configuration?, method, calculation_version, input_checksum, measures: [{id, name, reading?, nominal, worst_case: {lower, upper}, required: {lower?, upper?}, margins: {lower?, upper?}, target?: {value, distance}, status: met|at_limit|violated|open, violations: [{limit: lower|upper, required, actual, by, nominal_outside, causes: [{variable, name, at, size, shift}]}], contributions: [{variable, name, factor, nominal, size_at_lower, size_at_upper, to_lower, to_upper}]}], in mm",
)];

fn refused(why: StudyRefusal) -> EngineError {
    bad(CMD, why.to_string())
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

fn variable(input: &StudyVariableInput, row: &str, lengths: &mut Sources<'_>) -> Result<Variable> {
    let nominal = match &input.nominal {
        StudyNominalInput::Expression(text) => lengths.read(text),
        StudyNominalInput::DrawingDimension(at) => lengths.drawing_dimension(&at.into()),
    }
    .map_err(|why| bad(CMD, format!("{row}: `nominal`: {why}")))?;
    let length = |field: &str, text: &str| lengths.read(text).map_err(|why| bad(CMD, format!("{row}: `{field}`: {why}")));
    let limits = match &input.limits {
        StudyLimitsInput::Exact => Limits::default(),
        StudyLimitsInput::Deviations(StudyLimitPair { lower, upper }) => {
            Limits { lower: length("limits.deviations.lower", lower)?, upper: length("limits.deviations.upper", upper)? }
        }
        StudyLimitsInput::Sizes(StudyLimitPair { lower, upper }) => {
            let (lower, upper) = (length("limits.sizes.lower", lower)?, length("limits.sizes.upper", upper)?);
            // Said here in sizes: the check below would name the deviations.
            if lower > upper {
                return Err(bad(CMD, format!("{row}: the smallest size ({lower}) must be <= the largest size ({upper})")));
            }
            Limits { lower: lower - nominal, upper: upper - nominal }
        }
    };
    Ok(Variable::new(name(&input.id, input.name.as_ref()), nominal, limits))
}

/// The equation with its variables looked up by id. `measure` names the measure.
fn equation(input: &StudyEquationInput, ids: &BTreeMap<&str, usize>, measure: &str, lengths: &mut Sources<'_>) -> Result<Equation> {
    if input.linear.len() > MAX_TERMS {
        return Err(bad(CMD, format!("{measure}: the equation accepts at most {MAX_TERMS} rows")));
    }
    let mut terms = Vec::with_capacity(input.linear.len());
    for (i, term) in input.linear.iter().enumerate() {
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

/// A measure to evaluate and its target.
fn measure(
    index: usize,
    input: &StudyMeasureInput,
    ids: &BTreeMap<&str, usize>,
    lengths: &mut Sources<'_>,
) -> Result<(ClosingDimension, Option<f64>)> {
    let name = name(&input.id, input.name.as_ref());
    let row = study::measure(index, name);
    let equation = equation(&input.equation, ids, &row, lengths)?;
    let (mut requirement, mut target) = (None, None);
    if let Some(input) = &input.requirement {
        let length = |field: &str, text: &Option<String>| match text {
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
fn read(definition: &StudyDefinition, lengths: &mut Sources<'_>) -> Result<(Study, Vec<Option<f64>>)> {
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
        Some(StudyCause { variable: id, name: variable.name.clone(), at: limit(cause.at), size: variable.at(cause.at), shift: cause.shift })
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
    let ClosingResult { closing, violations } = result;
    let checks = dimension.requirement.map(|r| r.checks(closing)).unwrap_or_default();
    StudyMeasureReport {
        id: input.id.clone(),
        name: dimension.name.clone(),
        reading: input.reading,
        nominal: closing.nominal,
        worst_case: StudyRange { lower: closing.range.min, upper: closing.range.max },
        required: sides(&checks, |c| c.required),
        margins: sides(&checks, |c| c.margin),
        target: target.map(|value| StudyTarget { value, distance: closing.nominal - value }),
        status: status(&checks),
        violations: violations.iter().map(|v| variables.violation(v)).collect(),
        contributions: closing
            .influences
            .iter()
            .filter_map(|i| {
                let (id, variable) = variables.get(i.variable)?;
                Some(StudyContribution {
                    variable: id,
                    name: variable.name.clone(),
                    factor: i.sensitivity,
                    nominal: variable.nominal,
                    size_at_lower: variable.at(i.min_at),
                    size_at_upper: variable.at(i.min_at.other()),
                    to_lower: i.to_min,
                    to_upper: i.to_max,
                })
            })
            .collect(),
    }
}

/// What a study comes to on `s`'s design, whose joints are in `pose`.
pub(super) struct Evaluated {
    satisfied: bool,
    measures: Vec<StudyMeasureReport>,
    inputs: Vec<StudyInputUsed>,
    checksum: String,
}

pub(super) fn evaluated(s: &Session, definition: &StudyDefinition, pose: Pose) -> Result<Evaluated> {
    let (study, targets) = read(definition, &mut Sources::of_study(s, pose))?;
    let results = study::evaluate(&study).map_err(refused)?;
    for (index, ((dimension, target), result)) in study.closing_dimensions.iter().zip(&targets).zip(&results).enumerate() {
        if target.is_some_and(|target| !(result.closing.nominal - target).is_finite()) {
            let why = study::ClosingRefusal::Overflow;
            return Err(refused(StudyRefusal::Closing { index, name: dimension.name.clone(), why }));
        }
    }
    let variables = Variables { inputs: &definition.variables, checked: &study.variables };
    Ok(Evaluated {
        satisfied: results.iter().all(|r| r.violations.is_empty()),
        inputs: super::tolerance_study_inputs::used(definition, &study),
        checksum: super::tolerance_study_inputs::checksum(definition, &study, &targets)?,
        measures: definition
            .measures
            .iter()
            .zip(&study.closing_dimensions)
            .zip(targets)
            .zip(&results)
            .map(|(((input, dimension), target), result)| report(input, dimension, target, result, &variables))
            .collect(),
    })
}

fn evaluate(s: &mut Session, p: &Value) -> Result<Value> {
    let params: ToleranceStudyParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, format!("invalid parameters: {e}")))?;
    let (mut used, mut row) = (None, configuration(s));
    let (id, name, evaluated) = match (params.study, params.definition, params.case) {
        (Some(key), None, None) => {
            let record = saved(s, &key, CMD)?;
            let place = format!("study `{}`", record.name);
            let evaluated = evaluated(s, &definition_of(record), Pose::Designed).map_err(|e| at_place(e, &place, CMD))?;
            (Some(record.id), Some(record.name.clone()), evaluated)
        }
        (Some(key), None, Some(case)) => {
            let record = saved(s, &key, CMD)?;
            let case = super::tolerance_study_cases::case(record, &case, CMD)?;
            let place = format!("study `{}`, case `{}`", record.name, case.shown_name());
            let definition = definition_of(&record.in_case(case));
            let read = |s: &Session| Ok((evaluated(s, &definition, case.pose.clone())?, configuration(s)));
            let (state, (evaluated, at)) = super::tolerance_study_cases::on_copy(s, case, CMD, read).map_err(|e| at_place(e, &place, CMD))?;
            (used, row) = (Some(state), at);
            (Some(record.id), Some(record.name.clone()), evaluated)
        }
        (None, Some(definition), None) => {
            let evaluated = evaluated(s, &definition, Pose::Designed)?;
            (None, definition.name, evaluated)
        }
        _ => return Err(bad(CMD, "give a `definition` or a saved `study`, perhaps with a `case`")),
    };
    let reply = ToleranceStudyReply {
        study: id,
        name,
        case: used,
        satisfied: evaluated.satisfied,
        measures: evaluated.measures,
        inputs: evaluated.inputs,
        configuration: row,
        method: StudyMethod::WorstCase,
        calculation_version: super::tolerance_study_inputs::CALCULATION_VERSION,
        input_checksum: evaluated.checksum,
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Internal(CMD.to_string(), e.to_string()))
}
