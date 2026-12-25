//! Tolerance studies (`tolerance.study.evaluate`, #36586): the nominal value and the worst case of
//! closing dimensions, checked against both limits of their requirements.
//!
//! Reads the request and writes the reply. The types and the check are
//! [`solidcraft_feature_tolerance::study`]'s. A further kind of equation adds a variant to
//! `StudyEquationInput` and an arm to [`equation`].
//!
//! A variable may also say how its production spreads (#36588). That adds a `spread` to the reply and
//! changes nothing about the worst case or `satisfied`. Neither do `shared_effects` (#36592), which say
//! which variables vary together, a `shift_share`, by which a mean drifts, and the `planning_factor`
//! (#36609), which adds a `planning` range beside the spread.

use std::collections::BTreeMap;

use cad_geom::process_spread::ProcessKind;
use serde_json::Value;
use solidcraft_feature_tolerance::study::{
    self, Cause, ClosingDimension, ClosingResult, ClosingSpread, Equation, Limit, Limits, Linear, MAX_CLOSING_DIMENSIONS, MAX_SHARED_EFFECTS,
    MAX_VARIABLES, NormalSpread, Process, RANGE_SIGMAS, Requirement, Shape, SharedEffect, SharedEffectRefusal, Study, StudyRefusal, Term, Variable,
    Violation, equation::MAX_TERMS,
};

use super::CommandSpec;
use crate::params::bad;
use crate::schema::tolerance_study::{
    StudyCause, StudyClosingInput, StudyClosingReport, StudyContribution, StudyEquationInput, StudyFailures, StudyPlanningReport, StudyProcessInput,
    StudyProcessKind, StudyProcessReport, StudyProcessShape, StudyRequirement, StudyRequirementLimit, StudySharedEffectInput, StudySpreadReport,
    StudyVariableInput, StudyVariableLimit, StudyVarianceShare, StudyViolation, ToleranceStudyParams, ToleranceStudyReply,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CMD: &str = "tolerance.study.evaluate";

/// The command a refusal of the study's rows names: whichever one is reading it, which the engine
/// fills in for an empty name.
const READER: &str = "";

/// Parts per million of a share.
pub(super) const PPM: f64 = 1e6;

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
    "variables: [{name, nominal: mm, tolerance?: ±mm | plus?/minus?: mm with sign (default 0), process?: {kind: normal, mean?: mm, sigma?: mm | sigma_level?: number (default 3), shift_share?: 0..=1 (default 0)} | {kind: bounded, shape?: uniform|triangular, min?: mm, max?: mm} | {kind: limits_only} (default)}] (1..=256), closing_dimensions: [{name, equation: {kind: linear, terms: [{variable: name, coefficient?: +1|-1|number (default 1)}]}, requirement?: {min?: mm, max?: mm}}] (1..=64), shared_effects?: [{variables: [name, name, ...], correlation: -1..=1}], for variables with a normal process that vary together; the worst case stays, planning_factor?: 1..=10. Reaching a limit meets it. A variable in several terms is one dimension. Refusals name the row. \
     → satisfied, closing_dimensions: [{name, nominal, min, max, requirement?, satisfied?, violations: [{limit: min|max, required, actual, by, nominal_outside, causes: [{variable, at: lower|upper, size, shift}]}], contributions: [{variable, sensitivity, to_min, to_max}], spread?: {mean_min, mean_max, drift?, sigma, range_sigmas, min, max, all_normal, limits_only, variance_shares: [{variable, share}], failures?: {below_ppm, above_ppm, outside_ppm}}, planning?: {factor, allowance, min, max}}], processes: [{variable, kind, mean, drift?, sigma, min?, max?, from_limits}]",
)];

pub(super) fn refused(why: StudyRefusal) -> EngineError {
    bad(READER, why.to_string())
}

fn variable(index: usize, input: &StudyVariableInput) -> Result<Variable> {
    let name = input.name.trim();
    let refused = |why: &str| bad(READER, format!("{}: {why}", study::row("variables", index, name)));
    let limits = match (input.tolerance, input.plus, input.minus) {
        (Some(t), None, None) if t.is_finite() && t >= 0.0 => Limits::symmetric(t),
        (Some(_), None, None) => return Err(refused("`tolerance` must be finite and >= 0")),
        (Some(_), ..) => return Err(refused("give `tolerance` or `plus`/`minus`, not both")),
        (None, plus, minus) => Limits { lower: minus.unwrap_or(0.0), upper: plus.unwrap_or(0.0) },
    };
    let mut variable = Variable::new(name, input.nominal, limits);
    if let Some(input) = &input.process {
        variable.process = process(input).map_err(|why| refused(&format!("`process`: {why}")))?;
        if let StudyProcessInput::Normal { shift_share: Some(share), .. } = *input {
            variable.shift_share = share;
        }
    }
    Ok(variable)
}

fn process(input: &StudyProcessInput) -> std::result::Result<Process, &'static str> {
    Ok(match *input {
        StudyProcessInput::LimitsOnly {} => Process::LimitsOnly,
        StudyProcessInput::Normal { mean, sigma, sigma_level, .. } => Process::Normal {
            mean,
            spread: match (sigma, sigma_level) {
                (Some(_), Some(_)) => return Err("give `sigma` or `sigma_level`, not both"),
                (Some(sigma), None) => NormalSpread::Sigma(sigma),
                (None, Some(level)) => NormalSpread::Level(level),
                (None, None) => NormalSpread::default(),
            },
        },
        StudyProcessInput::Bounded { shape, min, max } => Process::Bounded {
            shape: match shape {
                Some(StudyProcessShape::Triangular) => Shape::Triangular,
                Some(StudyProcessShape::Uniform) | None => Shape::Uniform,
            },
            min,
            max,
        },
    })
}

/// The numbers the study uses for a variable's process, `None` when only its limits are known.
pub(super) fn process_report(variable: &Variable) -> Option<StudyProcessReport> {
    // Refused numbers were refused with the study.
    let spread = variable.spread().ok()??;
    Some(StudyProcessReport {
        variable: variable.name.clone(),
        kind: match spread.kind {
            ProcessKind::Normal => StudyProcessKind::Normal,
            ProcessKind::Uniform => StudyProcessKind::Uniform,
            ProcessKind::Triangular => StudyProcessKind::Triangular,
        },
        mean: spread.mean,
        drift: (spread.drift > 0.0).then_some(spread.drift),
        sigma: spread.sigma,
        min: spread.ends.map(|e| e.min),
        max: spread.ends.map(|e| e.max),
        from_limits: spread.from_limits,
    })
}

/// The equation with its variables looked up by name. `row` names the closing dimension.
fn equation(input: &StudyEquationInput, by_name: &BTreeMap<&str, usize>, row: &str) -> Result<Equation> {
    match input {
        StudyEquationInput::Linear { terms } => {
            if terms.len() > MAX_TERMS {
                return Err(bad(READER, format!("{row}: `terms` accepts at most {MAX_TERMS} items")));
            }
            let mut found = Vec::with_capacity(terms.len());
            for (i, term) in terms.iter().enumerate() {
                let name = term.variable.trim();
                let &variable =
                    by_name.get(name).ok_or_else(|| bad(READER, format!("{row}: terms[{i}]: the study has no variable `{}`", study::shown(name))))?;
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

fn spread_report(spread: &ClosingSpread, variables: &[Variable]) -> StudySpreadReport {
    let name = |index: usize| variables.get(index).map(|v| v.name.clone());
    StudySpreadReport {
        mean_min: spread.mean.min,
        mean_max: spread.mean.max,
        drift: (spread.drift > 0.0).then_some(spread.drift),
        sigma: spread.sigma,
        range_sigmas: RANGE_SIGMAS,
        min: spread.range.min,
        max: spread.range.max,
        all_normal: spread.all_normal,
        limits_only: spread.limits_only.iter().filter_map(|&i| name(i)).collect(),
        variance_shares: spread.shares.iter().filter_map(|s| Some(StudyVarianceShare { variable: name(s.variable)?, share: s.share })).collect(),
        failures: spread.failures.map(|f| StudyFailures { below_ppm: f.below * PPM, above_ppm: f.above * PPM, outside_ppm: f.outside * PPM }),
    }
}

fn report(dimension: &ClosingDimension, result: &ClosingResult, variables: &[Variable]) -> StudyClosingReport {
    let ClosingResult { closing, violations, spread, planning } = result;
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
        spread: spread.as_ref().map(|s| spread_report(s, variables)),
        planning: planning.map(|p| StudyPlanningReport { factor: p.factor, allowance: p.allowance, min: p.range.min, max: p.range.max }),
    }
}

/// The study a request describes, for each command that takes one.
pub(super) fn read_study(variables: &[StudyVariableInput], closing_dimensions: &[StudyClosingInput]) -> Result<Study> {
    // Before the rows are looked up, so that a huge request costs no more than reading it.
    if variables.len() > MAX_VARIABLES {
        return Err(refused(StudyRefusal::TooManyVariables));
    }
    if closing_dimensions.len() > MAX_CLOSING_DIMENSIONS {
        return Err(refused(StudyRefusal::TooManyClosingDimensions));
    }
    let variables = variables.iter().enumerate().map(|(i, v)| variable(i, v)).collect::<Result<Vec<_>>>()?;
    study::check_variables(&variables).map_err(refused)?;
    let by_name: BTreeMap<&str, usize> = variables.iter().enumerate().map(|(i, v)| (v.name.as_str(), i)).collect();
    let closing_dimensions = closing_dimensions.iter().enumerate().map(|(i, c)| closing_dimension(i, c, &by_name)).collect::<Result<Vec<_>>>()?;

    Ok(Study { variables, closing_dimensions, ..Study::default() })
}

/// The study's variables that vary together, looked up by name.
pub(super) fn read_shared_effects(inputs: &[StudySharedEffectInput], variables: &[Variable]) -> Result<Vec<SharedEffect>> {
    if inputs.len() > MAX_SHARED_EFFECTS {
        return Err(refused(StudyRefusal::TooManySharedEffects));
    }
    let by_name: BTreeMap<&str, usize> = variables.iter().enumerate().map(|(i, v)| (v.name.as_str(), i)).collect();
    let mut effects = Vec::with_capacity(inputs.len());
    for (index, input) in inputs.iter().enumerate() {
        let mut found = std::collections::BTreeSet::new();
        let mut members = Vec::new();
        for (item, name) in input.variables.iter().enumerate() {
            let name = name.trim();
            let &variable = by_name.get(name).ok_or_else(|| {
                bad(READER, format!("shared_effects[{index}]: variables[{item}]: the study has no variable `{}`", study::shown(name)))
            })?;
            // Refused here, so that no list grows longer than the study.
            if !found.insert(variable) {
                let why = SharedEffectRefusal::NamedTwice { item, name: name.to_string() };
                return Err(refused(StudyRefusal::SharedEffect { index, why }));
            }
            members.push(variable);
        }
        effects.push(SharedEffect { variables: members, correlation: input.correlation });
    }
    Ok(effects)
}

fn evaluate(_: &mut Session, p: &Value) -> Result<Value> {
    let params: ToleranceStudyParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, format!("invalid parameters: {e}")))?;
    let mut study = read_study(&params.variables, &params.closing_dimensions)?;
    study.shared_effects = read_shared_effects(&params.shared_effects, &study.variables)?;
    study.planning_factor = params.planning_factor;
    let results = study::evaluate(&study).map_err(refused)?;
    let reply = ToleranceStudyReply {
        satisfied: results.iter().all(|r| r.violations.is_empty()),
        closing_dimensions: study.closing_dimensions.iter().zip(&results).map(|(d, r)| report(d, r, &study.variables)).collect(),
        processes: study.variables.iter().filter_map(process_report).collect(),
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Internal(CMD.to_string(), e.to_string()))
}
