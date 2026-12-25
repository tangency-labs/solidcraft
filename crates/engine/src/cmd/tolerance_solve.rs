//! Solves a tolerance study for one of its variables (`tolerance.study.solve`, #36610).
//!
//! Reads the request and writes the reply. The question and its answer are
//! [`solidcraft_feature_tolerance::study::solve`]'s. The answer is never written into a study.

use cad_geom::linear_solve::{Allowance, Fixed, Travel};
use serde_json::Value;
use solidcraft_feature_tolerance::study::Study;
use solidcraft_feature_tolerance::study::shown;
use solidcraft_feature_tolerance::study::solve::{self, Available, Choice, Find, MAX_CHOICES, Setting, Solution};

use super::{CommandSpec, tolerance_study};
use crate::params::bad;
use crate::schema::tolerance_solve::{SolveAnswer, SolveAvailable, SolveChoice, SolveInput, ToleranceSolveParams, ToleranceSolveReply};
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
    "variables and closing_dimensions as for tolerance.study.evaluate, solve: {find: setting|travel|tolerance, variable: name, closing_dimension?: name (needed when there are several), available? (setting only): {kind: list, values: [mm]} | {kind: steps, from: mm, to: mm, step: mm} (up to 1000 values)}. The closing dimension needs a requirement. \
     setting: the one nominal value for all assemblies (its own tolerance counts, its nominal does not). travel: how far it must adjust when set anew in each assembly (its tolerance is the setting error). tolerance: what it may deviate from its nominal value. Changes nothing. \
     → possible, misses_by?, variable, closing_dimension, answer: {find: setting, min?, max?, best, choices: [{value, works, min, max, misses_by?}]} | {find: travel, needed, from?, to?, length} | {find: tolerance, symmetric?, plus?, minus?, fits_when_moved?}",
)];

/// The row called `name`, or the only one there is when the request names none.
fn find_row<'a>(field: &str, list: &str, name: Option<&str>, mut names: impl ExactSizeIterator<Item = &'a str>) -> Result<usize> {
    match name.map(str::trim) {
        Some(name) => {
            names.position(|n| n == name).ok_or_else(|| bad(CMD, format!("`solve.{field}`: {list} has no `{}`", shown(name))))
        }
        None if names.len() > 1 => Err(bad(CMD, format!("`solve.{field}`: name one of {list}, there are {}", names.len()))),
        None => Ok(0),
    }
}

fn find(input: SolveInput) -> (Find, String, Option<String>) {
    match input {
        SolveInput::Setting { variable, closing_dimension, available } => {
            let available = available.map(|a| match a {
                SolveAvailable::List { values } => Available::List(values),
                SolveAvailable::Steps { from, to, step } => Available::Steps { from, to, step },
            });
            (Find::Setting { available }, variable, closing_dimension)
        }
        SolveInput::Travel { variable, closing_dimension } => (Find::Travel, variable, closing_dimension),
        SolveInput::Tolerance { variable, closing_dimension } => (Find::Tolerance, variable, closing_dimension),
    }
}

/// How far the best answer misses the requirement (`None`: it keeps to it), and the answer.
fn answer(solution: Solution) -> (Option<f64>, SolveAnswer) {
    match solution {
        Solution::Setting(setting) => setting_answer(setting),
        Solution::Travel(travel) => {
            let (misses_by, needed, way) = match travel {
                Travel::NotNeeded => (None, false, None),
                Travel::Between { from, to } => (None, true, Some((from, to))),
                Travel::TooWide { by } => (Some(by), true, None),
            };
            let (from, to) = way.unzip();
            (misses_by, SolveAnswer::Travel { needed, from, to, length: if needed { way.map(|(from, to)| to - from) } else { Some(0.0) } })
        }
        Solution::Tolerance(Allowance::Between { lower, upper }) => {
            let symmetric = [lower.map(f64::abs), upper].into_iter().flatten().reduce(f64::min);
            (None, SolveAnswer::Tolerance { symmetric, plus: upper, minus: lower, fits_when_moved: None })
        }
        Solution::Tolerance(Allowance::Outside { below, above, fits_when_moved }) => (
            Some(below.max(above)),
            SolveAnswer::Tolerance { symmetric: None, plus: None, minus: None, fits_when_moved: Some(fits_when_moved) },
        ),
    }
}

fn setting_answer(setting: Setting) -> (Option<f64>, SolveAnswer) {
    let Setting { values, best, choices, best_choice } = setting;
    let (min, max, too_wide_by) = match values {
        Fixed::Between { min, max } => (min, max, None),
        Fixed::TooWide { by, .. } => (None, None, Some(by)),
    };
    let chosen: Option<Choice> = best_choice.and_then(|i| choices.get(i)).copied();
    let answer = SolveAnswer::Setting {
        min,
        max,
        best: chosen.map_or(best, |c| c.value),
        choices: choices
            .into_iter()
            .map(|c| SolveChoice { value: c.value, works: c.misses_by.is_none(), min: c.range.min, max: c.range.max, misses_by: c.misses_by })
            .collect(),
    };
    (chosen.map_or(too_wide_by, |c| c.misses_by), answer)
}

fn run(_: &mut Session, p: &Value) -> Result<Value> {
    let params: ToleranceSolveParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, format!("invalid parameters: {e}")))?;
    let study: Study = tolerance_study::read(CMD, &params.variables, &params.closing_dimensions)?;
    if let SolveInput::Setting { available: Some(SolveAvailable::List { values }), .. } = &params.solve
        && values.len() > MAX_CHOICES
    {
        return Err(bad(CMD, format!("`solve.available`: at most {MAX_CHOICES} values can be tried")));
    }
    let (find, variable, closing) = find(params.solve);
    let variable = find_row("variable", "`variables`", Some(&variable), study.variables.iter().map(|v| v.name.as_str()))?;
    let names = study.closing_dimensions.iter().map(|d| d.name.as_str());
    let closing = find_row("closing_dimension", "`closing_dimensions`", closing.as_deref(), names)?;

    let solution = solve::solve(&study, closing, variable, &find).map_err(|why| bad(CMD, why.to_string()))?;
    let (misses_by, answer) = answer(solution);
    let reply = ToleranceSolveReply {
        possible: misses_by.is_none(),
        misses_by,
        variable: study.variables.get(variable).map(|v| v.name.clone()).unwrap_or_default(),
        closing_dimension: study.closing_dimensions.get(closing).map(|d| d.name.clone()).unwrap_or_default(),
        answer,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Internal(CMD.to_string(), e.to_string()))
}
