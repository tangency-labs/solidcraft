//! Tolerance studies (`tolerance.study.evaluate`, #36586): the nominal value and the worst case of
//! measures (closing dimensions), checked against both limits of their requirements.
//!
//! Reads the definition, evaluates its expressions and writes the reply. The calculation and the
//! check are [`solidcraft_feature_tolerance::study`]'s, which knows variables by their place; ids
//! stay here. A further kind of equation is a field of `StudyEquationInput` and a case of
//! [`equation`].
//!
//! Each variable has a process that says how its production spreads (#36588). It gives the reply its
//! `prediction` and changes nothing about the worst case or `satisfied`. Neither do `shared_effects`
//! (#36592), which say what variables vary by together, a process's drift, or the `planning_factor`
//! (#36609), which adds a `planning` range beside the prediction.

use std::collections::BTreeMap;

use cad_geom::process_spread::ProcessKind;
use serde_json::Value;
use solidcraft_doc::DocError;
use solidcraft_doc::expr::{self, Kind, Value as ParameterValue};
use solidcraft_feature_tolerance::study::simulation::draw_number;
use solidcraft_feature_tolerance::study::{
    self, ActsOn, BoundedShape, Cause, Check, ClosingDimension, ClosingResult, ClosingSpread, Drift, Equation, Limit, Limits, Linear,
    MAX_CLOSING_DIMENSIONS, MAX_NAME, MAX_SHARED_EFFECTS, MAX_VARIABLES, NormalWidth, Process, RANGE_SIGMAS, Requirement, Shape, SharedEffect,
    Status, Study, StudyRefusal, Term, Variable, Violation, equation::MAX_TERMS,
};

use super::CommandSpec;
use crate::params::bad;
use crate::schema::tolerance_study::{
    StudyBoundedInput, StudyBoundedShape, StudyCause, StudyContribution, StudyDefinition, StudyEquationInput, StudyExpectedOutside,
    StudyFromLimitsInput, StudyLimit, StudyLimitPair, StudyLimitsInput, StudyMeasureInput, StudyMeasureReport, StudyNominalInput, StudyNormalInput,
    StudyOutsideLimits, StudyPlanning, StudyPrediction, StudyProcessInput, StudyProcessReport, StudyProcessShape, StudyProcessSource, StudyRange,
    StudySharedEffectInput, StudySides, StudyStatus, StudyTarget, StudyVariableInput, StudyVarianceShare, StudyViolation, ToleranceStudyParams,
    ToleranceStudyReply,
};
use crate::schema::tolerance_study::{StudyCentre, StudyDriftContribution, StudyFailureBasis};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CMD: &str = "tolerance.study.evaluate";
/// The command a refusal of the definition names: whichever one is reading it, which the engine fills
/// in for an empty name.
const READER: &str = "";
/// `sigma_level` when the request gives none.
const DEFAULT_LEVEL: f64 = 3.0;
/// Parts per million of a share.
pub(super) const PPM: f64 = 1e6;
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
    "definition: {name?, variables: [{id, name?, nominal: {expression: \"30 mm\"|parameter|formula}, limits: {deviations: {lower, upper}}|{sizes: {lower, upper}}|\"exact\", process?, draw_number?: integer, for tolerance.study.simulate}] (1..=256), measures: [{id, name?, equation: {linear: [{variable: id, factor}] (1..=256), constant?: length}, requirement?: {lower?, upper?, target?}, reading?: diametral|radial}] (1..=64), default_process?, shared_effects?: [{name, std_dev, acts_on: [{variable: id, factor}]}], each part of the spread of the normal variables it acts on, planning_factor?: 1..=10}. process: {from_limits: {shape?: normal|uniform|triangular, sigma_level?: number (default 3), drift? | shift_share?: 0..=1}} (default) | {normal: {mean_offset?, std_dev | cp: number, drift?}} | {bounded: {shape?: uniform|triangular, lower, upper}} | \"limits_only\". Lengths are expressions with a unit. A positive factor opens the gap. Reaching a limit meets it. Refusals name the row or measure. \
     → name?, satisfied, measures: [{id, name, reading?, nominal, worst_case: {lower, upper}, required: {lower?, upper?}, margins: {lower?, upper?}, target?: {value, distance}, status: met|at_limit|violated|open, violations: [{limit: lower|upper, required, actual, by, nominal_outside, causes: [{variable, name, at, size, shift}]}], contributions: [{variable, name, factor, nominal, size_at_lower, size_at_upper, to_lower, to_upper}], prediction?: {mean: {lower, upper}, drift?, std_dev, std_devs, range: {lower, upper}, all_normal, limits_only, variance_shares: [{variable, name, share} | {shared_effect, share}], effective_count?, expected_outside?: {below_ppm, above_ppm, outside_ppm}}, planning?: {factor, allowance, range: {lower, upper}, wider_than_worst_case}}], processes: [{variable, name, source: variable|study|default, from_limits, distribution?, mean?, drift?, std_dev?, ends?: {lower, upper}, outside_limits?: {below_ppm, above_ppm}}], in mm",
)];

pub(super) fn refused(why: StudyRefusal) -> EngineError {
    bad(READER, why.to_string())
}

/// The design's parameters as they are now, read when the first expression names one.
pub(super) struct Lengths<'a> {
    session: &'a Session,
    parameters: Option<(BTreeMap<String, ParameterValue>, BTreeMap<String, String>)>,
}

impl<'a> Lengths<'a> {
    pub(super) fn of(session: &'a Session) -> Self {
        Self { session, parameters: None }
    }

    /// The length in mm that `text` stands for, or why it is none.
    fn read(&mut self, text: &str) -> std::result::Result<f64, String> {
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
        let length = value.and_then(|v| v.to_kind(Kind::Length)).map_err(|e| e.to_string())?;
        if length.is_finite() { Ok(length) } else { Err("must be finite".into()) }
    }
}

/// The name a row goes by: its own, or its id.
fn name<'a>(id: &'a str, name: Option<&'a String>) -> &'a str {
    name.map_or(id, String::as_str).trim()
}

/// Checks an id's text and that `seen` has none like it, then notes its place.
fn note_id<'a>(id: &'a str, index: usize, row: &str, seen: &mut BTreeMap<&'a str, usize>) -> Result<()> {
    if id.trim().is_empty() || id.chars().nth(MAX_NAME).is_some() {
        return Err(bad(READER, format!("{row}: `id` must have 1 to {MAX_NAME} characters")));
    }
    if seen.insert(id, index).is_some() {
        return Err(bad(READER, format!("{row}: another one has the id `{id}`")));
    }
    Ok(())
}

/// `default` is the study's process, for a variable without its own.
fn variable(input: &StudyVariableInput, default: Option<&StudyProcessInput>, row: &str, lengths: &mut Lengths) -> Result<Variable> {
    let mut length = |field: &str, text: &str| lengths.read(text).map_err(|why| bad(READER, format!("{row}: `{field}`: {why}")));
    let StudyNominalInput::Expression(text) = &input.nominal;
    let nominal = length("nominal", text)?;
    let limits = match &input.limits {
        StudyLimitsInput::Exact => Limits::default(),
        StudyLimitsInput::Deviations(StudyLimitPair { lower, upper }) => {
            Limits { lower: length("limits.deviations.lower", lower)?, upper: length("limits.deviations.upper", upper)? }
        }
        StudyLimitsInput::Sizes(StudyLimitPair { lower, upper }) => {
            let (lower, upper) = (length("limits.sizes.lower", lower)?, length("limits.sizes.upper", upper)?);
            // Said here in sizes: the check below would name the deviations.
            if lower > upper {
                return Err(bad(READER, format!("{row}: the smallest size ({lower}) must be <= the largest size ({upper})")));
            }
            Limits { lower: lower - nominal, upper: upper - nominal }
        }
    };
    let mut variable = Variable::new(name(&input.id, input.name.as_ref()), nominal, limits);
    if let Some(input) = chosen_process(input, default) {
        variable.process = process(input, row, lengths)?;
        variable.drift = drift(input, row, lengths)?;
    }
    variable.centre = match input.centre {
        None => study::Centre::AsGiven,
        Some(StudyCentre::Overall) => study::Centre::Overall,
        Some(StudyCentre::LongTermLow) => study::Centre::LongTermLow,
        Some(StudyCentre::LongTermHigh) => study::Centre::LongTermHigh,
    };
    variable.draw_number = Some(input.draw_number.unwrap_or_else(|| draw_number(&input.id)));
    Ok(variable)
}

/// The process a variable goes by, `None` for the one assumed from its limits. The study's is not for
/// an exact size, which does not vary and has no capability.
fn chosen_process<'a>(input: &'a StudyVariableInput, default: Option<&'a StudyProcessInput>) -> Option<&'a StudyProcessInput> {
    input.process.as_ref().or(if matches!(input.limits, StudyLimitsInput::Exact) { None } else { default })
}

/// How far the mean of a process may move.
fn drift(input: &StudyProcessInput, row: &str, lengths: &mut Lengths) -> Result<Drift> {
    let (kind, drift) = match input {
        StudyProcessInput::FromLimits(StudyFromLimitsInput { drift: Some(_), shift_share: Some(_), .. }) => {
            return Err(bad(READER, format!("{row}: `process`: give `drift` or `shift_share`, not both")));
        }
        StudyProcessInput::FromLimits(StudyFromLimitsInput { shift_share: Some(share), .. }) => return Ok(Drift::Share(*share)),
        StudyProcessInput::FromLimits(StudyFromLimitsInput { drift, .. }) => ("from_limits", drift),
        StudyProcessInput::Normal(StudyNormalInput { drift, .. }) => ("normal", drift),
        StudyProcessInput::Bounded(_) | StudyProcessInput::LimitsOnly => return Ok(Drift::None),
    };
    let Some(text) = drift else { return Ok(Drift::None) };
    lengths.read(text).map(Drift::Limit).map_err(|why| bad(READER, format!("{row}: `process.{kind}.drift`: {why}")))
}

fn process(input: &StudyProcessInput, row: &str, lengths: &mut Lengths) -> Result<Process> {
    let mut length = |field: &str, text: &str| lengths.read(text).map_err(|why| bad(READER, format!("{row}: `process.{field}`: {why}")));
    let refused = |why: &str| bad(READER, format!("{row}: `process`: {why}"));
    Ok(match input {
        StudyProcessInput::FromLimits(StudyFromLimitsInput { shape, sigma_level, .. }) => {
            let shape = match shape {
                Some(StudyProcessShape::Normal) | None => Shape::Normal,
                Some(StudyProcessShape::Uniform) => Shape::Uniform,
                Some(StudyProcessShape::Triangular) => Shape::Triangular,
            };
            if shape != Shape::Normal && sigma_level.is_some() {
                return Err(refused("`sigma_level` is for the shape `normal`"));
            }
            Process::FromLimits { shape, sigma_level: sigma_level.unwrap_or(DEFAULT_LEVEL) }
        }
        StudyProcessInput::Normal(StudyNormalInput { mean_offset, std_dev, cp, .. }) => Process::Normal {
            mean_offset: mean_offset.as_ref().map_or(Ok(0.0), |text| length("normal.mean_offset", text))?,
            width: match (std_dev, cp) {
                (Some(text), None) => NormalWidth::StdDev(length("normal.std_dev", text)?),
                (None, Some(cp)) => NormalWidth::Cp(*cp),
                _ => return Err(refused("give either `std_dev` or `cp`")),
            },
        },
        StudyProcessInput::Bounded(StudyBoundedInput { shape, lower, upper }) => Process::Bounded {
            shape: match shape {
                Some(StudyBoundedShape::Triangular) => BoundedShape::Triangular,
                Some(StudyBoundedShape::Uniform) | None => BoundedShape::Uniform,
            },
            lower: length("bounded.lower", lower)?,
            upper: length("bounded.upper", upper)?,
        },
        StudyProcessInput::LimitsOnly => Process::LimitsOnly,
    })
}

/// The equation with its variables looked up by id. `measure` names the measure.
fn equation(input: &StudyEquationInput, ids: &BTreeMap<&str, usize>, measure: &str, lengths: &mut Lengths) -> Result<Equation> {
    if input.linear.len() > MAX_TERMS {
        return Err(bad(READER, format!("{measure}: the equation accepts at most {MAX_TERMS} rows")));
    }
    let mut terms = Vec::with_capacity(input.linear.len());
    for (i, term) in input.linear.iter().enumerate() {
        let id = term.variable.as_str();
        let &variable = ids.get(id).ok_or_else(|| {
            bad(READER, format!("{measure}, row {}: variable `{}` is not defined in this study", i.saturating_add(1), study::shown(id)))
        })?;
        terms.push(Term { variable, coefficient: term.factor });
    }
    let constant = match &input.constant {
        Some(text) => lengths.read(text).map_err(|why| bad(READER, format!("{measure}: `constant`: {why}")))?,
        None => 0.0,
    };
    Ok(Equation::Linear(Linear { terms, constant }))
}

/// A measure to evaluate and its target.
fn measure(index: usize, input: &StudyMeasureInput, ids: &BTreeMap<&str, usize>, lengths: &mut Lengths) -> Result<(ClosingDimension, Option<f64>)> {
    let name = name(&input.id, input.name.as_ref());
    let row = study::measure(index, name);
    let equation = equation(&input.equation, ids, &row, lengths)?;
    let (mut requirement, mut target) = (None, None);
    if let Some(input) = &input.requirement {
        let mut length = |field: &str, text: &Option<String>| match text {
            Some(text) => lengths.read(text).map(Some).map_err(|why| bad(READER, format!("{row}: `requirement.{field}`: {why}"))),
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
pub(super) fn read(definition: &StudyDefinition, lengths: &mut Lengths) -> Result<(Study, Vec<Option<f64>>)> {
    // Before the rows are looked up, so that a huge request costs no more than reading it.
    if definition.variables.len() > MAX_VARIABLES {
        return Err(refused(StudyRefusal::TooManyVariables));
    }
    if definition.measures.len() > MAX_CLOSING_DIMENSIONS {
        return Err(refused(StudyRefusal::TooManyClosingDimensions));
    }
    if definition.shared_effects.len() > MAX_SHARED_EFFECTS {
        return Err(refused(StudyRefusal::TooManySharedEffects));
    }
    if let Some(reason) = &definition.planning_reason
        && (definition.planning_factor.is_none()
            || reason.trim().is_empty()
            || reason.chars().nth(MAX_NAME).is_some()
            || reason.contains(char::is_control))
    {
        return Err(bad(READER, format!("`planning_reason` needs a planning factor and 1 to {MAX_NAME} printable characters")));
    }
    let mut ids = BTreeMap::new();
    let mut variables = Vec::with_capacity(definition.variables.len());
    for (index, input) in definition.variables.iter().enumerate() {
        let row = study::row(index, name(&input.id, input.name.as_ref()));
        note_id(&input.id, index, &row, &mut ids)?;
        variables.push(variable(input, definition.default_process.as_ref(), &row, lengths)?);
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
    let effects = definition.shared_effects.iter().enumerate();
    let mut shared_effects = Vec::new();
    for (index, input) in effects {
        let effect = shared_effect(index, input, &ids, lengths)?;
        if input.random_drift {
            for act in &effect.acts_on {
                if let Some(v) = variables.get(act.variable)
                    && (v.drift != Drift::None || v.centre != study::Centre::AsGiven)
                {
                    let row = study::row(act.variable, &v.name);
                    return Err(bad(
                        READER,
                        format!(
                            "{row}: random drift in {} needs a process without another shift or overall data",
                            study::effect(index, &effect.name)
                        ),
                    ));
                }
            }
        }
        shared_effects.push(effect);
    }
    Ok((Study { variables, closing_dimensions, shared_effects, planning_factor: definition.planning_factor }, targets))
}

/// A shared effect with its variables looked up by id.
fn shared_effect(index: usize, input: &StudySharedEffectInput, ids: &BTreeMap<&str, usize>, lengths: &mut Lengths) -> Result<SharedEffect> {
    let name = input.name.trim();
    let effect = study::effect(index, name);
    if input.acts_on.len() > MAX_VARIABLES {
        return Err(bad(READER, format!("{effect}: `acts_on` accepts at most {MAX_VARIABLES} rows")));
    }
    let std_dev = lengths.read(&input.std_dev).map_err(|why| bad(READER, format!("{effect}: `std_dev`: {why}")))?;
    let mut acts_on = Vec::with_capacity(input.acts_on.len());
    for (i, acts) in input.acts_on.iter().enumerate() {
        let id = acts.variable.as_str();
        let &variable = ids.get(id).ok_or_else(|| {
            bad(READER, format!("{effect}, row {}: variable `{}` is not defined in this study", i.saturating_add(1), study::shown(id)))
        })?;
        acts_on.push(ActsOn { variable, factor: acts.factor });
    }
    Ok(SharedEffect { name: name.to_string(), std_dev, acts_on })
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
pub(super) struct Variables<'a> {
    default_process: Option<&'a StudyProcessInput>,
    inputs: &'a [StudyVariableInput],
    checked: &'a [Variable],
    shared_effects: &'a [SharedEffect],
    definition: &'a StudyDefinition,
}

impl<'a> Variables<'a> {
    pub(super) fn of(definition: &'a StudyDefinition, study: &'a Study) -> Self {
        Self {
            default_process: definition.default_process.as_ref(),
            inputs: &definition.variables,
            checked: &study.variables,
            shared_effects: &study.shared_effects,
            definition,
        }
    }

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

impl Variables<'_> {
    /// The process used for each variable, with where it came from.
    pub(super) fn processes(&self) -> Vec<StudyProcessReport> {
        self.checked.iter().zip(self.inputs).map(|(variable, input)| self.process(variable, input)).collect()
    }

    fn process(&self, variable: &Variable, input: &StudyVariableInput) -> StudyProcessReport {
        // Refused numbers were refused with the study.
        let spread = variable.spread().ok().flatten();
        StudyProcessReport {
            centre: input.centre,
            sigma_level: match variable.process {
                Process::FromLimits { shape: Shape::Normal, sigma_level } => Some(sigma_level),
                _ => None,
            },
            shift_share: match variable.drift {
                Drift::Share(m) => Some(m),
                _ => None,
            },
            variable: input.id.clone(),
            name: variable.name.clone(),
            source: match (&input.process, chosen_process(input, self.default_process)) {
                (Some(_), _) => StudyProcessSource::Variable,
                (None, Some(_)) => StudyProcessSource::Study,
                (None, None) => StudyProcessSource::Default,
            },
            from_limits: spread.is_some_and(|s| s.from_limits),
            distribution: spread.map(|s| match s.kind {
                ProcessKind::Normal => StudyProcessShape::Normal,
                ProcessKind::Uniform => StudyProcessShape::Uniform,
                ProcessKind::Triangular => StudyProcessShape::Triangular,
            }),
            mean: spread.map(|s| s.mean),
            drift: spread.map(|s| s.drift).filter(|drift| *drift > 0.0),
            std_dev: spread.map(|s| s.sigma),
            ends: spread.and_then(|s| s.ends).map(|e| StudyRange { lower: e.min, upper: e.max }),
            outside_limits: spread
                .and_then(|s| s.outside_limits)
                .map(|(below, above)| StudyOutsideLimits { below_ppm: below * PPM, above_ppm: above * PPM }),
        }
    }

    fn prediction(&self, spread: &ClosingSpread) -> StudyPrediction {
        let variance_shares: Vec<_> = spread
            .shares
            .iter()
            .filter_map(|s| {
                let (variable, checked) = self.get(s.variable)?;
                Some(StudyVarianceShare { variable: Some(variable), name: Some(checked.name.clone()), shared_effect: None, share: s.share })
            })
            .chain(spread.effect_shares.iter().filter_map(|s| {
                let shared_effect = Some(self.shared_effects.get(s.effect)?.name.clone());
                Some(StudyVarianceShare { variable: None, name: None, shared_effect, share: s.share })
            }))
            .collect();
        let dominant = variance_shares.iter().filter(|s| s.share > 0.0).reduce(|a, b| if b.share > a.share { b } else { a }).cloned();
        let basis = if spread.estimated {
            StudyFailureBasis::Estimate
        } else if spread.all_normal {
            StudyFailureBasis::Normal
        } else {
            StudyFailureBasis::UpperBound
        };
        StudyPrediction {
            basis,
            dominant,
            shared_sources: !spread.effect_shares.is_empty(),
            independent_std_dev: spread.independent_sigma,
            random_drifts: spread
                .effect_shares
                .iter()
                .filter_map(|s| {
                    let input = self.definition.shared_effects.get(s.effect)?;
                    input.random_drift.then(|| input.name.trim().to_owned())
                })
                .collect(),
            mean: StudyRange { lower: spread.mean.min, upper: spread.mean.max },
            drift: (spread.drift > 0.0).then_some(spread.drift),
            drift_contributions: spread
                .drift_contributions
                .iter()
                .filter_map(|&(i, half_width)| Some(StudyDriftContribution { variable: self.get(i)?.0, half_width }))
                .collect(),
            std_dev: spread.sigma,
            std_devs: RANGE_SIGMAS,
            residual_half_width: spread.residual_half_width,
            range: StudyRange { lower: spread.range.min, upper: spread.range.max },
            all_normal: spread.all_normal,
            limits_only: spread.limits_only.iter().filter_map(|&i| Some(self.get(i)?.0)).collect(),
            variance_shares,
            effective_count: spread.effective_count,
            expected_outside: spread.failures.map(|f| StudyExpectedOutside {
                basis,
                below_ppm: f.below * PPM,
                above_ppm: f.above * PPM,
                outside_ppm: f.outside * PPM,
            }),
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
    let ClosingResult { closing, violations, spread, planning } = result;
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
        prediction: spread.as_ref().map(|s| variables.prediction(s)),
        planning: planning.map(|p| StudyPlanning {
            reason: variables.definition.planning_reason.as_deref().map(str::trim).unwrap_or("User-selected margin on residual RSS only").to_owned(),
            factor: p.factor,
            allowance: p.allowance,
            extra_allowance: p.extra_allowance,
            range: StudyRange { lower: p.range.min, upper: p.range.max },
            wider_than_worst_case: p.wider_than_worst_case,
        }),
    }
}

fn evaluate(s: &mut Session, p: &Value) -> Result<Value> {
    let ToleranceStudyParams { definition } = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, format!("invalid parameters: {e}")))?;
    let (study, targets) = read(&definition, &mut Lengths::of(s))?;
    let results = study::evaluate(&study).map_err(refused)?;
    for (index, ((dimension, target), result)) in study.closing_dimensions.iter().zip(&targets).zip(&results).enumerate() {
        if target.is_some_and(|target| !(result.closing.nominal - target).is_finite()) {
            let why = study::ClosingRefusal::Overflow;
            return Err(refused(StudyRefusal::Closing { index, name: dimension.name.clone(), why }));
        }
    }
    let variables = Variables::of(&definition, &study);
    let reply = ToleranceStudyReply {
        name: definition.name.clone(),
        satisfied: results.iter().all(|r| r.violations.is_empty()),
        measures: definition
            .measures
            .iter()
            .zip(&study.closing_dimensions)
            .zip(targets)
            .zip(&results)
            .map(|(((input, dimension), target), result)| report(input, dimension, target, result, &variables))
            .collect(),
        processes: variables.processes(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Internal(CMD.to_string(), e.to_string()))
}
