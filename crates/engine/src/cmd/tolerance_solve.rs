//! Solves a tolerance study for one of its variables (`tolerance.study.solve`, #36610).
//!
//! Reads the request and writes the reply. The question and its answer are
//! [`solidcraft_feature_tolerance::study::solve`]'s. The answer is never written into a study.

use serde_json::Value;
use solidcraft_feature_tolerance::study::solve::{self, Adjust, Find, MAX_CHOICES, Missing, Setting, Solution, Tolerance, Travel};
use solidcraft_feature_tolerance::study::{Equation, row, shown};

use super::CommandSpec;
use super::tolerance_study::{self, Lengths};
use crate::params::bad;
use crate::schema::tolerance_solve::{
    SolveAnswer, SolveDeciding, SolveFind, SolveSettingChoice, SolveTravelChoice, ToleranceSolveParams, ToleranceSolveReply,
};
use crate::schema::tolerance_study::{StudyAdjustInput, StudyRange, StudySides, StudyVariableInput};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CMD: &str = "tolerance.study.solve";

const CONTRACT: TypedContract<ToleranceSolveParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(
    CMD,
    "Solve Tolerance Study",
    crate::checked!("tolerance.study.solve", run),
)
.icon("measure")
.noundo()
.read_only()
.contract(&CONTRACT)
.output(output_schema_for::<ToleranceSolveReply>)
.params(
    "definition: as for tolerance.study.evaluate, find: setting|travel|tolerance, variable: id, measure?: id (needed when there are several). A variable may have adjust: {choices: [length]} | {from, to, step?: length} (up to 1000 sizes, with units). The measure needs a lower or an upper limit. \
     setting: the one size that fits every assembly. travel: how far it must adjust when each assembly is set by itself (its limits are the setting error). tolerance: what is left for it when all others stay. Worst case; changes nothing. \
     → possible, short_by?, variable, name, measure, answer: {find: setting, sizes?: {lower?, upper?}, best?, closest?, missing_low?, missing_high?, choices: [{size, works, worst_case: {lower, upper}, misses_by?}]} | {find: travel, one_setting?: {lower?, upper?}, from?, to?, missing_low?, missing_high?, missing_between?, choices: [{size, works}]} | {find: tolerance, sizes?: {lower?, upper?}, width?, nominal?, tolerance?}, decided_by: [{variable, name, width}], kept_at_nominal: [id], in mm",
)];

/// The sizes a variable can be given. Each is checked, also those of variables not solved for.
fn adjust(index: usize, input: &StudyVariableInput, lengths: &mut Lengths) -> Result<Option<Adjust>> {
    let refused = |why: &str| bad(CMD, format!("{}: `adjust`: {why}", row(index, input.name.as_ref().unwrap_or(&input.id).trim())));
    let mut length = |field: &str, text: &str| lengths.read_with_unit(text).map_err(|why| refused(&format!("{field}: {why}")));
    let Some(given) = &input.adjust else { return Ok(None) };
    let adjust = match given {
        StudyAdjustInput { choices: Some(choices), from: None, to: None, step: None } => {
            // Before they are evaluated.
            if choices.len() > MAX_CHOICES {
                return Err(refused(&format!("at most {MAX_CHOICES} sizes can be tried")));
            }
            Adjust::Choices(choices.iter().enumerate().map(|(i, c)| length(&format!("choice {}", i.saturating_add(1)), c)).collect::<Result<_>>()?)
        }
        StudyAdjustInput { choices: None, from: Some(from), to: Some(to), step } => Adjust::Travel {
            from: length("`from`", from)?,
            to: length("`to`", to)?,
            step: step.as_ref().map(|step| length("`step`", step)).transpose()?,
        },
        _ => return Err(refused("give `choices`, or `from` and `to` with or without `step`")),
    };
    adjust.check().map_err(|why| refused(&why.to_string()))?;
    Ok(Some(adjust))
}

fn sizes((lower, upper): (Option<f64>, Option<f64>)) -> StudySides {
    StudySides { lower, upper }
}

/// Whether the requirement can be met, by how much it is too narrow, and the answer.
fn answer(solution: Solution) -> (bool, f64, SolveAnswer) {
    match solution {
        Solution::Setting(Setting { values, short_by, closest, missing, choices, best }) => {
            let (missing_low, missing_high) = missing.unzip();
            let choices = choices.into_iter().map(|c| SolveSettingChoice {
                size: c.size,
                works: c.misses_by.is_none(),
                worst_case: StudyRange { lower: c.range.min, upper: c.range.max },
                misses_by: c.misses_by,
            });
            let answer = SolveAnswer::Setting { sizes: values.map(sizes), best, closest, missing_low, missing_high, choices: choices.collect() };
            (best.is_some(), short_by, answer)
        }
        Solution::Travel(Travel { short_by, one_setting, way, missing, choices }) => {
            let nothing = Missing { low: 0.0, high: 0.0, between: 0.0 };
            let (from, to) = way.unzip();
            let answer = SolveAnswer::Travel {
                one_setting: one_setting.map(sizes),
                from,
                to,
                missing_low: missing.map(|m| m.low),
                missing_high: missing.map(|m| m.high),
                missing_between: missing.map(|m| m.between),
                choices: choices.into_iter().map(|(size, works)| SolveTravelChoice { size, works }).collect(),
            };
            (short_by <= 0.0 && missing.is_none_or(|m| m == nothing), short_by, answer)
        }
        Solution::Tolerance(Tolerance { sizes: left, short_by }) => {
            let closed = left.and_then(|(min, max)| min.zip(max));
            let width = closed.map(|(min, max)| max - min);
            let answer = SolveAnswer::Tolerance {
                sizes: left.map(sizes),
                width,
                nominal: closed.map(|(min, max)| f64::midpoint(min, max)),
                tolerance: width.map(|w| w / 2.0),
            };
            (left.is_some(), short_by, answer)
        }
    }
}

fn in_equation(equation: &Equation, variable: usize) -> bool {
    match equation {
        Equation::Linear(linear) => linear.terms.iter().any(|t| t.variable == variable),
        #[allow(unreachable_patterns)]
        _ => false,
    }
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let ToleranceSolveParams { definition, find, variable, measure } =
        serde_json::from_value(p.clone()).map_err(|e| bad(CMD, format!("invalid parameters: {e}")))?;
    let mut lengths = Lengths::new(s);
    // The reader names the command it was written for.
    let (study, _) = tolerance_study::read(&definition, &mut lengths).map_err(|e| match e {
        EngineError::BadParams { msg, .. } => bad(CMD, msg),
        other => other,
    })?;
    let adjusts = definition.variables.iter().enumerate().map(|(i, v)| adjust(i, v, &mut lengths)).collect::<Result<Vec<_>>>()?;
    let find = match find {
        SolveFind::Setting => Find::Setting,
        SolveFind::Travel => Find::Travel,
        SolveFind::Tolerance => Find::Tolerance,
    };
    let index = definition.variables.iter().position(|v| v.id == variable);
    let index = index.ok_or_else(|| bad(CMD, format!("`variable`: `{}` is not defined in this study", shown(&variable))))?;
    let closing = match &measure {
        Some(id) => definition.measures.iter().position(|m| m.id == *id),
        None if definition.measures.len() > 1 => {
            return Err(bad(CMD, format!("`measure`: name one, the study has {}", definition.measures.len())));
        }
        None => Some(0),
    };
    let closing =
        closing.ok_or_else(|| bad(CMD, format!("`measure`: `{}` is not defined in this study", shown(measure.as_deref().unwrap_or_default()))))?;

    let of_study = definition.name.as_ref().map(|name| format!("study `{}`, ", shown(name))).unwrap_or_default();
    let refused = |why: solve::SolveRefusal| bad(CMD, format!("{of_study}{why}"));
    let solution = solve::solve(&study, closing, index, find, adjusts.get(index).and_then(Option::as_ref)).map_err(refused)?;
    let deciding = solve::deciding(&study, closing, index, find).map_err(refused)?;
    let (possible, short_by, answer) = answer(solution);

    let id = |i: usize| definition.variables.get(i).map(|v| v.id.clone()).unwrap_or_default();
    let name = |i: usize| study.variables.get(i).map(|v| v.name.clone()).unwrap_or_default();
    let kept = |i: usize| i != index && study.closing_dimensions.get(closing).is_some_and(|d| in_equation(&d.equation, i));
    let reply = ToleranceSolveReply {
        possible,
        short_by: (short_by > 0.0).then_some(short_by),
        name: name(index),
        variable,
        measure: definition.measures.get(closing).map(|m| m.id.clone()).unwrap_or_default(),
        answer,
        decided_by: deciding.into_iter().map(|(i, width)| SolveDeciding { variable: id(i), name: name(i), width }).collect(),
        kept_at_nominal: adjusts.iter().enumerate().filter(|(i, a)| a.is_some() && kept(*i)).map(|(i, _)| id(i)).collect(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Internal(CMD.to_string(), e.to_string()))
}
