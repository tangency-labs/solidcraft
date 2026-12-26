//! Tolerance studies at other temperatures (`tolerance.study.temperature`, #36599): the gaps of parts
//! that expand, at one shared temperature, at others for single variables or over ranges.
//!
//! Reads the case and writes the reply. The definition is read by
//! [`tolerance_study`](super::tolerance_study), the calculation is
//! [`solidcraft_feature_tolerance::study::temperature`]'s, which knows variables by their place.

use std::collections::BTreeMap;

use serde_json::Value;
use solidcraft_feature_tolerance::study::temperature::{
    self, ClosingAt, DEFAULT_REFERENCE, Expansion, Extreme, Group, MAX_OTHER_TEMPERATURES, OtherTemperature, StudyAt, TemperatureCase,
    TemperatureRefusal, TemperatureUnit, Temperatures, evaluate_at,
};
use solidcraft_feature_tolerance::study::{self, ClosingDimension, MAX_NAME, MAX_VARIABLES};

use super::CommandSpec;
use super::tolerance_study::{self, Lengths, Variables};
use crate::params::bad;
use crate::schema::tolerance_study::{StudyDefinition, StudyMeasureInput, StudyRange};
use crate::schema::tolerance_study_temperature::{
    StudyAtReference, StudyCrossingValue, StudyExpansion, StudyGrowth, StudyMeasureTemperature, StudyTemperature, StudyTemperatureBound,
    StudyTemperatureCase, StudyTemperatureCrossing, StudyTemperatureExtreme, StudyTemperatureOf, StudyTemperatureSide, StudyTemperatureUnit,
    StudyVariableTemperature, ToleranceStudyTemperatureParams, ToleranceStudyTemperatureReply,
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
    "definition: as in tolerance.study.evaluate, with reference_temperature?: {value, unit: C|F|K} (default 20 °C) and for each variable expansion: {per_k: number (0.000012 is 12 µm/(m·K)), note?: source}|\"none\", case: {temperature?: {value, unit}|{from, to, unit} of all other variables (a range warms them together), other_temperatures?: [{variables: [id], temperature}] (one entry's variables warm together, ranges of two entries vary independently)}. Give temperature, other_temperatures or both. Limits grow with their size, a constant does not. Missing expansion data is refused in a case that differs from the reference temperature. Refusals name the row. \
     → name?, satisfied, reference_temperature, variables: [{id, name, expansion?, min_temperature, max_temperature, nominal_at_min_temperature, nominal_at_max_temperature}], measures: [{id, name, reading?, reference: {nominal, worst_case}, bound: proven, lower|upper: {value, nominal, temperatures: [{variables?, temperature}], growth: [{variable, name, shift}]}, required, margins, status: met|at_limit|violated|open, violations, crossings: [{limit: lower|upper, required, value: worst_case|nominal, variables?, temperature, violated: above|below}]}], in mm and °C",
)];

/// A refusal of the definition, under this command's name.
fn renamed(error: EngineError) -> EngineError {
    match error {
        EngineError::BadParams { msg, .. } => bad(CMD, msg),
        other => other,
    }
}

fn expansion(input: &StudyExpansion, row: &str) -> Result<Expansion> {
    match input {
        StudyExpansion::None(_) => Ok(Expansion::None),
        StudyExpansion::Typed(typed) if typed.note.as_ref().is_some_and(|note| note.chars().nth(MAX_NAME).is_some()) => {
            Err(bad(CMD, format!("{row}: `note` must have at most {MAX_NAME} characters")))
        }
        StudyExpansion::Typed(typed) => Ok(Expansion::PerKelvin(typed.per_k)),
    }
}

fn celsius(value: f64, unit: StudyTemperatureUnit) -> f64 {
    let unit = match unit {
        StudyTemperatureUnit::C => TemperatureUnit::Celsius,
        StudyTemperatureUnit::F => TemperatureUnit::Fahrenheit,
        StudyTemperatureUnit::K => TemperatureUnit::Kelvin,
    };
    unit.to_celsius(value)
}

/// `place` names the entry of the request.
fn temperatures(input: StudyTemperature, place: &str) -> Result<Temperatures> {
    match (input.value, input.from, input.to) {
        (Some(value), None, None) => Ok(Temperatures::fixed(celsius(value, input.unit))),
        (None, Some(from), Some(to)) => Ok(Temperatures { min: celsius(from, input.unit), max: celsius(to, input.unit) }),
        _ => Err(bad(CMD, format!("{place}: give `value`, or `from` and `to`"))),
    }
}

fn case(definition: &StudyDefinition, input: &StudyTemperatureCase) -> Result<TemperatureCase> {
    let given = input.other_temperatures.as_deref().unwrap_or_default();
    if input.temperature.is_none() && given.is_empty() {
        return Err(bad(CMD, "`case`: give `temperature`, `other_temperatures` or both"));
    }
    if given.len() > MAX_OTHER_TEMPERATURES {
        return Err(bad(CMD, TemperatureRefusal::TooManyOthers.to_string()));
    }
    let reference = definition.reference_temperature.map_or(DEFAULT_REFERENCE, |t| celsius(t.value, t.unit));
    let shared = input.temperature.map_or(Ok(Temperatures::fixed(reference)), |t| temperatures(t, "`temperature`"))?;
    let ids: BTreeMap<&str, usize> = definition.variables.iter().enumerate().map(|(i, v)| (v.id.as_str(), i)).collect();
    let mut others = Vec::with_capacity(given.len());
    for (index, other) in given.iter().enumerate() {
        let place = temperature::entry(index);
        if other.variables.len() > MAX_VARIABLES {
            return Err(bad(CMD, format!("{place}: `variables` accepts at most {MAX_VARIABLES} items")));
        }
        let find = |id: &String| {
            let found = ids.get(id.as_str()).copied();
            found.ok_or_else(|| bad(CMD, format!("{place}: variable `{}` is not defined in this study", study::shown(id))))
        };
        let variables = other.variables.iter().map(find).collect::<Result<_>>()?;
        others.push(OtherTemperature { variables, temperatures: temperatures(other.temperature, &place)? });
    }
    Ok(TemperatureCase { reference, shared, others })
}

/// What the reply says about a definition and its case.
struct Reply<'a> {
    definition: &'a StudyDefinition,
    case: &'a TemperatureCase,
}

impl Reply<'_> {
    fn id(&self, variable: usize) -> Option<String> {
        self.definition.variables.get(variable).map(|v| v.id.clone())
    }

    /// The ids of the variables a group stands for; `None` for the shared temperature.
    fn group(&self, group: Group) -> Option<Vec<String>> {
        match group {
            Group::Shared => None,
            Group::Other(index) => self.case.others.get(index).map(|o| o.variables.iter().filter_map(|&v| self.id(v)).collect()),
        }
    }

    fn extreme(&self, extreme: &Extreme) -> StudyTemperatureExtreme {
        let of = |&(group, temperature): &(Group, f64)| StudyTemperatureOf { variables: self.group(group), temperature };
        let growth = |&(variable, shift): &(usize, f64)| {
            Some(StudyGrowth { variable: self.id(variable)?, name: extreme.variables.get(variable)?.name.clone(), shift })
        };
        StudyTemperatureExtreme {
            value: extreme.value,
            nominal: extreme.nominal,
            temperatures: extreme.temperatures.iter().map(of).collect(),
            growth: extreme.growth.iter().filter_map(growth).collect(),
        }
    }

    fn measure(&self, input: &StudyMeasureInput, dimension: &ClosingDimension, at: &ClosingAt) -> StudyMeasureTemperature {
        let cold = &at.reference.closing;
        let ends = [&at.min, &at.max];
        let checks: Vec<_> = ends.iter().filter_map(|e| e.check).collect();
        let violation = |end: &&Extreme| {
            let variables = Variables { inputs: &self.definition.variables, checked: &end.variables };
            end.violation.as_ref().map(|v| variables.violation(v))
        };
        StudyMeasureTemperature {
            id: input.id.clone(),
            name: dimension.name.clone(),
            reading: input.reading,
            reference: StudyAtReference { nominal: cold.nominal, worst_case: StudyRange { lower: cold.range.min, upper: cold.range.max } },
            bound: StudyTemperatureBound::Proven,
            lower: self.extreme(&at.min),
            upper: self.extreme(&at.max),
            required: tolerance_study::sides(&checks, |c| c.required),
            margins: tolerance_study::sides(&checks, |c| c.margin),
            status: tolerance_study::status(&checks),
            violations: ends.iter().filter_map(violation).collect(),
            crossings: at
                .crossings
                .iter()
                .map(|c| StudyTemperatureCrossing {
                    limit: tolerance_study::limit(c.limit),
                    required: c.required,
                    value: if c.nominal { StudyCrossingValue::Nominal } else { StudyCrossingValue::WorstCase },
                    variables: self.group(c.group),
                    temperature: c.temperature,
                    violated: if c.violated_above { StudyTemperatureSide::Above } else { StudyTemperatureSide::Below },
                })
                .collect(),
        }
    }
}

fn evaluate(s: &mut Session, p: &Value) -> Result<Value> {
    let ToleranceStudyTemperatureParams { definition, case: temperatures } =
        serde_json::from_value(p.clone()).map_err(|e| bad(CMD, format!("invalid parameters: {e}")))?;
    let (mut study, _) = tolerance_study::read(&definition, &mut Lengths { session: s, parameters: None }).map_err(renamed)?;
    for (index, (variable, input)) in study.variables.iter_mut().zip(&definition.variables).enumerate() {
        let row = study::row(index, &variable.name);
        variable.expansion = input.expansion.as_ref().map(|e| expansion(e, &row)).transpose()?;
    }
    let case = case(&definition, &temperatures)?;
    let StudyAt { variables, closing_dimensions } = evaluate_at(&study, &case).map_err(|why| bad(CMD, why.to_string()))?;
    let reply = Reply { definition: &definition, case: &case };
    let reply = ToleranceStudyTemperatureReply {
        name: definition.name.clone(),
        satisfied: closing_dimensions.iter().all(|at| at.min.violation.is_none() && at.max.violation.is_none()),
        reference_temperature: case.reference,
        variables: definition
            .variables
            .iter()
            .zip(&study.variables)
            .zip(&variables)
            .map(|((input, variable), at)| StudyVariableTemperature {
                id: input.id.clone(),
                name: variable.name.clone(),
                expansion: input.expansion.clone(),
                min_temperature: at.temperatures.min,
                max_temperature: at.temperatures.max,
                nominal_at_min_temperature: at.nominal_at_min,
                nominal_at_max_temperature: at.nominal_at_max,
            })
            .collect(),
        measures: definition
            .measures
            .iter()
            .zip(&study.closing_dimensions)
            .zip(&closing_dimensions)
            .map(|((input, dimension), at)| reply.measure(input, dimension, at))
            .collect(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Internal(CMD.to_string(), e.to_string()))
}
