//! Tolerance studies at other temperatures (`tolerance.study.temperature`, #36599): closing
//! dimensions of parts that expand, at one shared temperature, at one for each part or over ranges.
//!
//! Reads the request and writes the reply. The study's rows are read by
//! [`tolerance_study`](super::tolerance_study), the calculation is
//! [`solidcraft_feature_tolerance::study::temperature`]'s.

use std::collections::BTreeMap;

use serde_json::Value;
use solidcraft_feature_tolerance::study::temperature::{
    ClosingAt, DEFAULT_REFERENCE, Extreme, Group, MAX_PART_TEMPERATURES, PartTemperature, StudyAt, TemperatureCase, TemperatureRefusal, Temperatures,
    Thermal, evaluate_at,
};
use solidcraft_feature_tolerance::study::{self, ClosingDimension, Limit, MAX_CLOSING_DIMENSIONS, MAX_VARIABLES, Study, StudyRefusal, Variable};

use super::{CommandSpec, tolerance_study};
use crate::params::bad;
use crate::schema::tolerance_study::{StudyRequirement, StudyRequirementLimit, StudyVariableInput};
use crate::schema::tolerance_study_temperature::{
    StudyAtReference, StudyClosingTemperature, StudyTemperature, StudyTemperatureCrossing, StudyTemperatureExtreme, StudyTemperatureOf,
    StudyTemperatureSide, StudyVariableTemperature, ToleranceStudyTemperatureParams, ToleranceStudyTemperatureReply,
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
    "variables and closing_dimensions as in tolerance.study.evaluate, each variable with expansion: µm/(m·K) (required) and part?: name; reference_temperature?: °C (default 20), temperature?: {at: °C} | {min, max} shared by all other parts (a range warms them together), part_temperatures?: [{part, temperature}] (ranges vary independently). Give temperature, part_temperatures or both. Limits expand with their dimension. Refusals name the row. \
     → satisfied, reference_temperature, variables: [{name, part?, expansion, min_temperature, max_temperature, nominal_at_min_temperature, nominal_at_max_temperature}], closing_dimensions: [{name, reference: {nominal, min, max}, min|max: {value, nominal, temperatures: [{part?, temperature}]}, requirement?, satisfied?, violations, crossings: [{limit: min|max, required, part?, temperature, violated: above|below}]}]",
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
    variable.thermal = Thermal { part: input.part.as_deref().map(|part| part.trim().to_string()), expansion: input.expansion };
    Ok(variable)
}

/// `row` names the place in the request.
fn temperatures(input: StudyTemperature, row: &str) -> Result<Temperatures> {
    match (input.at, input.min, input.max) {
        (Some(at), None, None) => Ok(Temperatures::fixed(at)),
        (None, Some(min), Some(max)) => Ok(Temperatures { min, max }),
        _ => Err(bad(CMD, format!("{row}: give `at`, or `min` and `max`"))),
    }
}

fn case(params: &ToleranceStudyTemperatureParams) -> Result<TemperatureCase> {
    let given = params.part_temperatures.as_deref().unwrap_or_default();
    if params.temperature.is_none() && given.is_empty() {
        return Err(bad(CMD, "give `temperature`, `part_temperatures` or both"));
    }
    if given.len() > MAX_PART_TEMPERATURES {
        return Err(refused(TemperatureRefusal::TooManyParts));
    }
    let reference = params.reference_temperature.unwrap_or(DEFAULT_REFERENCE);
    let shared = params.temperature.map_or(Ok(Temperatures::fixed(reference)), |t| temperatures(t, "`temperature`"))?;
    let mut parts = Vec::with_capacity(given.len());
    for (index, entry) in given.iter().enumerate() {
        let part = entry.part.trim();
        let temperatures = temperatures(entry.temperature, &study::row("part_temperatures", index, part))?;
        parts.push(PartTemperature { part: part.to_string(), temperatures });
    }
    Ok(TemperatureCase { reference, shared, parts })
}

/// The part a group stands for; `None` for the shared temperature.
fn part(group: Group, case: &TemperatureCase) -> Option<String> {
    match group {
        Group::Shared => None,
        Group::Part(index) => case.parts.get(index).map(|p| p.part.clone()),
    }
}

fn extreme(extreme: &Extreme, case: &TemperatureCase) -> StudyTemperatureExtreme {
    StudyTemperatureExtreme {
        value: extreme.value,
        nominal: extreme.nominal,
        temperatures: extreme.temperatures.iter().map(|&(group, temperature)| StudyTemperatureOf { part: part(group, case), temperature }).collect(),
    }
}

fn closing(dimension: &ClosingDimension, at: &ClosingAt, case: &TemperatureCase) -> StudyClosingTemperature {
    let cold = &at.reference.closing;
    StudyClosingTemperature {
        name: dimension.name.clone(),
        reference: StudyAtReference { nominal: cold.nominal, min: cold.range.min, max: cold.range.max },
        min: extreme(&at.min, case),
        max: extreme(&at.max, case),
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
                part: part(c.group, case),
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
    let case = case(&params)?;
    let study = Study { variables, closing_dimensions };
    let StudyAt { variables, closing_dimensions } = evaluate_at(&study, &case).map_err(refused)?;
    let reply = ToleranceStudyTemperatureReply {
        satisfied: closing_dimensions.iter().all(met),
        reference_temperature: case.reference,
        variables: study
            .variables
            .iter()
            .zip(&variables)
            .map(|(variable, at)| StudyVariableTemperature {
                name: variable.name.clone(),
                part: part(at.group, &case),
                expansion: at.expansion,
                min_temperature: at.temperatures.min,
                max_temperature: at.temperatures.max,
                nominal_at_min_temperature: at.nominal_at_min,
                nominal_at_max_temperature: at.nominal_at_max,
            })
            .collect(),
        closing_dimensions: study.closing_dimensions.iter().zip(&closing_dimensions).map(|(d, at)| closing(d, at, &case)).collect(),
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Internal(CMD.to_string(), e.to_string()))
}
