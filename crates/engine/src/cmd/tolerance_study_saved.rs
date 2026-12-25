//! The commands that save tolerance studies with the design (#36587): `tolerance.study.create`,
//! `edit`, `list`, `inspect` and `remove`. The record ([`solidcraft_doc::tolerance_study`]) is the
//! definition `tolerance.study.evaluate` takes; [`record_of`] and [`definition_of`] turn one into the
//! other. A study's sources are read by [`super::tolerance_source`].

use serde_json::{Value, json};
use solidcraft_doc::drawing_view::Pose;
use solidcraft_doc::ids::ObjectId;
use solidcraft_doc::tolerance_study::{
    LengthPair, MAX_STUDIES, NominalSource, StudyEquation, StudyLimits, StudyMeasure, StudyReading as SavedReading, StudyRequirement, StudyTerm,
    StudyVariable, ToleranceStudy,
};
use solidcraft_feature_tolerance::study::{MAX_CLOSING_DIMENSIONS, MAX_VARIABLES, StudyRefusal, shown};

use super::CommandSpec;
use super::tolerance_source::{SourceError, Sources};
use super::tolerance_study::evaluated;
use crate::params::{bad, unique_reference};
use crate::schema::tolerance_study::{
    StudyDefinition, StudyEquationInput, StudyLimitPair, StudyLimitsInput, StudyMeasureInput, StudyNominalInput, StudyReading, StudyRequirementInput,
    StudyTermInput, StudyVariableInput,
};
use crate::schema::tolerance_study_saved::{
    StudyChange, StudyLinkState, StudyMeasureSet, StudyRowState, StudyVariableSet, ToleranceStudyCreateParams, ToleranceStudyEditParams,
    ToleranceStudyEdited, ToleranceStudyInspectParams, ToleranceStudyInspected, ToleranceStudyKeyParams, ToleranceStudyListParams,
    ToleranceStudyListed, ToleranceStudyNamed, ToleranceStudySummary,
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
        .output(output_schema_for::<ToleranceStudyNamed>)
        .params(
            "definition (as `tolerance.study.evaluate` takes it), cases?: [{id, name?, configuration?: row id|name, pose?: [{joint, values}] | \
             {study, step}, changes?: [{variable: id, nominal?, limits?}]}], or copy_of: id|name (a saved study), name? (the copy's) → study: id, name, \
             variables and measures: [ids]. The study is saved with the design. Its expressions and drawing dimensions stay linked: they are \
             read each time, and what they come to is never saved. One undo step",
        ),
    CommandSpec::new(EDIT, "Edit Tolerance Study", crate::checked!("tolerance.study.edit", edit))
        .icon("edit")
        .contract(&TypedContract::<ToleranceStudyEditParams>::new())
        .output(output_schema_for::<ToleranceStudyEdited>)
        .params(
            "study: id|name, changes: [{op: rename, name} | {op: add_variable, variable: {id, …}, at?} | {op: edit_variable, variable: id, \
             set: {name?, nominal?, limits?}} | {op: move_variable, variable: id, to} | {op: remove_variable, variable: id} | \
             {op: add_measure, measure: {id, …}, at?} | {op: edit_measure, measure: id, set: {name?, equation?, requirement?, reading?}} \
             (null removes a requirement or reading) | {op: move_measure, measure: id, to} | {op: remove_measure, measure: id} | {op: add_case, case: {id, …}, at?} | \
             {op: edit_case, case: id, set: {name?, configuration?, pose?, changes?}} | {op: move_case, case: id, to} | {op: remove_case, case: id}] (1..=1000) \
             → study, name, changed: [row ids]. All changes or none. One undo step",
        ),
    CommandSpec::new(LIST, "List Tolerance Studies", crate::checked!("tolerance.study.list", list))
        .icon("list")
        .noundo()
        .read_only()
        .contract(&TypedContract::<ToleranceStudyListParams>::new())
        .output(output_schema_for::<ToleranceStudyListed>)
        .params("→ studies: [{study: id, name, variables, measures, lost_rows: how many rows lost a source, cases, lost_cases}]"),
    CommandSpec::new(INSPECT, "Inspect Tolerance Study", crate::checked!("tolerance.study.inspect", inspect))
        .icon("measure")
        .noundo()
        .read_only()
        .contract(&TypedContract::<ToleranceStudyInspectParams>::new())
        .output(output_schema_for::<ToleranceStudyInspected>)
        .params(
            "study: id|name, case?: id (shows the rows in it) → study, definition (as create takes it), variables and measures: [{id, \
             state: fixed|linked|lost|suppressed|ambiguous|inexact|other_state|unreadable, nominal?: mm now, reason?}], cases: [{id, name, state: linked|lost, configuration?, pose?, changes, reason?}]",
        ),
    CommandSpec::new(REMOVE, "Remove Tolerance Study", crate::checked!("tolerance.study.remove", remove))
        .icon("delete")
        .contract(&TypedContract::<ToleranceStudyKeyParams>::new())
        .output(output_schema_for::<ToleranceStudyNamed>)
        .params("study: id|name → study: the removed id, name, variables and measures: [ids]. One undo step"),
];

fn reply(cmd: &str, reply: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(reply).map_err(|e| EngineError::Internal(cmd.to_string(), e.to_string()))
}

/// A record's refusal as this command's.
fn invalid(cmd: &str, e: solidcraft_doc::DocError) -> EngineError {
    match e {
        solidcraft_doc::DocError::Invalid(why) => bad(cmd, why),
        other => bad(cmd, other.to_string()),
    }
}

/// `e` with `place` before its message.
pub(super) fn at_place(e: EngineError, place: &str, cmd: &str) -> EngineError {
    match e {
        EngineError::BadParams { msg, .. } => bad(cmd, format!("{place}, {msg}")),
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
    unique_reference(cmd, "tolerance study", &key, found)?.ok_or_else(|| bad(cmd, format!("no tolerance study `{}`", shown(&key))))
}

/// The study `key` names.
pub(super) fn saved<'a>(s: &'a Session, key: &Value, cmd: &str) -> Result<&'a ToleranceStudy> {
    s.doc.tolerance_studies.get(index(s, key, cmd)?).ok_or_else(|| bad(cmd, "the study was removed while it was read"))
}

// Definition to record and back. Every struct is taken apart field by field: a field that is added to
// one has to be saved by the other too, or this stops building.

pub(super) fn nominal_of(input: &StudyNominalInput) -> NominalSource {
    match input {
        StudyNominalInput::Expression(text) => NominalSource::Expression(text.clone()),
        StudyNominalInput::DrawingDimension(at) => NominalSource::DrawingDimension(at.into()),
    }
}

pub(super) fn limits_of(input: &StudyLimitsInput) -> StudyLimits {
    let pair = |StudyLimitPair { lower, upper }: &StudyLimitPair| LengthPair { lower: lower.clone(), upper: upper.clone() };
    match input {
        StudyLimitsInput::Deviations(p) => StudyLimits::Deviations(pair(p)),
        StudyLimitsInput::Sizes(p) => StudyLimits::Sizes(pair(p)),
        StudyLimitsInput::Exact => StudyLimits::Exact,
    }
}

fn variable_of(StudyVariableInput { id, name, nominal, limits }: &StudyVariableInput) -> StudyVariable {
    StudyVariable { id: id.clone(), name: name.clone(), nominal: nominal_of(nominal), limits: limits_of(limits) }
}

fn equation_of(StudyEquationInput { linear, constant }: &StudyEquationInput) -> StudyEquation {
    let term = |StudyTermInput { variable, factor }: &StudyTermInput| StudyTerm { variable: variable.clone(), factor: *factor };
    StudyEquation { linear: linear.iter().map(term).collect(), constant: constant.clone() }
}

fn requirement_of(StudyRequirementInput { lower, upper, target }: &StudyRequirementInput) -> StudyRequirement {
    StudyRequirement { lower: lower.clone(), upper: upper.clone(), target: target.clone() }
}

fn reading_of(reading: StudyReading) -> SavedReading {
    match reading {
        StudyReading::Diametral => SavedReading::Diametral,
        StudyReading::Radial => SavedReading::Radial,
    }
}

fn measure_of(StudyMeasureInput { id, name, equation, requirement, reading }: &StudyMeasureInput) -> StudyMeasure {
    StudyMeasure {
        id: id.clone(),
        name: name.clone(),
        equation: equation_of(equation),
        requirement: requirement.as_ref().map(requirement_of),
        reading: reading.map(reading_of),
    }
}

/// The record of a definition, without an id yet.
fn record_of(StudyDefinition { name: _, variables, measures }: &StudyDefinition, name: String) -> ToleranceStudy {
    ToleranceStudy {
        id: ObjectId::NIL,
        name,
        variables: variables.iter().map(variable_of).collect(),
        measures: measures.iter().map(measure_of).collect(),
        cases: Vec::new(),
    }
}

/// The definition a record was made from.
pub(super) fn definition_of(t: &ToleranceStudy) -> StudyDefinition {
    let pair = |LengthPair { lower, upper }: &LengthPair| StudyLimitPair { lower: lower.clone(), upper: upper.clone() };
    let variable = |StudyVariable { id, name, nominal, limits }: &StudyVariable| StudyVariableInput {
        id: id.clone(),
        name: name.clone(),
        nominal: match nominal {
            NominalSource::Expression(text) => StudyNominalInput::Expression(text.clone()),
            NominalSource::DrawingDimension(at) => StudyNominalInput::DrawingDimension((*at).into()),
        },
        limits: match limits {
            StudyLimits::Deviations(p) => StudyLimitsInput::Deviations(pair(p)),
            StudyLimits::Sizes(p) => StudyLimitsInput::Sizes(pair(p)),
            StudyLimits::Exact => StudyLimitsInput::Exact,
        },
    };
    let measure = |StudyMeasure { id, name, equation: StudyEquation { linear, constant }, requirement, reading }: &StudyMeasure| StudyMeasureInput {
        id: id.clone(),
        name: name.clone(),
        equation: StudyEquationInput {
            linear: linear.iter().map(|StudyTerm { variable, factor }| StudyTermInput { variable: variable.clone(), factor: *factor }).collect(),
            constant: constant.clone(),
        },
        requirement: requirement.as_ref().map(|StudyRequirement { lower, upper, target }| StudyRequirementInput {
            lower: lower.clone(),
            upper: upper.clone(),
            target: target.clone(),
        }),
        reading: reading.map(|reading| match reading {
            SavedReading::Diametral => StudyReading::Diametral,
            SavedReading::Radial => StudyReading::Radial,
        }),
    };
    StudyDefinition {
        name: Some(t.name.clone()),
        variables: t.variables.iter().map(variable).collect(),
        measures: t.measures.iter().map(measure).collect(),
    }
}

/// The place of the row with id `key` among `ids`.
pub(super) fn find<'a>(mut ids: impl Iterator<Item = &'a String>, key: &str, what: &str, cmd: &str) -> Result<usize> {
    ids.position(|id| id == key).ok_or_else(|| bad(cmd, format!("the study has no {what} with the id `{}`", shown(key))))
}

pub(super) fn variable_at(t: &ToleranceStudy, key: &str, cmd: &str) -> Result<usize> {
    find(t.variables.iter().map(|v| &v.id), key, "variable", cmd)
}

fn measure_at(t: &ToleranceStudy, key: &str, cmd: &str) -> Result<usize> {
    find(t.measures.iter().map(|m| &m.id), key, "measure", cmd)
}

/// Puts `row` at place `at` of `rows`, last by default, if `rows` has fewer than `most`.
pub(super) fn insert<T>(rows: &mut Vec<T>, row: T, at: Option<usize>, most: usize, full: impl FnOnce() -> EngineError) -> Result<()> {
    if rows.len() >= most {
        return Err(full());
    }
    rows.insert(at.unwrap_or(rows.len()).min(rows.len()), row);
    Ok(())
}

/// Moves the row at `from` of `rows` to `to`, the last place at most.
pub(super) fn move_to<T>(rows: &mut Vec<T>, from: usize, to: usize) {
    if from < rows.len() {
        let row = rows.remove(from);
        rows.insert(to.min(rows.len()), row);
    }
}

fn set_variable(v: &mut StudyVariable, StudyVariableSet { name, nominal, limits }: &StudyVariableSet) {
    if let Some(name) = name {
        v.name = Some(name.clone());
    }
    if let Some(nominal) = nominal {
        v.nominal = nominal_of(nominal);
    }
    if let Some(limits) = limits {
        v.limits = limits_of(limits);
    }
}

fn set_measure(m: &mut StudyMeasure, StudyMeasureSet { name, equation, requirement, reading }: &StudyMeasureSet) {
    if let Some(name) = name {
        m.name = Some(name.clone());
    }
    if let Some(equation) = equation {
        m.equation = equation_of(equation);
    }
    if let Some(requirement) = requirement {
        m.requirement = requirement.as_ref().map(requirement_of);
    }
    if let Some(reading) = reading {
        m.reading = reading.map(reading_of);
    }
}

fn check_unused(t: &ToleranceStudy, variable: &str, cmd: &str) -> Result<()> {
    match t.measures.iter().find(|m| m.equation.linear.iter().any(|term| term.variable == variable)) {
        Some(m) => return Err(bad(cmd, format!("variable `{variable}` is in the equation of measure `{}`: change that first", m.shown_name()))),
        None => {}
    }
    match t.cases.iter().find(|c| c.changes.iter().any(|change| change.variable == variable)) {
        Some(c) => Err(bad(cmd, format!("case `{}` changes variable `{variable}`: change that first", c.shown_name()))),
        None => Ok(()),
    }
}

/// Makes one change of the study at place `own`. The id of the row it is about, if it is about one.
fn change(s: &Session, own: usize, t: &mut ToleranceStudy, change: &StudyChange, cmd: &str) -> Result<Option<String>> {
    let id = match change {
        StudyChange::Rename { name } => {
            t.name = free_name(s, name, Some(own), cmd)?;
            return Ok(None);
        }
        StudyChange::AddVariable { variable, at } => {
            insert(&mut t.variables, variable_of(variable), *at, MAX_VARIABLES, || bad(cmd, StudyRefusal::TooManyVariables.to_string()))?;
            &variable.id
        }
        StudyChange::EditVariable { variable, set } => {
            let at = variable_at(t, variable, cmd)?;
            t.variables.get_mut(at).into_iter().for_each(|v| set_variable(v, set));
            variable
        }
        StudyChange::MoveVariable { variable, to } => {
            let at = variable_at(t, variable, cmd)?;
            move_to(&mut t.variables, at, *to);
            variable
        }
        StudyChange::RemoveVariable { variable } => {
            let at = variable_at(t, variable, cmd)?;
            check_unused(t, variable, cmd)?;
            t.variables.remove(at);
            variable
        }
        StudyChange::AddMeasure { measure, at } => {
            let full = || bad(cmd, StudyRefusal::TooManyClosingDimensions.to_string());
            insert(&mut t.measures, measure_of(measure), *at, MAX_CLOSING_DIMENSIONS, full)?;
            &measure.id
        }
        StudyChange::EditMeasure { measure, set } => {
            let at = measure_at(t, measure, cmd)?;
            t.measures.get_mut(at).into_iter().for_each(|m| set_measure(m, set));
            measure
        }
        StudyChange::MoveMeasure { measure, to } => {
            let at = measure_at(t, measure, cmd)?;
            move_to(&mut t.measures, at, *to);
            measure
        }
        StudyChange::RemoveMeasure { measure } => {
            let at = measure_at(t, measure, cmd)?;
            t.measures.remove(at);
            measure
        }
        StudyChange::AddCase { case, at } => {
            super::tolerance_study_cases::add(s, t, case, *at, cmd)?;
            &case.id
        }
        StudyChange::EditCase { case, set } => {
            super::tolerance_study_cases::edit(s, t, case, set, cmd)?;
            case
        }
        StudyChange::MoveCase { case, to } => {
            let at = super::tolerance_study_cases::case_at(t, case, cmd)?;
            move_to(&mut t.cases, at, *to);
            case
        }
        StudyChange::RemoveCase { case } => {
            let at = super::tolerance_study_cases::case_at(t, case, cmd)?;
            t.cases.remove(at);
            case
        }
    };
    Ok(Some(id.clone()))
}

/// Everything of the design a study reads: its expressions and its drawing dimensions.
fn sources(t: &ToleranceStudy) -> Vec<NominalSource> {
    let texts = t.texts().into_iter().map(|(_, text)| NominalSource::Expression(text.to_owned()));
    let changed = t.cases.iter().flat_map(|c| &c.changes).filter_map(|change| change.nominal.as_ref());
    let dimensions = t.variables.iter().map(|v| &v.nominal).chain(changed).filter(|n| n.text().is_none()).cloned();
    texts.chain(dimensions).collect()
}

/// Refuses a study that cannot be evaluated now, unless all that stops it is sources the study `before`
/// has too: a study with a lost source can still be renamed, or repaired row by row.
fn check_edit(s: &Session, t: &ToleranceStudy, before: &ToleranceStudy) -> Result<()> {
    super::tolerance_study_cases::check(s, t, &sources(before), EDIT)?;
    let t = &ToleranceStudy { cases: Vec::new(), ..t.clone() };
    let Err(why) = evaluated(s, &definition_of(t), Pose::Designed) else { return Ok(()) };
    let kept = sources(before);
    let mut read = Sources::of_study(s, Pose::Designed);
    let failing: Vec<NominalSource> = sources(t).into_iter().filter(|source| read.nominal(source).is_err()).collect();
    if !failing.is_empty() && failing.iter().all(|source| kept.contains(source)) { Ok(()) } else { Err(at_command(why, EDIT)) }
}

/// A refusal of the evaluation as command `cmd`'s.
fn at_command(e: EngineError, cmd: &str) -> EngineError {
    match e {
        EngineError::BadParams { msg, .. } => bad(cmd, msg),
        other => other,
    }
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

fn named(t: &ToleranceStudy) -> ToleranceStudyNamed {
    ToleranceStudyNamed {
        study: t.id,
        name: t.name.clone(),
        variables: t.variables.iter().map(|v| v.id.clone()).collect(),
        measures: t.measures.iter().map(|m| m.id.clone()).collect(),
        cases: t.cases.iter().map(|c| c.id.clone()).collect(),
    }
}

fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let params: ToleranceStudyCreateParams = crate::schema::read(CREATE, p)?;
    if s.doc.tolerance_studies.len() >= MAX_STUDIES {
        return Err(bad(CREATE, format!("a design holds at most {MAX_STUDIES} tolerance studies")));
    }
    let names = || s.doc.tolerance_studies.iter().map(|t| t.name.as_str());
    let mut study = match (&params.definition, &params.copy_of, &params.name) {
        (Some(definition), None, None) => {
            let name = match &definition.name {
                Some(name) => free_name(s, name, None, CREATE)?,
                None => super::motion::free_name("Tolerance Study ", names()),
            };
            // The record's rules first: they count the rows before one is read.
            let mut study = record_of(definition, name);
            for case in params.cases.iter().flatten() {
                super::tolerance_study_cases::add(s, &mut study, case, None, CREATE)?;
            }
            study.validate().map_err(|e| invalid(CREATE, e))?;
            evaluated(s, definition, Pose::Designed).map_err(|e| at_command(e, CREATE))?;
            super::tolerance_study_cases::check(s, &study, &[], CREATE)?;
            study
        }
        // A copy keeps a source that is lost: it is as good as the study it is made from.
        (None, Some(key), name) if params.cases.is_none() => {
            let from = saved(s, key, CREATE)?;
            let copy = || solidcraft_doc::copy_name(&from.name, |n| names().any(|name| name == n));
            ToleranceStudy { name: free_name(s, &name.clone().unwrap_or_else(copy), None, CREATE)?, ..from.clone() }
        }
        _ => return Err(bad(CREATE, "give a `definition`, perhaps with `cases`, or `copy_of`, perhaps with the copy's `name`")),
    };
    study.id = s.doc_mut().new_object_id()?;
    let created = named(&study);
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
        let id = change(s, at, &mut after, one, EDIT).map_err(|e| at_place(e, &format!("change {}", i.saturating_add(1)), EDIT))?;
        changed.extend(id.filter(|id| !changed.contains(id)));
    }
    after.validate().map_err(|e| invalid(EDIT, e))?;
    check_edit(s, &after, before)?;
    let edited = ToleranceStudyEdited { study: after.id, name: after.name.clone(), changed };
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
    reply(REMOVE, named(&gone))
}

/// How a row with these expressions stands, after its nominal size (`first`) if it is a variable.
fn row_state(
    id: &str,
    first: Option<(&NominalSource, std::result::Result<f64, SourceError>)>,
    texts: &[&str],
    sources: &Sources<'_>,
) -> StudyRowState {
    let nominal = first.as_ref().and_then(|(_, read)| read.as_ref().ok().copied());
    let reads = |text: &str| !solidcraft_doc::expr::references(text).is_empty();
    let linked = first.as_ref().is_some_and(|(source, _)| source.text().is_none_or(reads)) || texts.iter().any(|text| reads(text));
    let failed = first.and_then(|(_, read)| read.err()).or_else(|| texts.iter().find_map(|text| sources.read(text).err()));
    let state = match &failed {
        Some(e) => e.state,
        None if linked => StudyLinkState::Linked,
        None => StudyLinkState::Fixed,
    };
    StudyRowState { id: id.to_string(), state, nominal, reason: failed.map(|e| e.why) }
}

/// How each variable and each measure of `t` stands.
fn states(t: &ToleranceStudy, sources: &mut Sources<'_>) -> (Vec<StudyRowState>, Vec<StudyRowState>) {
    let mut variables = Vec::with_capacity(t.variables.len());
    for v in &t.variables {
        let nominal = sources.nominal(&v.nominal);
        variables.push(row_state(&v.id, Some((&v.nominal, nominal)), &v.limits.texts(), sources));
    }
    let measures = t.measures.iter().map(|m| row_state(&m.id, None, &m.texts(), sources)).collect();
    (variables, measures)
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    let ToleranceStudyListParams {} = crate::schema::read(LIST, p)?;
    let mut sources = Sources::of_study(s, Pose::Designed);
    let mut studies = Vec::with_capacity(s.doc.tolerance_studies.len());
    for t in &s.doc.tolerance_studies {
        let (variables, measures) = states(t, &mut sources);
        studies.push(ToleranceStudySummary {
            study: t.id,
            name: t.name.clone(),
            variables: t.variables.len(),
            measures: t.measures.len(),
            lost_rows: variables.iter().chain(&measures).filter(|row| row.state == StudyLinkState::Lost).count(),
            cases: t.cases.len(),
            lost_cases: t.cases.iter().filter(|c| super::tolerance_study_cases::lost(s, c, &mut sources).is_some()).count(),
        });
    }
    reply(LIST, ToleranceStudyListed { studies })
}

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let params: ToleranceStudyInspectParams = crate::schema::read(INSPECT, p)?;
    let t = saved(s, &params.study, INSPECT)?;
    let (variables, measures) = match params.case.as_deref().map(|id| super::tolerance_study_cases::case(t, id, INSPECT)).transpose()? {
        None => states(t, &mut Sources::of_study(s, Pose::Designed)),
        Some(case) => {
            let place = format!("study `{}`, case `{}`", t.name, case.shown_name());
            let read = |s: &Session| Ok(states(&t.in_case(case), &mut Sources::of_study(s, case.pose.clone())));
            super::tolerance_study_cases::on_copy(s, case, INSPECT, read).map_err(|e| at_place(e, &place, INSPECT))?.1
        }
    };
    let mut sources = Sources::of_study(s, Pose::Designed);
    let cases = t.cases.iter().map(|c| super::tolerance_study_cases::shown_case(s, c, &mut sources)).collect();
    // The record is saved in the form create takes.
    let definition = json!({"name": t.name, "variables": t.variables, "measures": t.measures});
    reply(INSPECT, ToleranceStudyInspected { study: t.id, definition, variables, measures, cases })
}
