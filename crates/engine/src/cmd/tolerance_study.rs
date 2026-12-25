//! Tolerance studies (`tolerance.study.evaluate`, #36586): the nominal value and the worst case of
//! closing dimensions, checked against both limits of their requirements.
//!
//! Reads the request and writes the reply. The types and the check are
//! [`solidcraft_feature_tolerance::study`]'s. A further kind of equation adds a variant to
//! `StudyEquationInput` and an arm to [`equation`].
//!
//! Each variable has a process that says how its production spreads (#36588). It gives the reply its
//! `spread` and changes nothing about the worst case or `satisfied`. Neither do `shared_effects` (#36592),
//! which say what variables vary by together, a process's drift, or the `planning_factor` (#36609),
//! which adds a `planning` range beside the spread.

use std::collections::BTreeMap;

use cad_geom::process_spread::ProcessKind;
use serde_json::Value;
use solidcraft_feature_tolerance::study::{
    self, ActsOn, BoundedShape, Cause, ClosingDimension, ClosingResult, ClosingSpread, Drift, Equation, Limit, Limits, Linear,
    MAX_CLOSING_DIMENSIONS, MAX_VARIABLES, NormalWidth, Process, RANGE_SIGMAS, Requirement, Shape, SharedEffect, Study, StudyRefusal, Term, Variable,
    Violation, equation::MAX_TERMS,
};

use super::CommandSpec;
use crate::params::bad;
use crate::schema::tolerance_study::{
    StudyBoundedShape, StudyCause, StudyClosingInput, StudyClosingReport, StudyContribution, StudyEquationInput, StudyFailures, StudyOutsideLimits,
    StudyPlanningReport, StudyProcessInput, StudyProcessKind, StudyProcessReport, StudyProcessShape, StudyProcessSource, StudyRequirement,
    StudyRequirementLimit, StudySharedEffectInput, StudySpreadReport, StudyVariableInput, StudyVariableLimit, StudyVarianceShare, StudyViolation,
    ToleranceStudyParams, ToleranceStudyReply,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CMD: &str = "tolerance.study.evaluate";

/// The command a refusal of the study's rows names: whichever one is reading it, which the engine
/// fills in for an empty name.
const READER: &str = "";

/// `sigma_level` when the request gives none.
const DEFAULT_LEVEL: f64 = 3.0;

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
    "variables: [{name, nominal: mm, tolerance?: ±mm | plus?/minus?: mm with sign (default 0), process?: process, draw_number?: integer (for tolerance.study.simulate)}] (1..=256), closing_dimensions: [{name, equation: {kind: linear, terms: [{variable: name, coefficient?: +1|-1|number (default 1)}]}, requirement?: {min?: mm, max?: mm}}] (1..=64), default_process?: process, shared_effects?: [{name, std_dev: mm, acts_on: [{variable: name, factor?: number (default 1)}]}], each part of the spread of the normal variables it acts on, planning_factor?: 1..=10; process: {kind: from_limits, shape?: normal|uniform|triangular, sigma_level?: number (default 3), drift?: mm | shift_share?: 0..=1} (default) | {kind: normal, mean_offset?: mm, std_dev: mm | cp: number, drift?: mm} | {kind: bounded, shape?: uniform|triangular, lower: mm, upper: mm} | {kind: limits_only}. Reaching a limit meets it. A variable in several terms is one dimension. Refusals name the row. \
     → satisfied, closing_dimensions: [{name, nominal, min, max, requirement?, satisfied?, violations: [{limit: min|max, required, actual, by, nominal_outside, causes: [{variable, at: lower|upper, size, shift}]}], contributions: [{variable, sensitivity, to_min, to_max}], spread?: {mean_min, mean_max, drift?, std_dev, range_std_devs, min, max, all_normal, limits_only, variance_shares: [{variable | shared_effect, share}], effective_count?, failures?: {below_ppm, above_ppm, outside_ppm}}, planning?: {factor, allowance, min, max, wider_than_worst_case}}], processes: [{variable, source: variable|study|default, from_limits, distribution?, mean?, drift?, std_dev?, lower?, upper?, outside_limits?: {below_ppm, above_ppm}}]",
)];

pub(super) fn refused(why: StudyRefusal) -> EngineError {
    bad(READER, why.to_string())
}

/// `default` is the study's process, for a variable without its own.
fn variable(index: usize, input: &StudyVariableInput, default: Option<&StudyProcessInput>) -> Result<Variable> {
    let name = input.name.trim();
    let refused = |why: &str| bad(READER, format!("{}: {why}", study::row("variables", index, name)));
    let limits = match (input.tolerance, input.plus, input.minus) {
        (Some(t), None, None) if t.is_finite() && t >= 0.0 => Limits::symmetric(t),
        (Some(_), None, None) => return Err(refused("`tolerance` must be finite and >= 0")),
        (Some(_), ..) => return Err(refused("give `tolerance` or `plus`/`minus`, not both")),
        (None, plus, minus) => Limits { lower: minus.unwrap_or(0.0), upper: plus.unwrap_or(0.0) },
    };
    let mut variable = Variable::new(name, input.nominal, limits);
    variable.draw_number = input.draw_number;
    if let Some(input) = input.process.as_ref().or(default) {
        variable.process = process(input).map_err(|why| refused(&format!("`process`: {why}")))?;
        variable.drift = drift(input).map_err(|why| refused(&format!("`process`: {why}")))?;
    }
    Ok(variable)
}

fn drift(input: &StudyProcessInput) -> std::result::Result<Drift, &'static str> {
    match *input {
        StudyProcessInput::FromLimits { drift: Some(_), shift_share: Some(_), .. } => Err("give `drift` or `shift_share`, not both"),
        StudyProcessInput::FromLimits { shift_share: Some(share), .. } => Ok(Drift::Share(share)),
        StudyProcessInput::FromLimits { drift: Some(drift), .. } | StudyProcessInput::Normal { drift: Some(drift), .. } => Ok(Drift::Limit(drift)),
        _ => Ok(Drift::None),
    }
}

fn process(input: &StudyProcessInput) -> std::result::Result<Process, &'static str> {
    Ok(match *input {
        StudyProcessInput::FromLimits { shape, sigma_level, .. } => {
            let shape = match shape {
                Some(StudyProcessShape::Normal) | None => Shape::Normal,
                Some(StudyProcessShape::Uniform) => Shape::Uniform,
                Some(StudyProcessShape::Triangular) => Shape::Triangular,
            };
            if shape != Shape::Normal && sigma_level.is_some() {
                return Err("`sigma_level` is for the shape `normal`");
            }
            Process::FromLimits { shape, sigma_level: sigma_level.unwrap_or(DEFAULT_LEVEL) }
        }
        StudyProcessInput::Normal { mean_offset, std_dev, cp, .. } => Process::Normal {
            mean_offset: mean_offset.unwrap_or(0.0),
            width: match (std_dev, cp) {
                (Some(std_dev), None) => NormalWidth::StdDev(std_dev),
                (None, Some(cp)) => NormalWidth::Cp(cp),
                _ => return Err("give either `std_dev` or `cp`"),
            },
        },
        StudyProcessInput::Bounded { shape, lower, upper } => Process::Bounded {
            shape: match shape {
                Some(StudyBoundedShape::Triangular) => BoundedShape::Triangular,
                Some(StudyBoundedShape::Uniform) | None => BoundedShape::Uniform,
            },
            lower,
            upper,
        },
        StudyProcessInput::LimitsOnly {} => Process::LimitsOnly,
    })
}

/// The process used for each variable, with where it came from.
pub(super) fn process_reports(variables: &[Variable], inputs: &[StudyVariableInput], default: Option<&StudyProcessInput>) -> Vec<StudyProcessReport> {
    let source = |input: &StudyVariableInput| match (&input.process, default) {
        (Some(_), _) => StudyProcessSource::Variable,
        (None, Some(_)) => StudyProcessSource::Study,
        (None, None) => StudyProcessSource::Default,
    };
    variables.iter().zip(inputs).map(|(variable, input)| process_report(variable, source(input))).collect()
}

fn process_report(variable: &Variable, source: StudyProcessSource) -> StudyProcessReport {
    // Refused numbers were refused with the study.
    let spread = variable.spread().ok().flatten();
    StudyProcessReport {
        variable: variable.name.clone(),
        source,
        from_limits: spread.is_some_and(|s| s.from_limits),
        distribution: spread.map(|s| match s.kind {
            ProcessKind::Normal => StudyProcessShape::Normal,
            ProcessKind::Uniform => StudyProcessShape::Uniform,
            ProcessKind::Triangular => StudyProcessShape::Triangular,
        }),
        mean: spread.map(|s| s.mean),
        drift: spread.map(|s| s.drift).filter(|drift| *drift > 0.0),
        std_dev: spread.map(|s| s.sigma),
        lower: spread.and_then(|s| s.ends).map(|e| e.min),
        upper: spread.and_then(|s| s.ends).map(|e| e.max),
        outside_limits: spread
            .and_then(|s| s.outside_limits)
            .map(|(below, above)| StudyOutsideLimits { below_ppm: below * PPM, above_ppm: above * PPM }),
    }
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

fn spread_report(spread: &ClosingSpread, study: &Study) -> StudySpreadReport {
    let name = |index: usize| study.variables.get(index).map(|v| v.name.clone());
    let variables = spread.shares.iter().map(|s| StudyVarianceShare { variable: name(s.variable), shared_effect: None, share: s.share });
    let effects = spread.effect_shares.iter().map(|s| StudyVarianceShare {
        variable: None,
        shared_effect: study.shared_effects.get(s.effect).map(|e| e.name.clone()),
        share: s.share,
    });
    StudySpreadReport {
        mean_min: spread.mean.min,
        mean_max: spread.mean.max,
        drift: (spread.drift > 0.0).then_some(spread.drift),
        std_dev: spread.sigma,
        range_std_devs: RANGE_SIGMAS,
        min: spread.range.min,
        max: spread.range.max,
        all_normal: spread.all_normal,
        limits_only: spread.limits_only.iter().filter_map(|&i| name(i)).collect(),
        variance_shares: variables.chain(effects).collect(),
        effective_count: spread.effective_count,
        failures: spread.failures.map(|f| StudyFailures { below_ppm: f.below * PPM, above_ppm: f.above * PPM, outside_ppm: f.outside * PPM }),
    }
}

fn report(dimension: &ClosingDimension, result: &ClosingResult, study: &Study) -> StudyClosingReport {
    let variables = study.variables.as_slice();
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
        spread: spread.as_ref().map(|s| spread_report(s, study)),
        planning: planning.map(|p| StudyPlanningReport {
            factor: p.factor,
            allowance: p.allowance,
            min: p.range.min,
            max: p.range.max,
            wider_than_worst_case: p.wider_than_worst_case,
        }),
    }
}

/// The study a request describes, for each command that takes one.
pub(super) fn read_study(
    variables: &[StudyVariableInput],
    closing_dimensions: &[StudyClosingInput],
    default: Option<&StudyProcessInput>,
) -> Result<Study> {
    // Before the rows are looked up, so that a huge request costs no more than reading it.
    if variables.len() > MAX_VARIABLES {
        return Err(refused(StudyRefusal::TooManyVariables));
    }
    if closing_dimensions.len() > MAX_CLOSING_DIMENSIONS {
        return Err(refused(StudyRefusal::TooManyClosingDimensions));
    }
    let variables = variables.iter().enumerate().map(|(i, v)| variable(i, v, default)).collect::<Result<Vec<_>>>()?;
    study::check_variables(&variables).map_err(refused)?;
    let by_name: BTreeMap<&str, usize> = variables.iter().enumerate().map(|(i, v)| (v.name.as_str(), i)).collect();
    let closing_dimensions = closing_dimensions.iter().enumerate().map(|(i, c)| closing_dimension(i, c, &by_name)).collect::<Result<Vec<_>>>()?;

    Ok(Study { variables, closing_dimensions, ..Study::default() })
}

/// The study's shared effects, their variables looked up by name.
pub(super) fn read_shared_effects(inputs: &[StudySharedEffectInput], variables: &[Variable]) -> Result<Vec<SharedEffect>> {
    // Before the rows are looked up, as for the variables.
    if inputs.len() > MAX_VARIABLES {
        return Err(refused(StudyRefusal::TooManySources));
    }
    let by_name: BTreeMap<&str, usize> = variables.iter().enumerate().map(|(i, v)| (v.name.as_str(), i)).collect();
    let mut effects = Vec::with_capacity(inputs.len());
    for (index, input) in inputs.iter().enumerate() {
        let name = input.name.trim();
        let row = study::row("shared_effects", index, name);
        if input.acts_on.len() > MAX_VARIABLES {
            return Err(bad(READER, format!("{row}: `acts_on` accepts at most {MAX_VARIABLES} items")));
        }
        let mut acts_on = Vec::with_capacity(input.acts_on.len());
        for (i, acts) in input.acts_on.iter().enumerate() {
            let named = acts.variable.trim();
            let &variable =
                by_name.get(named).ok_or_else(|| bad(READER, format!("{row}: acts_on[{i}]: the study has no variable `{}`", study::shown(named))))?;
            acts_on.push(ActsOn { variable, factor: acts.factor.unwrap_or(1.0) });
        }
        effects.push(SharedEffect { name: name.to_string(), std_dev: input.std_dev, acts_on });
    }
    Ok(effects)
}

fn evaluate(_: &mut Session, p: &Value) -> Result<Value> {
    let params: ToleranceStudyParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, format!("invalid parameters: {e}")))?;
    let mut study = read_study(&params.variables, &params.closing_dimensions, params.default_process.as_ref())?;
    study.shared_effects = read_shared_effects(&params.shared_effects, &study.variables)?;
    study.planning_factor = params.planning_factor;
    let results = study::evaluate(&study).map_err(refused)?;
    let reply = ToleranceStudyReply {
        satisfied: results.iter().all(|r| r.violations.is_empty()),
        closing_dimensions: study.closing_dimensions.iter().zip(&results).map(|(d, r)| report(d, r, &study)).collect(),
        processes: process_reports(&study.variables, &params.variables, params.default_process.as_ref()),
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Internal(CMD.to_string(), e.to_string()))
}
