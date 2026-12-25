//! The commands that save tolerance studies with the design (#36587): `tolerance.study.create`,
//! `edit`, `list`, `inspect` and `remove`. The record is [`solidcraft_doc::tolerance_study`]'s, a
//! study's sources are read by [`super::tolerance_source`], and `tolerance.study.evaluate`
//! ([`super::tolerance_study`]) takes a saved study by id or name.

use std::collections::BTreeSet;

use serde_json::Value;
use solidcraft_doc::drawing_view::Pose;
use solidcraft_doc::tolerance_study::{
    MAX_STUDIES, MAX_VALUE, NominalSource, StudyEquation, StudyLimits, StudyMeasure, StudyRequirement as SavedRequirement, StudyTerm, StudyVariable,
    ToleranceStudy, length_text, row_id,
};
use solidcraft_feature_tolerance::study::equation::MAX_TERMS;
use solidcraft_feature_tolerance::study::{self, Limits, MAX_CLOSING_DIMENSIONS, MAX_VARIABLES, Requirement, StudyRefusal};

use super::CommandSpec;
use super::tolerance_source::Sources;
use super::tolerance_study::{limits, source};
use crate::params::{bad, unique_reference};
use crate::schema::tolerance_study::{StudyClosingInput, StudyEquationInput, StudyRequirement, StudyTermInput, StudyVariableInput};
use crate::schema::tolerance_study_saved::{
    StudyChange, StudyClosingSet, StudyClosingShown, StudyEquationShown, StudyLinkState, StudyRowNamed, StudyTermShown, StudyVariableSet,
    StudyVariableShown, ToleranceStudyCreateParams, ToleranceStudyCreated, ToleranceStudyEditParams, ToleranceStudyEdited,
    ToleranceStudyInspectParams, ToleranceStudyInspected, ToleranceStudyKeyParams, ToleranceStudyListParams, ToleranceStudyListed,
    ToleranceStudyRemoved, ToleranceStudySummary,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CREATE: &str = "tolerance.study.create";
const EDIT: &str = "tolerance.study.edit";
const LIST: &str = "tolerance.study.list";
const INSPECT: &str = "tolerance.study.inspect";
const REMOVE: &str = "tolerance.study.remove";

/// Most changes of one edit.
const MAX_CHANGES: usize = 1000;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(CREATE, "Save Tolerance Study", crate::checked!("tolerance.study.create", create))
        .icon("measure")
        .contract(&TypedContract::<ToleranceStudyCreateParams>::new())
        .output(output_schema_for::<ToleranceStudyCreated>)
        .params(
            "name?, variables, closing_dimensions (as `tolerance.study.evaluate` takes them, each row with an optional permanent id; every \
             variable needs its tolerance, 0 for an exact size), cases?: [{id?, name, configuration?: row id|name, pose?: [{joint, values}] | {study, step}, \
             changes?: [{variable: id|name, nominal? | expression? | drawing_dimension?, tolerance? | plus?/minus?}]}] or copy_of: id|name (a saved study) → study: id, name, variables and \
             closing_dimensions: [{id, name}]. The study is saved with the design. An expression or drawing dimension stays linked: its value \
             is read each time and never saved. One undo step",
        ),
    CommandSpec::new(EDIT, "Edit Tolerance Study", crate::checked!("tolerance.study.edit", edit))
        .icon("edit")
        .contract(&TypedContract::<ToleranceStudyEditParams>::new())
        .output(output_schema_for::<ToleranceStudyEdited>)
        .params(
            "study: id|name, changes: [{op: rename, name} | {op: add_variable, variable: row, at?} | {op: edit_variable, variable: id|name, \
             set: {name?, nominal? | expression? | drawing_dimension?, tolerance? | plus?/minus?}} | {op: remove_variable, variable} | \
             {op: add_closing_dimension, closing_dimension: row, at?} | {op: edit_closing_dimension, closing_dimension: id|name, \
             set: {name?, equation?, requirement?: null removes it}} | {op: remove_closing_dimension, closing_dimension} | \
             {op: add_case, case: row, at?} | {op: edit_case, case: id|name, set: {name?, configuration?, pose?, changes?}} | {op: remove_case, case} | \
             {op: move, row: id|name, to}] → study, name, changed: [row ids]. All changes or none. One undo step",
        ),
    CommandSpec::new(LIST, "List Tolerance Studies", crate::checked!("tolerance.study.list", list))
        .icon("list")
        .noundo()
        .read_only()
        .contract(&TypedContract::<ToleranceStudyListParams>::new())
        .output(output_schema_for::<ToleranceStudyListed>)
        .params("→ studies: [{study: id, name, variables, closing_dimensions, lost_rows: how many variables lost their source, cases, lost_cases}]"),
    CommandSpec::new(INSPECT, "Inspect Tolerance Study", crate::checked!("tolerance.study.inspect", inspect))
        .icon("measure")
        .noundo()
        .read_only()
        .contract(&TypedContract::<ToleranceStudyInspectParams>::new())
        .output(output_schema_for::<ToleranceStudyInspected>)
        .params(
            "study: id|name, case?: id|name (shows the variables in it) → study, name, case?, variables: [{id, name, state: fixed|linked|lost|suppressed|ambiguous|inexact|other_state|unreadable, \
             nominal?: mm now, expression?, drawing_dimension?, plus, minus, reason?}], closing_dimensions: [{id, name, equation, requirement?}], \
             cases: [{id, name, state: linked|lost, configuration?, pose?, changes, reason?}]",
        ),
    CommandSpec::new(REMOVE, "Remove Tolerance Study", crate::checked!("tolerance.study.remove", remove))
        .icon("delete")
        .contract(&TypedContract::<ToleranceStudyKeyParams>::new())
        .output(output_schema_for::<ToleranceStudyRemoved>)
        .params("study: id|name → study: the removed id, name. One undo step"),
];

fn reply(cmd: &str, reply: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(reply).map_err(|e| EngineError::Internal(cmd.to_string(), e.to_string()))
}

/// A record's refusal as this command's.
pub(super) fn invalid(cmd: &str, e: solidcraft_doc::DocError) -> EngineError {
    match e {
        solidcraft_doc::DocError::Invalid(why) => bad(cmd, why),
        other => bad(cmd, other.to_string()),
    }
}

/// `e` with `place` before its message.
pub(super) fn at_place(e: EngineError, place: &str, cmd: &str) -> EngineError {
    match e {
        EngineError::BadParams { msg, .. } => bad(cmd, format!("{place}: {msg}")),
        other => other,
    }
}

/// The place in the design's list of the study `key` names, by id or name.
fn index(s: &Session, key: &Value, cmd: &str) -> Result<usize> {
    let (key, by_name) = match key {
        Value::Number(n) => (n.to_string(), false),
        Value::String(text) => (text.trim().to_string(), true),
        _ => return Err(bad(cmd, "`study` must be an id or a name")),
    };
    let named = s.doc.tolerance_studies.iter().enumerate();
    let found = named.filter(|(_, t)| t.id.to_string() == key || (by_name && t.name == key)).map(|(i, t)| (t.id.number().unwrap_or_default(), i));
    unique_reference(cmd, "tolerance study", &key, found)?.ok_or_else(|| bad(cmd, format!("no tolerance study `{}`", study::shown(&key))))
}

/// The study `key` names.
pub(super) fn saved<'a>(s: &'a Session, key: &Value, cmd: &str) -> Result<&'a ToleranceStudy> {
    s.doc.tolerance_studies.get(index(s, key, cmd)?).ok_or_else(|| bad(cmd, "the study was removed while it was read"))
}

/// The place of the row `key` names, by id or name, among `rows` (each its id and name).
pub(super) fn find<'a>(rows: impl Iterator<Item = (&'a str, &'a str)>, key: &str, what: &str, cmd: &str) -> Result<usize> {
    let key = key.trim();
    let mut found = rows.enumerate().filter(|(_, (id, name))| *id == key || *name == key).map(|(i, _)| i);
    match (found.next(), found.next()) {
        (Some(one), None) => Ok(one),
        (None, _) => Err(bad(cmd, format!("the study has no {what} `{}`", study::shown(key)))),
        (Some(_), Some(_)) => Err(bad(cmd, format!("`{}` is the id of one {what} and the name of another: use the other's id", study::shown(key)))),
    }
}

pub(super) fn variable_at(t: &ToleranceStudy, key: &str, cmd: &str) -> Result<usize> {
    find(t.variables.iter().map(|v| (v.id.as_str(), v.name.as_str())), key, "variable", cmd)
}

fn measure_at(t: &ToleranceStudy, key: &str, cmd: &str) -> Result<usize> {
    find(t.measures.iter().map(|m| (m.id.as_str(), m.name.as_str())), key, "closing dimension", cmd)
}

/// The id of a new row: the one given, or one made from its name that the study does not use.
pub(super) fn new_id(t: &ToleranceStudy, given: Option<&str>, name: &str) -> String {
    given.map_or_else(|| row_id(name, &t.row_ids().map(str::to_owned).collect::<BTreeSet<_>>()), str::to_owned)
}

/// A saved nominal size: a number is saved with its unit.
pub(super) fn nominal(given: Given<'_>) -> std::result::Result<NominalSource, &'static str> {
    match (given.nominal, given.expression, given.drawing_dimension) {
        (Some(mm), None, None) if mm.is_finite() && mm.abs() < MAX_VALUE => Ok(NominalSource::Expression(length_text(mm))),
        (Some(_), None, None) => Err("`nominal` must be finite and below 1e9"),
        (None, Some(text), None) if text.trim().is_empty() => Err("`expression` must not be empty"),
        (None, Some(text), None) => Ok(NominalSource::Expression(text.trim().to_string())),
        (None, None, Some(at)) => Ok(NominalSource::DrawingDimension(at.into())),
        _ => Err("give exactly one of `nominal`, `expression` or `drawing_dimension`"),
    }
}

/// The three ways a row gives its nominal size.
pub(super) struct Given<'a> {
    pub(super) nominal: Option<f64>,
    pub(super) expression: Option<&'a str>,
    pub(super) drawing_dimension: Option<&'a crate::schema::tolerance_stack::DrawingDimensionReference>,
}

fn add_variable(t: &mut ToleranceStudy, input: &StudyVariableInput, at: Option<usize>, cmd: &str) -> Result<String> {
    // Every field is named: one that is added has to be saved too, or be refused here.
    let StudyVariableInput { id, name, nominal: _, expression: _, drawing_dimension: _, tolerance, plus, minus } = input;
    let (place, name) = (t.variables.len(), name.trim());
    if place >= MAX_VARIABLES {
        return Err(bad(cmd, StudyRefusal::TooManyVariables.to_string()));
    }
    if tolerance.is_none() && plus.is_none() && minus.is_none() {
        let row = study::row("variables", place, name);
        return Err(bad(cmd, format!("{row}: give `tolerance`, or `plus` and `minus`: 0 for a size that does not vary")));
    }
    let limits = StudyLimits::from_mm(limits(place, input, cmd)?);
    let nominal = source(place, input, cmd)?;
    let id = new_id(t, id.as_deref(), name);
    t.variables.insert(at.unwrap_or(place).min(place), StudyVariable { id: id.clone(), name: name.to_string(), nominal, limits });
    Ok(id)
}

fn equation(t: &ToleranceStudy, given: &StudyEquationInput, row: &str, cmd: &str) -> Result<StudyEquation> {
    let StudyEquationInput::Linear { terms } = given;
    if terms.len() > MAX_TERMS {
        return Err(bad(cmd, format!("{row}: `terms` accepts at most {MAX_TERMS} items")));
    }
    let term = |(i, StudyTermInput { variable, coefficient }): (usize, &StudyTermInput)| {
        let at = variable_at(t, variable, cmd).map_err(|e| at_place(e, &format!("{row}: terms[{i}]"), cmd))?;
        let id = t.variables.get(at).map(|v| v.id.clone()).unwrap_or_default();
        Ok(StudyTerm { variable: id, factor: coefficient.unwrap_or(1.0) })
    };
    Ok(StudyEquation::Linear(terms.iter().enumerate().map(term).collect::<Result<Vec<_>>>()?))
}

/// A requirement as it is saved. Its numbers are checked with the whole record.
fn requirement(given: StudyRequirement) -> SavedRequirement {
    SavedRequirement::from_mm(Requirement { min: given.min, max: given.max })
}

fn add_measure(t: &mut ToleranceStudy, input: &StudyClosingInput, at: Option<usize>, cmd: &str) -> Result<String> {
    let StudyClosingInput { id, name, equation: given, requirement: limits } = input;
    let (place, name) = (t.measures.len(), name.trim());
    if place >= MAX_CLOSING_DIMENSIONS {
        return Err(bad(cmd, StudyRefusal::TooManyClosingDimensions.to_string()));
    }
    let equation = equation(t, given, &study::row("closing_dimensions", place, name), cmd)?;
    let id = new_id(t, id.as_deref(), name);
    let measure = StudyMeasure { id: id.clone(), name: name.to_string(), equation, requirement: limits.map(requirement) };
    t.measures.insert(at.unwrap_or(place).min(place), measure);
    Ok(id)
}

fn edit_variable(t: &mut ToleranceStudy, key: &str, set: &StudyVariableSet, cmd: &str) -> Result<String> {
    let at = variable_at(t, key, cmd)?;
    let StudyVariableSet { name, nominal: number, expression, drawing_dimension, tolerance, plus, minus } = set;
    let Some(v) = t.variables.get_mut(at) else { return Err(bad(cmd, "the variable was removed while it was read")) };
    let refused = |why: &str| bad(cmd, format!("{}: {why}", study::row("variables", at, &v.name)));
    let nominal = if number.is_some() || expression.is_some() || drawing_dimension.is_some() {
        let given = Given { nominal: *number, expression: expression.as_deref(), drawing_dimension: drawing_dimension.as_ref() };
        Some(nominal(given).map_err(refused)?)
    } else {
        None
    };
    let limits = match (tolerance, plus, minus) {
        (None, None, None) => None,
        (Some(t), None, None) if t.is_finite() && *t >= 0.0 => Some(Limits::symmetric(*t)),
        (Some(_), None, None) => return Err(refused("`tolerance` must be finite and >= 0")),
        (Some(_), ..) => return Err(refused("give `tolerance` or `plus`/`minus`, not both")),
        (None, plus, minus) => {
            let now = v.limits.mm().map_err(|e| invalid(cmd, e))?;
            Some(Limits { lower: minus.unwrap_or(now.lower), upper: plus.unwrap_or(now.upper) })
        }
    };
    if let Some(name) = name {
        v.name = name.trim().to_string();
    }
    if let Some(nominal) = nominal {
        v.nominal = nominal;
    }
    if let Some(limits) = limits {
        v.limits = StudyLimits::from_mm(limits);
    }
    Ok(v.id.clone())
}

fn edit_measure(t: &mut ToleranceStudy, key: &str, set: &StudyClosingSet, cmd: &str) -> Result<String> {
    let at = measure_at(t, key, cmd)?;
    let StudyClosingSet { name, equation: given, requirement: limits } = set;
    let equation = given.as_ref().map(|e| equation(t, e, &study::row("closing_dimensions", at, key), cmd)).transpose()?;
    let Some(m) = t.measures.get_mut(at) else { return Err(bad(cmd, "the closing dimension was removed while it was read")) };
    if let Some(name) = name {
        m.name = name.trim().to_string();
    }
    if let Some(equation) = equation {
        m.equation = equation;
    }
    if let Some(limits) = limits {
        m.requirement = limits.map(requirement);
    }
    Ok(m.id.clone())
}

fn remove_variable(t: &mut ToleranceStudy, key: &str, cmd: &str) -> Result<String> {
    let at = variable_at(t, key, cmd)?;
    let gone = t.variables.remove(at);
    let uses = |m: &&StudyMeasure| {
        let StudyEquation::Linear(terms) = &m.equation;
        terms.iter().any(|term| term.variable == gone.id)
    };
    if let Some(m) = t.measures.iter().find(uses) {
        return Err(bad(cmd, format!("`{}` is in the equation of closing dimension `{}`: change that first", gone.name, m.name)));
    }
    match t.cases.iter().find(|c| c.changes.iter().any(|change| change.variable == gone.id)) {
        Some(c) => Err(bad(cmd, format!("case `{}` changes `{}`: change that first", c.name, gone.name))),
        None => Ok(gone.id),
    }
}

/// Moves the row at `from` of `rows` to `to`, the last place at most.
fn move_to<T>(rows: &mut Vec<T>, from: usize, to: usize) {
    if from < rows.len() {
        let row = rows.remove(from);
        rows.insert(to.min(rows.len()), row);
    }
}

/// Makes one change. The id of the row it is about, if it is about one.
fn change(s: &Session, own: usize, t: &mut ToleranceStudy, change: &StudyChange, cmd: &str) -> Result<Option<String>> {
    let id = match change {
        StudyChange::Rename { name } => {
            t.name = free_name(s, name, Some(own), cmd)?;
            return Ok(None);
        }
        StudyChange::AddVariable { variable, at } => add_variable(t, variable, *at, cmd)?,
        StudyChange::EditVariable { variable, set } => edit_variable(t, variable, set, cmd)?,
        StudyChange::RemoveVariable { variable } => remove_variable(t, variable, cmd)?,
        StudyChange::AddClosingDimension { closing_dimension, at } => add_measure(t, closing_dimension, *at, cmd)?,
        StudyChange::EditClosingDimension { closing_dimension, set } => edit_measure(t, closing_dimension, set, cmd)?,
        StudyChange::RemoveClosingDimension { closing_dimension } => {
            let at = measure_at(t, closing_dimension, cmd)?;
            t.measures.remove(at).id
        }
        StudyChange::AddCase { case, at } => super::tolerance_study_cases::add(s, t, case, *at, cmd)?,
        StudyChange::EditCase { case, set } => super::tolerance_study_cases::edit(s, t, case, set, cmd)?,
        StudyChange::RemoveCase { case } => {
            let at = super::tolerance_study_cases::case_at(t, case, cmd)?;
            t.cases.remove(at).id
        }
        StudyChange::Move { row, to } => {
            let rows = t.variables.iter().map(|v| (v.id.as_str(), v.name.as_str()));
            let rows = rows.chain(t.measures.iter().map(|m| (m.id.as_str(), m.name.as_str())));
            let rows = rows.chain(t.cases.iter().map(|c| (c.id.as_str(), c.name.as_str())));
            let at = find(rows, row, "row", cmd)?;
            let (variables, measures) = (t.variables.len(), t.measures.len());
            let id = t.row_ids().nth(at).map(str::to_owned).unwrap_or_default();
            if at < variables {
                move_to(&mut t.variables, at, *to);
            } else if at < variables + measures {
                move_to(&mut t.measures, at - variables, *to);
            } else {
                move_to(&mut t.cases, at - variables - measures, *to);
            }
            id
        }
    };
    Ok(Some(id))
}

/// Refuses a source that gives no length now, except one the study `before` reads already: a study
/// with a lost source can still be renamed, or repaired row by row. A case's own source may need the
/// case's state of the design, so there only a lost one is refused.
fn check_sources(s: &Session, t: &ToleranceStudy, before: Option<&ToleranceStudy>, cmd: &str) -> Result<()> {
    let kept: Vec<&NominalSource> = before.iter().flat_map(|t| t.sources()).map(|(_, source)| source).collect();
    let mut sources = Sources::of_study(s, Pose::Designed);
    for (i, row) in t.variables.iter().enumerate().filter(|(_, row)| !kept.contains(&&row.nominal)) {
        sources.nominal(&row.nominal).map_err(|e| bad(cmd, format!("{}: {}", study::row("variables", i, &row.name), e.why)))?;
    }
    for (i, case) in t.cases.iter().enumerate() {
        for (c, source) in case.changes.iter().enumerate().filter_map(|(c, change)| Some((c, change.nominal.as_ref()?))) {
            if !kept.contains(&source)
                && let Err(e) = sources.nominal(source)
                && e.state == StudyLinkState::Lost
            {
                return Err(bad(cmd, format!("{}: changes[{c}]: {}", study::row("cases", i, &case.name), e.why)));
            }
        }
    }
    Ok(())
}

/// `given` as a study's name, when no other study than the one at `own` has it.
fn free_name(s: &Session, given: &str, own: Option<usize>, cmd: &str) -> Result<String> {
    let name = given.trim();
    solidcraft_doc::tolerance_study::check_name(name).map_err(|e| invalid(cmd, e))?;
    if s.doc.tolerance_studies.iter().enumerate().any(|(i, t)| Some(i) != own && t.name == name) {
        return Err(bad(cmd, format!("there is already a tolerance study `{name}`")));
    }
    Ok(name.to_string())
}

fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let params: ToleranceStudyCreateParams = crate::schema::read(CREATE, p)?;
    if s.doc.tolerance_studies.len() >= MAX_STUDIES {
        return Err(bad(CREATE, format!("a design holds at most {MAX_STUDIES} tolerance studies")));
    }
    let name = params.name.as_deref().map(|name| free_name(s, name, None, CREATE)).transpose()?;
    let mut study = match (&params.copy_of, &params.variables, &params.closing_dimensions) {
        (Some(key), None, None) if params.cases.is_none() => {
            // A copy keeps a source that is lost: it is as good as the study it is made from.
            let from = saved(s, key, CREATE)?;
            let taken = |n: &str| s.doc.tolerance_studies.iter().any(|t| t.name == n);
            let name = match name {
                Some(name) => name,
                None => free_name(s, &solidcraft_doc::copy_name(&from.name, taken), None, CREATE)?,
            };
            ToleranceStudy { name, ..from.clone() }
        }
        (None, Some(variables), Some(closing_dimensions)) => {
            let name = name.unwrap_or_else(|| super::motion::free_name("Tolerance Study ", s.doc.tolerance_studies.iter().map(|t| t.name.as_str())));
            let mut study =
                ToleranceStudy { id: solidcraft_doc::ids::ObjectId::NIL, name, variables: Vec::new(), measures: Vec::new(), cases: Vec::new() };
            for input in variables {
                add_variable(&mut study, input, None, CREATE)?;
            }
            for input in closing_dimensions {
                add_measure(&mut study, input, None, CREATE)?;
            }
            for input in params.cases.iter().flatten() {
                super::tolerance_study_cases::add(s, &mut study, input, None, CREATE)?;
            }
            check_sources(s, &study, None, CREATE)?;
            study
        }
        _ => return Err(bad(CREATE, "give `variables` and `closing_dimensions`, or `copy_of`")),
    };
    study.validate().map_err(|e| invalid(CREATE, e))?;
    study.id = s.doc_mut().new_object_id()?;
    let named = |id: &String, name: &String| StudyRowNamed { id: id.clone(), name: name.clone() };
    let created = ToleranceStudyCreated {
        study: study.id,
        name: study.name.clone(),
        variables: study.variables.iter().map(|v| named(&v.id, &v.name)).collect(),
        closing_dimensions: study.measures.iter().map(|m| named(&m.id, &m.name)).collect(),
        cases: study.cases.iter().map(super::tolerance_study_cases::named).collect(),
        param_warnings: Vec::new(),
    };
    s.doc_mut().tolerance_studies.push(study);
    reply(CREATE, created)
}

fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    let params: ToleranceStudyEditParams = crate::schema::read(EDIT, p)?;
    if params.changes.is_empty() || params.changes.len() > MAX_CHANGES {
        return Err(bad(EDIT, format!("`changes` must contain 1 to {MAX_CHANGES} changes")));
    }
    let at = index(s, &params.study, EDIT)?;
    let before = saved(s, &params.study, EDIT)?;
    let mut after = before.clone();
    let mut changed: Vec<String> = Vec::new();
    for (i, one) in params.changes.iter().enumerate() {
        let id = change(s, at, &mut after, one, EDIT).map_err(|e| at_place(e, &format!("changes[{i}]"), EDIT))?;
        changed.extend(id.filter(|id| !changed.contains(id)));
    }
    after.validate().map_err(|e| invalid(EDIT, e))?;
    check_sources(s, &after, Some(before), EDIT)?;
    let edited = ToleranceStudyEdited { study: after.id, name: after.name.clone(), changed, param_warnings: Vec::new() };
    // An edit that changes nothing leaves the document shared, or it adds an empty undo step.
    if after != *before
        && let Some(study) = s.doc_mut().tolerance_studies.get_mut(at)
    {
        *study = after;
    }
    reply(EDIT, edited)
}

fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    let params: ToleranceStudyKeyParams = crate::schema::read(REMOVE, p)?;
    let at = index(s, &params.study, REMOVE)?;
    let gone = s.doc_mut().tolerance_studies.remove(at);
    reply(REMOVE, ToleranceStudyRemoved { study: gone.id, name: gone.name, param_warnings: Vec::new() })
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    let ToleranceStudyListParams {} = crate::schema::read(LIST, p)?;
    let mut sources = Sources::of_study(s, Pose::Designed);
    let summary = |t: &ToleranceStudy| ToleranceStudySummary {
        study: t.id,
        name: t.name.clone(),
        variables: t.variables.len(),
        closing_dimensions: t.measures.len(),
        lost_rows: t.variables.iter().filter(|v| sources.nominal(&v.nominal).is_err_and(|e| e.state == StudyLinkState::Lost)).count(),
        cases: t.cases.len(),
        lost_cases: t.cases.iter().filter(|c| super::tolerance_study_cases::lost(s, c, &mut sources).is_some()).count(),
    };
    let studies = s.doc.tolerance_studies.iter().map(summary).collect();
    reply(LIST, ToleranceStudyListed { studies, param_warnings: Vec::new() })
}

fn shown_variable(v: &StudyVariable, sources: &mut Sources<'_>) -> Result<StudyVariableShown> {
    let limits = v.limits.mm().map_err(|e| invalid(INSPECT, e))?;
    let read = sources.nominal(&v.nominal);
    let state = match &read {
        Err(e) => e.state,
        Ok(_) if v.nominal.is_typed() => StudyLinkState::Fixed,
        Ok(_) => StudyLinkState::Linked,
    };
    let (expression, drawing_dimension) = match &v.nominal {
        NominalSource::Expression(text) => (Some(text.clone()), None),
        NominalSource::DrawingDimension(at) => (None, Some((*at).into())),
    };
    Ok(StudyVariableShown {
        id: v.id.clone(),
        name: v.name.clone(),
        state,
        reason: read.as_ref().err().map(|e| e.why.clone()),
        nominal: read.ok(),
        expression,
        drawing_dimension,
        plus: limits.upper,
        minus: limits.lower,
    })
}

fn shown_measure(m: &StudyMeasure) -> Result<StudyClosingShown> {
    let StudyEquation::Linear(terms) = &m.equation;
    let term = |t: &StudyTerm| StudyTermShown { variable: t.variable.clone(), coefficient: t.factor };
    let requirement = m.requirement.as_ref().map(SavedRequirement::mm).transpose().map_err(|e| invalid(INSPECT, e))?;
    Ok(StudyClosingShown {
        id: m.id.clone(),
        name: m.name.clone(),
        equation: StudyEquationShown::Linear { terms: terms.iter().map(term).collect() },
        requirement: requirement.map(|r| StudyRequirement { min: r.min, max: r.max }),
    })
}

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let params: ToleranceStudyInspectParams = crate::schema::read(INSPECT, p)?;
    let study = saved(s, &params.study, INSPECT)?;
    let read = |s: &Session, t: &ToleranceStudy, pose: &Pose| {
        let mut sources = Sources::of_study(s, pose.clone());
        t.variables.iter().map(|v| shown_variable(v, &mut sources)).collect::<Result<Vec<_>>>()
    };
    let case = params.case.as_deref().map(|key| super::tolerance_study_cases::case(study, key, INSPECT)).transpose()?;
    let variables = match case {
        None => read(s, study, &Pose::Designed)?,
        Some(case) => {
            let place = format!("study `{}`, case `{}`", study.name, case.name);
            let read = |s: &Session| read(s, &study.in_case(case), &case.pose);
            super::tolerance_study_cases::on_copy(s, case, INSPECT, read).map_err(|e| at_place(e, &place, INSPECT))?.1
        }
    };
    let mut sources = Sources::of_study(s, Pose::Designed);
    let shown = ToleranceStudyInspected {
        study: study.id,
        name: study.name.clone(),
        case: case.map(super::tolerance_study_cases::named),
        variables,
        closing_dimensions: study.measures.iter().map(shown_measure).collect::<Result<_>>()?,
        cases: study.cases.iter().map(|c| super::tolerance_study_cases::shown(s, c, &mut sources, INSPECT)).collect::<Result<_>>()?,
        param_warnings: Vec::new(),
    };
    reply(INSPECT, shown)
}
