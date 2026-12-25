//! Solves a tolerance study for one of its variables (`tolerance.study.solve`, #36610).
//!
//! Reads the request and writes the reply. The question and its answer are
//! [`solidcraft_feature_tolerance::study::solve`]'s. The answer is never written into a study.

use serde_json::Value;
use solidcraft_feature_tolerance::study::solve::{self, Adjust, Find, MAX_CHOICES, Missing, Setting, Solution, Tolerance, Travel};
use solidcraft_feature_tolerance::study::{Equation, Study, row, shown};

use super::{CommandSpec, tolerance_study};
use crate::params::bad;
use crate::schema::tolerance_solve::{
    SolveAnswer, SolveDeciding, SolveFind, SolveRange, SolveSettingChoice, SolveTravelChoice, ToleranceSolveParams, ToleranceSolveReply,
};
use crate::schema::tolerance_study::{StudyAdjust, StudyVariableInput};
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
    "variables and closing_dimensions as for tolerance.study.evaluate, solve: {find: setting|travel|tolerance, variable: name, closing_dimension?: name (needed when there are several)}. A variable may have adjust: {choices: [mm]} | {from: mm, to: mm, step?: mm} (up to 1000 sizes). The closing dimension needs a requirement. \
     setting: the one size that fits every assembly. travel: how far it must adjust when each assembly is set by itself (its tolerance is the setting error). tolerance: what is left for it when all others stay. Worst case; changes nothing. \
     → possible, short_by?, variable, closing_dimension, answer: {find: setting, sizes?: {min?, max?}, best?, closest?, missing_low?, missing_high?, choices: [{size, works, min, max, misses_by?}]} | {find: travel, one_setting?: {min?, max?}, from?, to?, missing_low?, missing_high?, missing_between?, choices: [{size, works}]} | {find: tolerance, sizes?: {min?, max?}, width?, nominal?, tolerance?}, decided_by: [{variable, width}], kept_at_nominal: [name]",
)];

/// The sizes a variable can be given. Each is checked, also those of variables not solved for.
fn adjust(index: usize, input: &StudyVariableInput) -> Result<Option<Adjust>> {
    let refused = |why: &str| bad(CMD, format!("{}: `adjust`: {why}", row("variables", index, input.name.trim())));
    let Some(given) = &input.adjust else { return Ok(None) };
    let adjust = match given {
        // Before it is copied.
        StudyAdjust { choices: Some(choices), .. } if choices.len() > MAX_CHOICES => {
            return Err(refused(&format!("at most {MAX_CHOICES} sizes can be tried")));
        }
        StudyAdjust { choices: Some(choices), from: None, to: None, step: None } => Adjust::Choices(choices.clone()),
        &StudyAdjust { choices: None, from: Some(from), to: Some(to), step } => Adjust::Travel { from, to, step },
        _ => return Err(refused("give `choices`, or `from` and `to` with or without `step`")),
    };
    adjust.check().map_err(|why| refused(&why.to_string()))?;
    Ok(Some(adjust))
}

/// The row called `name`, or the only one there is when the request names none.
fn find_row<'a>(field: &str, list: &str, name: Option<&str>, mut names: impl ExactSizeIterator<Item = &'a str>) -> Result<usize> {
    match name.map(str::trim) {
        Some(name) => names.position(|n| n == name).ok_or_else(|| bad(CMD, format!("`solve.{field}`: {list} has no `{}`", shown(name)))),
        None if names.len() > 1 => Err(bad(CMD, format!("`solve.{field}`: name one of {list}, there are {}", names.len()))),
        None => Ok(0),
    }
}

fn range((min, max): (Option<f64>, Option<f64>)) -> SolveRange {
    SolveRange { min, max }
}

/// Whether the requirement can be met, by how much it is too narrow, and the answer.
fn answer(solution: Solution) -> (bool, f64, SolveAnswer) {
    match solution {
        Solution::Setting(Setting { values, short_by, closest, missing, choices, best }) => {
            let (missing_low, missing_high) = missing.unzip();
            let choices = choices.into_iter().map(|c| SolveSettingChoice {
                size: c.size,
                works: c.misses_by.is_none(),
                min: c.range.min,
                max: c.range.max,
                misses_by: c.misses_by,
            });
            let answer = SolveAnswer::Setting { sizes: values.map(range), best, closest, missing_low, missing_high, choices: choices.collect() };
            (best.is_some(), short_by, answer)
        }
        Solution::Travel(Travel { short_by, one_setting, way, missing, choices }) => {
            let nothing = Missing { low: 0.0, high: 0.0, between: 0.0 };
            let (from, to) = way.unzip();
            let answer = SolveAnswer::Travel {
                one_setting: one_setting.map(range),
                from,
                to,
                missing_low: missing.map(|m| m.low),
                missing_high: missing.map(|m| m.high),
                missing_between: missing.map(|m| m.between),
                choices: choices.into_iter().map(|(size, works)| SolveTravelChoice { size, works }).collect(),
            };
            (short_by <= 0.0 && missing.is_none_or(|m| m == nothing), short_by, answer)
        }
        Solution::Tolerance(Tolerance { sizes, short_by }) => {
            let closed = sizes.and_then(|(min, max)| min.zip(max));
            let width = closed.map(|(min, max)| max - min);
            let answer = SolveAnswer::Tolerance {
                sizes: sizes.map(range),
                width,
                nominal: closed.map(|(min, max)| f64::midpoint(min, max)),
                tolerance: width.map(|w| w / 2.0),
            };
            (sizes.is_some(), short_by, answer)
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

fn run(_: &mut Session, p: &Value) -> Result<Value> {
    let params: ToleranceSolveParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, format!("invalid parameters: {e}")))?;
    let study: Study = tolerance_study::read(CMD, &params.variables, &params.closing_dimensions)?;
    let adjusts = params.variables.iter().enumerate().map(|(i, v)| adjust(i, v)).collect::<Result<Vec<_>>>()?;
    let find = match params.solve.find {
        SolveFind::Setting => Find::Setting,
        SolveFind::Travel => Find::Travel,
        SolveFind::Tolerance => Find::Tolerance,
    };
    let variable = find_row("variable", "`variables`", Some(&params.solve.variable), study.variables.iter().map(|v| v.name.as_str()))?;
    let names = study.closing_dimensions.iter().map(|d| d.name.as_str());
    let closing = find_row("closing_dimension", "`closing_dimensions`", params.solve.closing_dimension.as_deref(), names)?;

    let refused = |why: solve::SolveRefusal| bad(CMD, why.to_string());
    let solution = solve::solve(&study, closing, variable, find, adjusts.get(variable).and_then(Option::as_ref)).map_err(refused)?;
    let deciding = solve::deciding(&study, closing, variable, find).map_err(refused)?;
    let (possible, short_by, answer) = answer(solution);
    let name = |index: usize| study.variables.get(index).map(|v| v.name.clone()).unwrap_or_default();
    let dimension = study.closing_dimensions.get(closing);
    let kept = |i: usize| i != variable && dimension.is_some_and(|d| in_equation(&d.equation, i));
    let reply = ToleranceSolveReply {
        possible,
        short_by: (short_by > 0.0).then_some(short_by),
        variable: name(variable),
        closing_dimension: dimension.map(|d| d.name.clone()).unwrap_or_default(),
        answer,
        decided_by: deciding.into_iter().map(|(variable, width)| SolveDeciding { variable: name(variable), width }).collect(),
        kept_at_nominal: adjusts.iter().enumerate().filter(|(i, a)| a.is_some() && kept(*i)).map(|(i, _)| name(i)).collect(),
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Internal(CMD.to_string(), e.to_string()))
}
