//! Tolerance studies at other temperatures (`tolerance.study.temperature`, #36599): closing
//! dimensions of parts that expand, at one shared temperature, at others for single variables or over ranges.
//!
//! Reads the request and writes the reply. The study's rows are read by
//! [`tolerance_study`](super::tolerance_study), the calculation is
//! [`solidcraft_feature_tolerance::study::temperature`]'s.

use std::collections::BTreeMap;

use serde_json::Value;
use solidcraft_feature_tolerance::study::temperature::{
    ClosingAt, DEFAULT_REFERENCE, Expansion, Extreme, Group, MAX_OTHER_TEMPERATURES, OtherTemperature, StudyAt, TemperatureCase, TemperatureRefusal,
    TemperatureUnit, Temperatures, evaluate_at,
};
use solidcraft_feature_tolerance::study::{
    self, ClosingDimension, Limit, MAX_CLOSING_DIMENSIONS, MAX_NAME, MAX_VARIABLES, Study, StudyRefusal, Variable,
};

use super::{CommandSpec, tolerance_study};
use crate::params::bad;
use crate::schema::tolerance_study::{StudyRequirement, StudyRequirementLimit, StudyVariableInput};
use crate::schema::tolerance_study_temperature::{
    StudyAtReference, StudyClosingTemperature, StudyCrossingValue, StudyExpansion, StudyGrowth, StudyTemperature, StudyTemperatureBound,
    StudyTemperatureCrossing, StudyTemperatureExtreme, StudyTemperatureOf, StudyTemperatureSide, StudyTemperatureUnit, StudyVariableTemperature,
    ToleranceStudyTemperatureParams, ToleranceStudyTemperatureReply,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CMD: &str = "tolerance.study.temperature";

const CONTRACT: TypedContract<ToleranceStudyTemperatureParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(
    CMD,
    "Evaluate Tolerance Study at Temperature",
    crate::checked!("tolerance.study.temperature", evaluate),
)
.icon("measure")
.noundo()
.read_only()
.contract(&CONTRACT)
.output(output_schema_for::<ToleranceStudyTemperatureReply>)
.params(
    "variables and closing_dimensions as in tolerance.study.evaluate, each variable with expansion: {per_k: number per kelvin (0.000012 is 12 µm/(m·K)), note?: source} | none; reference_temperature?: {value, unit: C|F|K} (default 20 °C), temperature?: {value, unit} | {from, to, unit} of all other variables (a range warms them together), other_temperatures?: [{variables: [name], temperature}] (one entry's variables warm together, ranges of two entries vary independently). Give temperature, other_temperatures or both. Limits grow with their dimension. Without expansion data a case that differs from the reference temperature is refused. Refusals name the row. \
     → all temperatures in °C: satisfied, reference_temperature, variables: [{name, expansion?, min_temperature, max_temperature, nominal_at_min_temperature, nominal_at_max_temperature}], closing_dimensions: [{name, reference: {nominal, min, max}, bound: proven, min|max: {value, nominal, temperatures: [{variables?, temperature}], growth: [{variable, shift}]}, requirement?, satisfied?, violations, crossings: [{limit: min|max, required, value: worst_case|nominal, variables?, temperature, violated: above|below}]}]",
)];

fn refused(why: impl Into<TemperatureRefusal>) -> EngineError {
    bad(CMD, why.into().to_string())
}

/// A refusal of the rows `tolerance_study` reads, under this command's name.
fn renamed(error: EngineError) -> EngineError {
    match error {
        EngineError::BadParams { msg, .. } => bad(CMD, msg),
        other => other,
    }
}

fn variable(index: usize, input: &StudyVariableInput) -> Result<Variable> {
    let mut variable = tolerance_study::variable(index, input).map_err(renamed)?;
    variable.expansion = match &input.expansion {
        None => None,
        Some(StudyExpansion::None(_)) => Some(Expansion::None),
        Some(StudyExpansion::Typed(typed)) => {
            if typed.note.as_ref().is_some_and(|note| note.chars().nth(MAX_NAME).is_some()) {
                let row = study::row("variables", index, &variable.name);
                return Err(bad(CMD, format!("{row}: `note` must have at most {MAX_NAME} characters")));
            }
            Some(Expansion::PerKelvin(typed.per_k))
        }
    };
    Ok(variable)
}

fn celsius(value: f64, unit: StudyTemperatureUnit) -> f64 {
    let unit = match unit {
        StudyTemperatureUnit::C => TemperatureUnit::Celsius,
        StudyTemperatureUnit::F => TemperatureUnit::Fahrenheit,
        StudyTemperatureUnit::K => TemperatureUnit::Kelvin,
    };
    unit.to_celsius(value)
}

/// `row` names the place in the request.
fn temperatures(input: StudyTemperature, row: &str) -> Result<Temperatures> {
    match (input.value, input.from, input.to) {
        (Some(value), None, None) => Ok(Temperatures::fixed(celsius(value, input.unit))),
        (None, Some(from), Some(to)) => Ok(Temperatures { min: celsius(from, input.unit), max: celsius(to, input.unit) }),
        _ => Err(bad(CMD, format!("{row}: give `value`, or `from` and `to`"))),
    }
}

fn case(params: &ToleranceStudyTemperatureParams, by_name: &BTreeMap<&str, usize>) -> Result<TemperatureCase> {
    let given = params.other_temperatures.as_deref().unwrap_or_default();
    if params.temperature.is_none() && given.is_empty() {
        return Err(bad(CMD, "give `temperature`, `other_temperatures` or both"));
    }
    if given.len() > MAX_OTHER_TEMPERATURES {
        return Err(refused(TemperatureRefusal::TooManyOthers));
    }
    let reference = params.reference_temperature.map_or(DEFAULT_REFERENCE, |t| celsius(t.value, t.unit));
    let shared = params.temperature.map_or(Ok(Temperatures::fixed(reference)), |t| temperatures(t, "`temperature`"))?;
    let mut others = Vec::with_capacity(given.len());
    for (index, entry) in given.iter().enumerate() {
        let row = format!("other_temperatures[{index}]");
        if entry.variables.len() > MAX_VARIABLES {
            return Err(bad(CMD, format!("{row}: `variables` accepts at most {MAX_VARIABLES} items")));
        }
        let find = |name: &String| {
            let name = name.trim();
            by_name.get(name).copied().ok_or_else(|| bad(CMD, format!("{row}: the study has no variable `{}`", study::shown(name))))
        };
        let variables = entry.variables.iter().map(find).collect::<Result<_>>()?;
        others.push(OtherTemperature { variables, temperatures: temperatures(entry.temperature, &row)? });
    }
    Ok(TemperatureCase { reference, shared, others })
}

fn name(variable: usize, study: &Study) -> Option<String> {
    study.variables.get(variable).map(|v| v.name.clone())
}

/// The names of the variables a group stands for; `None` for the shared temperature.
fn names(group: Group, case: &TemperatureCase, study: &Study) -> Option<Vec<String>> {
    match group {
        Group::Shared => None,
        Group::Other(index) => case.others.get(index).map(|o| o.variables.iter().filter_map(|&v| name(v, study)).collect()),
    }
}

fn extreme(extreme: &Extreme, case: &TemperatureCase, study: &Study) -> StudyTemperatureExtreme {
    StudyTemperatureExtreme {
        value: extreme.value,
        nominal: extreme.nominal,
        temperatures: extreme
            .temperatures
            .iter()
            .map(|&(group, temperature)| StudyTemperatureOf { variables: names(group, case, study), temperature })
            .collect(),
        growth: extreme.growth.iter().filter_map(|&(v, shift)| Some(StudyGrowth { variable: name(v, study)?, shift })).collect(),
    }
}

fn closing(dimension: &ClosingDimension, at: &ClosingAt, case: &TemperatureCase, study: &Study) -> StudyClosingTemperature {
    let cold = &at.reference.closing;
    StudyClosingTemperature {
        name: dimension.name.clone(),
        reference: StudyAtReference { nominal: cold.nominal, min: cold.range.min, max: cold.range.max },
        bound: StudyTemperatureBound::Proven,
        min: extreme(&at.min, case, study),
        max: extreme(&at.max, case, study),
        requirement: dimension.requirement.map(|r| StudyRequirement { min: r.min, max: r.max }),
        satisfied: dimension.requirement.map(|_| met(at)),
        violations: [&at.min, &at.max]
            .into_iter()
            .filter_map(|e| e.violation.as_ref().map(|v| tolerance_study::violation(v, &e.variables)))
            .collect(),
        crossings: at
            .crossings
            .iter()
            .map(|c| StudyTemperatureCrossing {
                limit: match c.limit {
                    Limit::Lower => StudyRequirementLimit::Min,
                    Limit::Upper => StudyRequirementLimit::Max,
                },
                required: c.required,
                value: if c.nominal { StudyCrossingValue::Nominal } else { StudyCrossingValue::WorstCase },
                variables: names(c.group, case, study),
                temperature: c.temperature,
                violated: if c.violated_above { StudyTemperatureSide::Above } else { StudyTemperatureSide::Below },
            })
            .collect(),
    }
}

fn met(at: &ClosingAt) -> bool {
    at.min.violation.is_none() && at.max.violation.is_none()
}

fn evaluate(_: &mut Session, p: &Value) -> Result<Value> {
    let params: ToleranceStudyTemperatureParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, format!("invalid parameters: {e}")))?;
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
    let closing_dimensions = params
        .closing_dimensions
        .iter()
        .enumerate()
        .map(|(i, c)| tolerance_study::closing_dimension(i, c, &by_name).map_err(renamed))
        .collect::<Result<Vec<_>>>()?;
    let case = case(&params, &by_name)?;
    let study = Study { variables, closing_dimensions };
    let StudyAt { variables, closing_dimensions } = evaluate_at(&study, &case).map_err(refused)?;
    let reply = ToleranceStudyTemperatureReply {
        satisfied: closing_dimensions.iter().all(met),
        reference_temperature: case.reference,
        variables: study
            .variables
            .iter()
            .zip(&variables)
            .zip(&params.variables)
            .map(|((variable, at), input)| StudyVariableTemperature {
                name: variable.name.clone(),
                expansion: input.expansion.clone(),
                min_temperature: at.temperatures.min,
                max_temperature: at.temperatures.max,
                nominal_at_min_temperature: at.nominal_at_min,
                nominal_at_max_temperature: at.nominal_at_max,
            })
            .collect(),
        closing_dimensions: study.closing_dimensions.iter().zip(&closing_dimensions).map(|(d, at)| closing(d, at, &case, &study)).collect(),
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Internal(CMD.to_string(), e.to_string()))
}
