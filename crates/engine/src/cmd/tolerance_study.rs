//! Tolerance studies (`tolerance.study.evaluate`, #36586): the nominal value and the worst case of
//! closing dimensions, checked against both limits of their requirements.
//!
//! Reads the request and writes the reply. The types and the check are
//! [`solidcraft_feature_tolerance::study`]'s. A further kind of equation adds a variant to
//! `StudyEquationInput` and an arm to [`equation`].

use std::collections::BTreeMap;

use serde_json::Value;
use solidcraft_doc::tolerance_study::{NominalSource, StudyCase, ToleranceStudy};
use solidcraft_feature_tolerance::study::{
    self, Cause, ClosingDimension, ClosingResult, Equation, Limit, Limits, Linear, MAX_CLOSING_DIMENSIONS, MAX_VARIABLES, Requirement, Study,
    StudyRefusal, Term, Variable, Violation, equation::MAX_TERMS,
};

use super::CommandSpec;
use super::tolerance_source::Sources;
use super::tolerance_study_cases::InCase;
use crate::params::bad;
use crate::schema::tolerance_study::{
    StudyCaseReport, StudyCause, StudyClosingInput, StudyClosingReport, StudyContribution, StudyEquationInput, StudyLinkedValue, StudyRequirement,
    StudyRequirementLimit, StudyVariableInput, StudyVariableLimit, StudyViolation, ToleranceStudyParams, ToleranceStudyReply,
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
    "study: id|name (a saved one), or variables: [{name, nominal: mm | parameter: name | drawing_dimension: {drawing, dimension, member?}, tolerance?: ±mm | plus?/minus?: mm with sign (default 0)}] (1..=256), closing_dimensions: [{name, equation: {kind: linear, terms: [{variable: name, coefficient?: +1|-1|number (default 1)}]}, requirement?: {min?: mm, max?: mm}}] (1..=64), cases?: [{name, configuration?: row id|name, pose?: [{joint, values}] | {study, step}}] (..=32, other states of the design to check it in). Reaching a limit meets it. A variable in several terms is one dimension. Refusals name the row. \
     → study?, name?, linked_values?: [{variable, nominal, parameter?, drawing_dimension?}], satisfied, closing_dimensions: [{name, nominal, min, max, requirement?, satisfied?, violations: [{limit: min|max, required, actual, by, nominal_outside, causes: [{variable, at: lower|upper, size, shift}]}], contributions: [{variable, sensitivity, to_min, to_max}]}], cases?: [{name, configuration?, joints?, errors?, satisfied, linked_values?, closing_dimensions}]",
)];

fn refused(why: StudyRefusal) -> EngineError {
    bad(CMD, why.to_string())
}

/// The allowed deviations of row `index`, as `tolerance` or `plus`/`minus` give them.
pub(super) fn limits(index: usize, input: &StudyVariableInput, cmd: &str) -> Result<Limits> {
    let refused = |why: &str| bad(cmd, format!("{}: {why}", study::row("variables", index, input.name.trim())));
    match (input.tolerance, input.plus, input.minus) {
        (Some(t), None, None) if t.is_finite() && t >= 0.0 => Ok(Limits::symmetric(t)),
        (Some(_), None, None) => Err(refused("`tolerance` must be finite and >= 0")),
        (Some(_), ..) => Err(refused("give `tolerance` or `plus`/`minus`, not both")),
        (None, plus, minus) => Ok(Limits { lower: minus.unwrap_or(0.0), upper: plus.unwrap_or(0.0) }),
    }
}

/// Where the nominal value of row `index` comes from.
pub(super) fn source(index: usize, input: &StudyVariableInput, cmd: &str) -> Result<NominalSource> {
    let refused = |why: &str| bad(cmd, format!("{}: {why}", study::row("variables", index, input.name.trim())));
    match (input.nominal, &input.parameter, &input.drawing_dimension) {
        (Some(nominal), None, None) => Ok(NominalSource::Value(nominal)),
        (None, Some(name), None) if name.trim().is_empty() => Err(refused("`parameter` must not be empty")),
        (None, Some(name), None) => Ok(NominalSource::Parameter(name.trim().to_string())),
        (None, None, Some(at)) => Ok(NominalSource::DrawingDimension(at.into())),
        _ => Err(refused("give exactly one of `nominal`, `parameter` or `drawing_dimension`")),
    }
}

/// The nominal values (mm) of rows named and sourced as `rows` says. A source that gives none
/// refuses the study with its row.
fn nominals<'a>(s: &Session, rows: impl Iterator<Item = (&'a str, &'a NominalSource)>) -> Result<Vec<f64>> {
    let mut sources = Sources::new(s, "variable");
    rows.enumerate()
        .map(|(i, (name, source))| sources.nominal(source).map_err(|e| bad(CMD, format!("{}: {}", study::row("variables", i, name), e.why()))))
        .collect()
}

/// The linked rows with the values they gave.
fn linked<'a>(rows: impl Iterator<Item = (&'a str, &'a NominalSource)>, nominals: &[f64]) -> Vec<StudyLinkedValue> {
    rows.zip(nominals)
        .filter_map(|((name, source), &nominal)| {
            let (parameter, drawing_dimension) = match source {
                NominalSource::Value(_) => return None,
                NominalSource::Parameter(parameter) => (Some(parameter.clone()), None),
                NominalSource::DrawingDimension(at) => (None, Some((*at).into())),
            };
            Some(StudyLinkedValue { variable: name.to_string(), nominal, parameter, drawing_dimension })
        })
        .collect()
}

/// The equation with its variables looked up by name. `row` names the closing dimension.
fn equation(input: &StudyEquationInput, by_name: &BTreeMap<&str, usize>, row: &str) -> Result<Equation> {
    match input {
        StudyEquationInput::Linear { terms } => {
            if terms.len() > MAX_TERMS {
                return Err(bad(CMD, format!("{row}: `terms` accepts at most {MAX_TERMS} items")));
            }
            let mut found = Vec::with_capacity(terms.len());
            for (i, term) in terms.iter().enumerate() {
                let name = term.variable.trim();
                let &variable =
                    by_name.get(name).ok_or_else(|| bad(CMD, format!("{row}: terms[{i}]: the study has no variable `{}`", study::shown(name))))?;
                found.push(Term { variable, coefficient: term.coefficient.unwrap_or(1.0) });
            }
            Ok(Equation::Linear(Linear { terms: found }))
        }
    }
}

fn closing_dimension(index: usize, input: &StudyClosingInput, by_name: &BTreeMap<&str, usize>) -> Result<ClosingDimension> {
    let name = input.name.trim();
    let row = study::row("closing_dimensions", index, name);
    Ok(ClosingDimension {
        name: name.to_string(),
        equation: equation(&input.equation, by_name, &row)?,
        requirement: input.requirement.map(|r| Requirement { min: r.min, max: r.max }),
    })
}

fn cause(cause: &Cause, variables: &[Variable]) -> Option<StudyCause> {
    let variable = variables.get(cause.variable)?;
    Some(StudyCause {
        variable: variable.name.clone(),
        at: match cause.at {
            Limit::Lower => StudyVariableLimit::Lower,
            Limit::Upper => StudyVariableLimit::Upper,
        },
        size: variable.at(cause.at),
        shift: cause.shift,
    })
}

fn violation(v: &Violation, variables: &[Variable]) -> StudyViolation {
    StudyViolation {
        limit: match v.limit {
            Limit::Lower => StudyRequirementLimit::Min,
            Limit::Upper => StudyRequirementLimit::Max,
        },
        required: v.required,
        actual: v.actual,
        by: v.by,
        nominal_outside: v.nominal_outside,
        causes: v.causes.iter().filter_map(|c| cause(c, variables)).collect(),
    }
}

fn report(dimension: &ClosingDimension, result: &ClosingResult, variables: &[Variable]) -> StudyClosingReport {
    let ClosingResult { closing, violations } = result;
    StudyClosingReport {
        name: dimension.name.clone(),
        nominal: closing.nominal,
        min: closing.range.min,
        max: closing.range.max,
        requirement: dimension.requirement.map(|r| StudyRequirement { min: r.min, max: r.max }),
        satisfied: dimension.requirement.map(|_| violations.is_empty()),
        violations: violations.iter().map(|v| violation(v, variables)).collect(),
        contributions: closing
            .influences
            .iter()
            .filter_map(|i| {
                Some(StudyContribution {
                    variable: variables.get(i.variable)?.name.clone(),
                    sensitivity: i.sensitivity,
                    to_min: i.to_min,
                    to_max: i.to_max,
                })
            })
            .collect(),
    }
}

/// The study a request holds, with its linked rows.
fn given(s: &Session, inputs: &[StudyVariableInput], closing: &[StudyClosingInput]) -> Result<(Study, Vec<StudyLinkedValue>)> {
    // Before the rows are looked up, so that a huge request costs no more than reading it.
    if inputs.len() > MAX_VARIABLES {
        return Err(refused(StudyRefusal::TooManyVariables));
    }
    if closing.len() > MAX_CLOSING_DIMENSIONS {
        return Err(refused(StudyRefusal::TooManyClosingDimensions));
    }
    let limits = inputs.iter().enumerate().map(|(i, v)| limits(i, v, CMD)).collect::<Result<Vec<_>>>()?;
    let sources = inputs.iter().enumerate().map(|(i, v)| source(i, v, CMD)).collect::<Result<Vec<_>>>()?;
    let rows = || inputs.iter().map(|v| v.name.trim()).zip(&sources);
    let nominals = nominals(s, rows())?;
    let variables: Vec<Variable> = rows().zip(&nominals).zip(limits).map(|(((name, _), n), limits)| Variable::new(name, *n, limits)).collect();
    study::check_variables(&variables).map_err(refused)?;
    let by_name: BTreeMap<&str, usize> = variables.iter().enumerate().map(|(i, v)| (v.name.as_str(), i)).collect();
    let closing_dimensions = closing.iter().enumerate().map(|(i, c)| closing_dimension(i, c, &by_name)).collect::<Result<Vec<_>>>()?;
    Ok((Study { variables, closing_dimensions }, linked(rows(), &nominals)))
}

/// A saved study with the values its sources give now, and its linked rows.
fn saved(s: &Session, record: &ToleranceStudy) -> Result<(Study, Vec<StudyLinkedValue>)> {
    let rows = || record.variables.iter().map(|v| (v.name.as_str(), &v.nominal));
    let nominals = nominals(s, rows())?;
    let study = record.study(&nominals).map_err(|e| bad(CMD, e.to_string()))?;
    Ok((study, linked(rows(), &nominals)))
}

/// The study with the values its sources give in `s`, and what it comes to.
struct Evaluated {
    satisfied: bool,
    linked_values: Vec<StudyLinkedValue>,
    closing_dimensions: Vec<StudyClosingReport>,
}

fn evaluated((study, linked_values): (Study, Vec<StudyLinkedValue>)) -> Result<Evaluated> {
    let results = study::evaluate(&study).map_err(refused)?;
    Ok(Evaluated {
        satisfied: results.iter().all(|r| r.violations.is_empty()),
        linked_values,
        closing_dimensions: study.closing_dimensions.iter().zip(&results).map(|(d, r)| report(d, r, &study.variables)).collect(),
    })
}

/// What `read` gives with the design as it is, then in each of `cases`.
fn reply(s: &Session, record: Option<&ToleranceStudy>, cases: &[StudyCase], read: impl Fn(&Session) -> Result<Evaluated>) -> Result<Value> {
    let Evaluated { mut satisfied, linked_values, closing_dimensions } = read(s)?;
    let mut reports = Vec::with_capacity(cases.len());
    for (i, case) in cases.iter().enumerate() {
        let (InCase { configuration, joints, errors }, found) = super::tolerance_study_cases::evaluate(s, i, case, CMD, &read)?;
        satisfied &= found.satisfied;
        reports.push(StudyCaseReport {
            name: case.name.clone(),
            configuration,
            joints,
            errors,
            satisfied: found.satisfied,
            linked_values: found.linked_values,
            closing_dimensions: found.closing_dimensions,
        });
    }
    let reply = ToleranceStudyReply {
        study: record.map(|r| r.id),
        name: record.map(|r| r.name.clone()),
        linked_values,
        satisfied,
        closing_dimensions,
        cases: reports,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Internal(CMD.to_string(), e.to_string()))
}

fn evaluate(s: &mut Session, p: &Value) -> Result<Value> {
    let params: ToleranceStudyParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, format!("invalid parameters: {e}")))?;
    match (&params.study, &params.variables, &params.closing_dimensions, &params.cases) {
        (Some(key), None, None, None) => {
            let record = super::tolerance_study_saved::saved(s, key, CMD)?;
            reply(s, Some(record), &record.cases, |s| evaluated(saved(s, record)?))
        }
        (None, Some(variables), Some(closing), cases) => {
            let cases = super::tolerance_study_cases::read(s, cases.as_deref().unwrap_or_default(), CMD)?;
            reply(s, None, &cases, |s| evaluated(given(s, variables, closing)?))
        }
        _ => Err(bad(CMD, "give a saved `study`, or `variables` and `closing_dimensions`")),
    }
}
