//! Tolerance studies (`tolerance.study.evaluate`, #36586): the nominal value and the worst case of
//! closing dimensions, checked against both limits of their requirements.
//!
//! Reads the request and writes the reply. The types and the check are
//! [`solidcraft_feature_tolerance::study`]'s. A further kind of equation adds a variant to
//! `StudyEquationInput` and an arm to [`equation`].

use std::collections::BTreeMap;

use serde_json::Value;
use solidcraft_feature_tolerance::study::{
    self, Cause, ClosingDimension, ClosingResult, Equation, Limit, Limits, Linear, MAX_CLOSING_DIMENSIONS, MAX_VARIABLES, Requirement, Study,
    StudyRefusal, Term, Variable, Violation, equation::MAX_TERMS,
};

use super::CommandSpec;
use crate::params::bad;
use crate::schema::tolerance_study::{
    StudyCause, StudyClosingInput, StudyClosingReport, StudyContribution, StudyEquationInput, StudyRequirement, StudyRequirementLimit,
    StudyVariableInput, StudyVariableLimit, StudyViolation, ToleranceStudyParams, ToleranceStudyReply,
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
    "variables: [{name, nominal: mm, tolerance?: ±mm | plus?/minus?: mm with sign (default 0)}] (1..=256), closing_dimensions: [{name, equation: {kind: linear, terms: [{variable: name, coefficient?: +1|-1|number (default 1)}]}, requirement?: {min?: mm, max?: mm}}] (1..=64). Reaching a limit meets it. A variable in several terms is one dimension. Refusals name the row. \
     → satisfied, closing_dimensions: [{name, nominal, min, max, requirement?, satisfied?, violations: [{limit: min|max, required, actual, by, nominal_outside, causes: [{variable, at: lower|upper, size, shift}]}], contributions: [{variable, sensitivity, to_min, to_max}]}]",
)];

fn refused(why: StudyRefusal) -> EngineError {
    bad(CMD, why.to_string())
}

fn variable(index: usize, input: &StudyVariableInput) -> Result<Variable> {
    let name = input.name.trim();
    let limits = match (input.tolerance, input.plus, input.minus) {
        (Some(t), None, None) if t.is_finite() && t >= 0.0 => Limits::symmetric(t),
        (Some(_), None, None) => return Err(bad(CMD, format!("variables[{index}] (`{name}`): `tolerance` must be finite and >= 0"))),
        (Some(_), ..) => return Err(bad(CMD, format!("variables[{index}] (`{name}`): give `tolerance` or `plus`/`minus`, not both"))),
        (None, plus, minus) => Limits { lower: minus.unwrap_or(0.0), upper: plus.unwrap_or(0.0) },
    };
    Ok(Variable::new(name, input.nominal, limits))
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
                    by_name.get(name).ok_or_else(|| bad(CMD, format!("{row}: terms[{i}]: the study has no variable `{}`", clipped(name))))?;
                found.push(Term { variable, coefficient: term.coefficient.unwrap_or(1.0) });
            }
            Ok(Equation::Linear(Linear { terms: found }))
        }
    }
}

/// A name as a message shows it, however long the request made it.
fn clipped(name: &str) -> String {
    name.chars().take(study::MAX_NAME).collect()
}

fn closing_dimension(index: usize, input: &StudyClosingInput, by_name: &BTreeMap<&str, usize>) -> Result<ClosingDimension> {
    let name = input.name.trim();
    let row = format!("closing_dimensions[{index}] (`{}`)", clipped(name));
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

fn evaluate(_: &mut Session, p: &Value) -> Result<Value> {
    let params: ToleranceStudyParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, format!("invalid parameters: {e}")))?;
    // Before the rows are looked up, so that a huge request costs no more than reading it.
    if params.variables.len() > MAX_VARIABLES {
        return Err(refused(StudyRefusal::TooManyVariables));
    }
    if params.closing_dimensions.len() > MAX_CLOSING_DIMENSIONS {
        return Err(refused(StudyRefusal::TooManyClosingDimensions));
    }
    let variables = params.variables.iter().enumerate().map(|(i, v)| variable(i, v)).collect::<Result<Vec<_>>>()?;
    study::check_variables(&variables).map_err(refused)?;
    let by_name: BTreeMap<&str, usize> = variables.iter().enumerate().map(|(i, v)| (v.name.as_str(), i)).collect();
    let closing_dimensions =
        params.closing_dimensions.iter().enumerate().map(|(i, c)| closing_dimension(i, c, &by_name)).collect::<Result<Vec<_>>>()?;

    let study = Study { variables, closing_dimensions };
    let results = study::evaluate(&study).map_err(refused)?;
    let reply = ToleranceStudyReply {
        satisfied: results.iter().all(|r| r.violations.is_empty()),
        closing_dimensions: study.closing_dimensions.iter().zip(&results).map(|(d, r)| report(d, r, &study.variables)).collect(),
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Internal(CMD.to_string(), e.to_string()))
}
