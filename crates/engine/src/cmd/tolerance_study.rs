//! Tolerance studies (`tolerance.study.evaluate`, #36586): the nominal value and the worst case of
//! closing dimensions, checked against both limits of their requirements.
//!
//! Reads the request and writes the reply. The types and the check are
//! [`solidcraft_feature_tolerance::study`]'s. A further kind of equation adds a variant to
//! `StudyEquationInput` and an arm to [`equation`].

use std::collections::BTreeMap;

use serde_json::Value;
use solidcraft_doc::drawing_view::Pose;
use solidcraft_doc::tolerance_study::{NominalSource, ToleranceStudy};
use solidcraft_feature_tolerance::study::{
    self, Cause, ClosingDimension, ClosingResult, Equation, Limit, Limits, Linear, MAX_CLOSING_DIMENSIONS, MAX_VARIABLES, Requirement, Study,
    StudyRefusal, Term, Variable, Violation, equation::MAX_TERMS,
};

use super::CommandSpec;
use super::tolerance_source::Sources;
use super::tolerance_study_cases::{State, on_copy};
use super::tolerance_study_saved::{Given, at_place, invalid, saved};
use crate::params::bad;
use crate::schema::tolerance_study::{
    StudyCause, StudyClosingInput, StudyClosingReport, StudyConfiguration, StudyContribution, StudyEquationInput, StudyInputUsed, StudyMethod,
    StudyRequirement, StudyRequirementLimit, StudyVariableInput, StudyVariableLimit, StudyViolation, ToleranceStudyParams, ToleranceStudyReply,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CMD: &str = "tolerance.study.evaluate";

/// Raised when a change of the calculation gives other numbers for the same study.
const CALCULATION_VERSION: u32 = 1;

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
    "study: id|name (a saved one) with an optional case: id|name, or variables: [{name, id?, nominal: mm | expression: \"30 mm\"|parameter|formula | drawing_dimension: {drawing, dimension, member?}, tolerance?: ±mm | plus?/minus?: mm with sign (default 0)}] (1..=256), closing_dimensions: [{name, equation: {kind: linear, terms: [{variable: name, coefficient?: +1|-1|number (default 1)}]}, requirement?: {min?: mm, max?: mm}}] (1..=64). Reaching a limit meets it. A variable in several terms is one dimension. Refusals name the row. \
     → study?, name?, case?, joints?, errors?, configuration?, method, calculation_version, input_checksum, inputs: [{id?, variable, nominal, plus, minus, expression?, drawing_dimension?}], satisfied, closing_dimensions: [{name, nominal, min, max, requirement?, satisfied?, violations: [{limit: min|max, required, actual, by, nominal_outside, causes: [{variable, at: lower|upper, size, shift}]}], contributions: [{variable, sensitivity, to_min, to_max}]}]",
)];

fn refused(why: StudyRefusal) -> EngineError {
    bad(CMD, why.to_string())
}

/// The allowed deviations of row `index`, as `tolerance` or `plus`/`minus` give them.
pub(super) fn limits(index: usize, input: &StudyVariableInput, cmd: &str) -> Result<Limits> {
    deviations(input.tolerance, input.plus, input.minus)
        .map_err(|why| bad(cmd, format!("{}: {why}", study::row("variables", index, input.name.trim()))))
}

/// The deviations `tolerance`, or `plus` and `minus`, give.
pub(super) fn deviations(tolerance: Option<f64>, plus: Option<f64>, minus: Option<f64>) -> std::result::Result<Limits, &'static str> {
    match (tolerance, plus, minus) {
        (Some(t), None, None) if t.is_finite() && t >= 0.0 => Ok(Limits::symmetric(t)),
        (Some(_), None, None) => Err("`tolerance` must be finite and >= 0"),
        (Some(_), ..) => Err("give `tolerance` or `plus`/`minus`, not both"),
        (None, plus, minus) => Ok(Limits { lower: minus.unwrap_or(0.0), upper: plus.unwrap_or(0.0) }),
    }
}

/// Where the nominal size of row `index` comes from.
pub(super) fn source(index: usize, input: &StudyVariableInput, cmd: &str) -> Result<NominalSource> {
    let given = Given { nominal: input.nominal, expression: input.expression.as_deref(), drawing_dimension: input.drawing_dimension.as_ref() };
    super::tolerance_study_saved::nominal(given).map_err(|why| bad(cmd, format!("{}: {why}", study::row("variables", index, input.name.trim()))))
}

/// A study with every size known, and where the sizes come from.
struct Resolved {
    study: Study,
    inputs: Vec<StudyInputUsed>,
    /// The ids of its closing dimensions, where it has them.
    measures: Vec<Option<String>>,
}

/// The variables with the values used. `sources` has a variable's id and what it reads, if it reads
/// anything of the design.
fn inputs_used<'a>(variables: &[Variable], sources: impl Iterator<Item = (Option<&'a str>, Option<&'a NominalSource>)>) -> Vec<StudyInputUsed> {
    let used = |(v, (id, source)): (&Variable, (Option<&str>, Option<&NominalSource>))| {
        let (expression, drawing_dimension) = match source {
            None => (None, None),
            Some(NominalSource::Expression(text)) => (Some(text.clone()), None),
            Some(NominalSource::DrawingDimension(at)) => (None, Some((*at).into())),
        };
        StudyInputUsed {
            id: id.map(str::to_owned),
            variable: v.name.clone(),
            nominal: v.nominal,
            plus: v.limits.upper,
            minus: v.limits.lower,
            expression,
            drawing_dimension,
        }
    };
    variables.iter().zip(sources).map(used).collect()
}

/// SHA-256 of all that decides the result: the calculation, the numbers it is given, and which row
/// each belongs to.
fn checksum(resolved: &Resolved) -> Result<String> {
    use sha2::{Digest, Sha256};
    let Study { variables, closing_dimensions } = &resolved.study;
    let row = |id: &Option<String>, name: &str| id.clone().unwrap_or_else(|| name.to_string());
    let sizes: Vec<_> =
        variables.iter().zip(&resolved.inputs).map(|(v, used)| (row(&used.id, &v.name), v.nominal, v.limits.lower, v.limits.upper)).collect();
    let measures = closing_dimensions
        .iter()
        .zip(&resolved.measures)
        .map(|(d, id)| {
            // A kind of equation that is added has to be part of the checksum too.
            let terms: Vec<(usize, f64)> = match &d.equation {
                Equation::Linear(linear) => linear.terms.iter().map(|t| (t.variable, t.coefficient)).collect(),
                _ => return Err(EngineError::Internal(CMD.to_string(), "an equation without a checksum".to_string())),
            };
            Ok((row(id, &d.name), "linear", terms, d.requirement.map(|r| (r.min, r.max))))
        })
        .collect::<Result<Vec<_>>>()?;
    let text = serde_json::to_vec(&("worst_case", CALCULATION_VERSION, sizes, measures))
        .map_err(|e| EngineError::Internal(CMD.to_string(), e.to_string()))?;
    Ok(Sha256::digest(text).iter().map(|byte| format!("{byte:02x}")).collect())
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

/// The study a request holds.
fn given(s: &Session, inputs: &[StudyVariableInput], closing: &[StudyClosingInput]) -> Result<Resolved> {
    // Before the rows are looked up, so that a huge request costs no more than reading it.
    if inputs.len() > MAX_VARIABLES {
        return Err(refused(StudyRefusal::TooManyVariables));
    }
    if closing.len() > MAX_CLOSING_DIMENSIONS {
        return Err(refused(StudyRefusal::TooManyClosingDimensions));
    }
    let mut sources = Sources::of_study(s, Pose::Designed);
    let (mut variables, mut read) = (Vec::with_capacity(inputs.len()), Vec::with_capacity(inputs.len()));
    for (i, input) in inputs.iter().enumerate() {
        let limits = limits(i, input, CMD)?;
        // A number is taken as it is: nothing is saved, so it needs no text of its own.
        let (nominal, source) = match (input.nominal, &input.expression, &input.drawing_dimension) {
            (Some(nominal), None, None) => (nominal, None),
            _ => {
                let source = source(i, input, CMD)?;
                let row = study::row("variables", i, input.name.trim());
                (sources.nominal(&source).map_err(|e| bad(CMD, format!("{row}: {}", e.why)))?, Some(source))
            }
        };
        variables.push(Variable::new(input.name.trim(), nominal, limits));
        read.push(source);
    }
    study::check_variables(&variables).map_err(refused)?;
    let mut by_key: BTreeMap<&str, usize> = variables.iter().enumerate().map(|(i, v)| (v.name.as_str(), i)).collect();
    for (i, id, name) in inputs.iter().enumerate().filter_map(|(i, input)| Some((i, input.id.as_deref()?, input.name.trim()))) {
        if by_key.insert(id, i).is_some_and(|other| other != i) {
            return Err(bad(CMD, format!("{}: another variable has the id or name `{}`", study::row("variables", i, name), study::shown(id))));
        }
    }
    let closing_dimensions = closing.iter().enumerate().map(|(i, c)| closing_dimension(i, c, &by_key)).collect::<Result<Vec<_>>>()?;
    Ok(Resolved {
        inputs: inputs_used(&variables, inputs.iter().map(|input| input.id.as_deref()).zip(read.iter().map(Option::as_ref))),
        measures: closing.iter().map(|c| c.id.clone()).collect(),
        study: Study { variables, closing_dimensions },
    })
}

/// A saved study with the sizes its sources give in `s`, whose joints are in `pose`.
fn resolved(s: &Session, record: &ToleranceStudy, pose: Pose) -> Result<Resolved> {
    let mut sources = Sources::of_study(s, pose);
    let nominals = record
        .variables
        .iter()
        .enumerate()
        .map(|(i, v)| sources.nominal(&v.nominal).map_err(|e| bad(CMD, format!("{}: {}", study::row("variables", i, &v.name), e.why))))
        .collect::<Result<Vec<_>>>()?;
    let study = record.study(&nominals).map_err(|e| invalid(CMD, e))?;
    Ok(Resolved {
        inputs: inputs_used(&study.variables, record.variables.iter().map(|v| (Some(v.id.as_str()), (!v.nominal.is_typed()).then_some(&v.nominal)))),
        measures: record.measures.iter().map(|m| Some(m.id.clone())).collect(),
        study,
    })
}

fn evaluate(s: &mut Session, p: &Value) -> Result<Value> {
    let params: ToleranceStudyParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, format!("invalid parameters: {e}")))?;
    let mut state = State::default();
    let (record, case, resolved) = match (&params.study, &params.variables, &params.closing_dimensions, &params.case) {
        (Some(key), None, None, None) => {
            let record = saved(s, key, CMD)?;
            let place = format!("study `{}`", record.name);
            (Some(record), None, resolved(s, record, Pose::Designed).map_err(|e| at_place(e, &place, CMD))?)
        }
        (Some(key), None, None, Some(case)) => {
            let record = saved(s, key, CMD)?;
            let case = super::tolerance_study_cases::case(record, case, CMD)?;
            let in_case = record.in_case(case);
            let place = format!("study `{}`, case `{}`", record.name, case.name);
            // The configuration is the copy's: the row the case is in.
            let read = |s: &Session| Ok((resolved(s, &in_case, case.pose.clone())?, configuration(s)));
            let (at, (resolved, row)) = on_copy(s, case, CMD, read).map_err(|e| at_place(e, &place, CMD))?;
            state = at;
            (Some(record), Some((case, row)), resolved)
        }
        (None, Some(variables), Some(closing), None) => (None, None, given(s, variables, closing)?),
        _ => return Err(bad(CMD, "give a saved `study`, perhaps with a `case`, or `variables` and `closing_dimensions`")),
    };
    let study = &resolved.study;
    let results = study::evaluate(study).map_err(refused)?;
    let reply = ToleranceStudyReply {
        study: record.map(|r| r.id),
        name: record.map(|r| r.name.clone()),
        case: case.as_ref().map(|(case, _)| super::tolerance_study_cases::named(case)),
        joints: state.joints,
        errors: state.errors,
        configuration: case.map_or_else(|| configuration(s), |(_, row)| row),
        method: StudyMethod::WorstCase,
        calculation_version: CALCULATION_VERSION,
        input_checksum: checksum(&resolved)?,
        satisfied: results.iter().all(|r| r.violations.is_empty()),
        closing_dimensions: study.closing_dimensions.iter().zip(&results).map(|(d, r)| report(d, r, &study.variables)).collect(),
        inputs: resolved.inputs,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Internal(CMD.to_string(), e.to_string()))
}

/// The row of the configuration table `s`'s design is in, while it still matches it.
fn configuration(s: &Session) -> Option<StudyConfiguration> {
    let row = s.doc.configs.active_row().filter(|_| s.doc.configuration_matches())?;
    Some(StudyConfiguration { id: row.id, name: row.name.clone() })
}
