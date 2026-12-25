//! Tolerance studies (`tolerance.study.evaluate`, #36586): the nominal value and the worst case of
//! closing dimensions, checked against both limits of their requirements.
//!
//! Reads the request and writes the reply. The types and the check are
//! [`solidcraft_feature_tolerance::study`]'s. A further kind of equation adds a variant to
//! `StudyEquationInput` and an arm to [`equation`].

use std::collections::BTreeMap;

use serde_json::Value;
use solidcraft_feature_tolerance::study::{
    self, Amount, Axis, Cause, Chain, ClosingDimension, ClosingRefusal, ClosingResult, Equation, Limit, Limits, Linear, MAX_CLOSING_DIMENSIONS,
    MAX_VARIABLES, Place, Plane, Read, Requirement, Step, Study, StudyRefusal, Term, Undecided, Unit, Variable, Violation,
    equation::{MAX_STEPS, MAX_TERMS},
};

use super::CommandSpec;
use crate::params::bad;
use crate::schema::tolerance_study::{
    StudyAmountInput, StudyAxis, StudyCause, StudyClosingInput, StudyClosingReport, StudyContribution, StudyEquationInput, StudyFound,
    StudyLinearEstimate, StudyPlane, StudyReadInput, StudyRequirement, StudyRequirementLimit, StudyStepInput, StudyTermInput, StudyUndecided,
    StudyUnit, StudyVariableInput, StudyVariableLimit, StudyViolation, ToleranceStudyParams, ToleranceStudyReply,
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
    "variables: [{name, nominal, unit?: mm|deg (default mm), tolerance?: ± | plus?/minus?: with sign (default 0)}] (1..=256), closing_dimensions: [{name, equation: {kind: linear, terms: [{variable: name, coefficient?: +1|-1|number (default 1)}]} | {kind: chain, plane?: xy|yz|zx (refuses a step out of it), steps: [{move: {x?, y?, z?: amount}} | {turn: {about: x|y|z, by: amount}}] (1..=256, each seen from where the ones before led; amount: mm or degrees | {variable, coefficient?}), read: distance | {along: [x,y,z]}}, requirement?: {min?: mm, max?: mm}}] (1..=64). Reaching a limit meets it; a limit that is not proved kept is undecided and not met. A variable in several terms or steps is one dimension. Refusals name the row. \
     → satisfied, closing_dimensions: [{name, nominal, min, max (guaranteed), found?: {min, max}, linear_estimate?: {constant, min, max}, requirement?, satisfied?, violations: [{limit: min|max, required, actual, by, nominal_outside, causes: [{variable, at: lower|upper|inside, size, shift}]}], undecided: [{limit, required, found, guaranteed}], contributions: [{variable, sensitivity?: mm per mm or per radian, to_min, to_max, at_min, at_max}]}]",
)];

fn refused(why: StudyRefusal) -> EngineError {
    bad(CMD, why.to_string())
}

fn variable(index: usize, input: &StudyVariableInput) -> Result<Variable> {
    let name = input.name.trim();
    let refused = |why: &str| bad(CMD, format!("{}: {why}", study::row("variables", index, name)));
    let limits = match (input.tolerance, input.plus, input.minus) {
        (Some(t), None, None) if t.is_finite() && t >= 0.0 => Limits::symmetric(t),
        (Some(_), None, None) => return Err(refused("`tolerance` must be finite and >= 0")),
        (Some(_), ..) => return Err(refused("give `tolerance` or `plus`/`minus`, not both")),
        (None, plus, minus) => Limits { lower: minus.unwrap_or(0.0), upper: plus.unwrap_or(0.0) },
    };
    let mut variable = Variable::new(name, input.nominal, limits);
    variable.unit = match input.unit {
        StudyUnit::Mm => Unit::Millimetre,
        StudyUnit::Deg => Unit::Degree,
    };
    Ok(variable)
}

/// A variable looked up by name. `row` names the row that asks for it.
fn term(input: &StudyTermInput, by_name: &BTreeMap<&str, usize>, row: impl Fn() -> String) -> Result<Term> {
    let name = input.variable.trim();
    let &variable = by_name.get(name).ok_or_else(|| bad(CMD, format!("{}: the study has no variable `{}`", row(), study::shown(name))))?;
    Ok(Term { variable, coefficient: input.coefficient.unwrap_or(1.0) })
}

/// A step of a chain with its variables looked up by name.
fn step(index: usize, input: &StudyStepInput, by_name: &BTreeMap<&str, usize>, row: &str) -> Result<Step> {
    let amount = |input: &StudyAmountInput| match input {
        StudyAmountInput::Fixed(size) => Ok(Amount::Fixed(*size)),
        StudyAmountInput::Variable(input) => term(input, by_name, || format!("{row}: steps[{index}]")).map(Amount::Variable),
    };
    Ok(match input {
        StudyStepInput::Move(by) => {
            let along = |input: &Option<StudyAmountInput>| input.as_ref().map(amount).transpose();
            Step::Move([along(&by.x)?, along(&by.y)?, along(&by.z)?])
        }
        StudyStepInput::Turn(turn) => Step::Turn {
            about: match turn.about {
                StudyAxis::X => Axis::X,
                StudyAxis::Y => Axis::Y,
                StudyAxis::Z => Axis::Z,
            },
            by: amount(&turn.by)?,
        },
    })
}

/// The equation with its variables looked up by name. `row` names the closing dimension.
fn equation(input: &StudyEquationInput, by_name: &BTreeMap<&str, usize>, row: &str) -> Result<Equation> {
    match input {
        StudyEquationInput::Linear { terms } => {
            if terms.len() > MAX_TERMS {
                return Err(bad(CMD, format!("{row}: `terms` accepts at most {MAX_TERMS} items")));
            }
            let found = terms.iter().enumerate().map(|(i, t)| term(t, by_name, || format!("{row}: terms[{i}]"))).collect::<Result<_>>()?;
            Ok(Equation::Linear(Linear { terms: found }))
        }
        StudyEquationInput::Chain { plane, steps, read } => {
            if steps.len() > MAX_STEPS {
                return Err(bad(CMD, format!("{row}: {}", ClosingRefusal::TooManySteps)));
            }
            let steps = steps.iter().enumerate().map(|(i, s)| step(i, s, by_name, row)).collect::<Result<_>>()?;
            let plane = plane.map(|plane| match plane {
                StudyPlane::Xy => Plane::Xy,
                StudyPlane::Yz => Plane::Yz,
                StudyPlane::Zx => Plane::Zx,
            });
            let read = match *read {
                StudyReadInput::Distance => Read::Distance,
                StudyReadInput::Along(direction) => Read::Along(direction),
            };
            Ok(Equation::Chain(Chain { plane, steps, read }))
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
            Place::At(Limit::Lower) => StudyVariableLimit::Lower,
            Place::At(Limit::Upper) => StudyVariableLimit::Upper,
            Place::Inside(_) => StudyVariableLimit::Inside,
        },
        size: variable.size(cause.at),
        shift: cause.shift,
    })
}

fn requirement_limit(limit: Limit) -> StudyRequirementLimit {
    match limit {
        Limit::Lower => StudyRequirementLimit::Min,
        Limit::Upper => StudyRequirementLimit::Max,
    }
}

fn undecided(open: &Undecided) -> StudyUndecided {
    StudyUndecided { limit: requirement_limit(open.limit), required: open.required, found: open.found, guaranteed: open.guaranteed }
}

fn violation(v: &Violation, variables: &[Variable]) -> StudyViolation {
    StudyViolation {
        limit: requirement_limit(v.limit),
        required: v.required,
        actual: v.actual,
        by: v.by,
        nominal_outside: v.nominal_outside,
        causes: v.causes.iter().filter_map(|c| cause(c, variables)).collect(),
    }
}

fn report(dimension: &ClosingDimension, result: &ClosingResult, variables: &[Variable]) -> StudyClosingReport {
    let ClosingResult { closing, violations, undecided: open } = result;
    StudyClosingReport {
        name: dimension.name.clone(),
        nominal: closing.nominal,
        min: closing.range.min,
        max: closing.range.max,
        found: matches!(dimension.equation, Equation::Chain(_)).then_some(StudyFound { min: closing.found.min, max: closing.found.max }),
        linear_estimate: closing.estimate.map(|e| StudyLinearEstimate { constant: e.constant, min: e.range.min, max: e.range.max }),
        requirement: dimension.requirement.map(|r| StudyRequirement { min: r.min, max: r.max }),
        satisfied: dimension.requirement.map(|_| result.satisfied()),
        violations: violations.iter().map(|v| violation(v, variables)).collect(),
        undecided: open.iter().map(undecided).collect(),
        contributions: closing
            .influences
            .iter()
            .filter_map(|i| {
                let variable = variables.get(i.variable)?;
                Some(StudyContribution {
                    variable: variable.name.clone(),
                    sensitivity: i.sensitivity,
                    to_min: i.to_min,
                    to_max: i.to_max,
                    at_min: variable.size(i.min_at),
                    at_max: variable.size(i.max_at),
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
        satisfied: results.iter().all(ClosingResult::satisfied),
        closing_dimensions: study.closing_dimensions.iter().zip(&results).map(|(d, r)| report(d, r, &study.variables)).collect(),
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Internal(CMD.to_string(), e.to_string()))
}
