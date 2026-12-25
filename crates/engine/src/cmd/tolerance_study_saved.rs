//! The commands that save tolerance studies with the design (#36587): `tolerance.study.create`,
//! `edit`, `list`, `inspect` and `remove`. The record is [`solidcraft_doc::tolerance_study`]'s, a
//! study's sources are read by [`super::tolerance_source`], and `tolerance.study.evaluate`
//! ([`super::tolerance_study`]) takes a saved study by id or name.

use serde_json::Value;
use solidcraft_doc::drawing_view::Pose;
use solidcraft_doc::tolerance_study::{
    MAX_STUDIES, NominalSource, StudyCase, StudyClosing, StudyEquation, StudyRequirement as SavedRequirement, StudyTerm, StudyVariable,
    ToleranceStudy,
};
use solidcraft_feature_tolerance::study::equation::MAX_TERMS;
use solidcraft_feature_tolerance::study::{self, MAX_CLOSING_DIMENSIONS, MAX_VARIABLES, StudyRefusal};

use super::CommandSpec;
use super::tolerance_source::{SourceError, Sources};
use super::tolerance_study::{limits, source};
use crate::params::{bad, unique_reference};
use crate::schema::tolerance_study::{StudyClosingInput, StudyEquationInput, StudyRequirement, StudyTermInput, StudyVariableInput};
use crate::schema::tolerance_study_saved::{
    StudyCaseShown, StudyClosingShown, StudyEquationShown, StudyLinkState, StudyTermShown, StudyVariableShown, ToleranceStudyCreateParams,
    ToleranceStudyEditParams, ToleranceStudyInspected, ToleranceStudyKeyParams, ToleranceStudyListParams, ToleranceStudyListed, ToleranceStudyNamed,
    ToleranceStudySummary,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CREATE: &str = "tolerance.study.create";
const EDIT: &str = "tolerance.study.edit";
const LIST: &str = "tolerance.study.list";
const INSPECT: &str = "tolerance.study.inspect";
const REMOVE: &str = "tolerance.study.remove";

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new(CREATE, "Save Tolerance Study", crate::checked!("tolerance.study.create", create))
        .icon("measure")
        .contract(&TypedContract::<ToleranceStudyCreateParams>::new())
        .output(output_schema_for::<ToleranceStudyNamed>)
        .params(
            "name?, variables, closing_dimensions, cases? (as `tolerance.study.evaluate` takes them) → study: id, name. The study is saved with the \
             design. A parameter or drawing dimension stays linked: its value is read each time and never saved. One undo step",
        ),
    CommandSpec::new(EDIT, "Edit Tolerance Study", crate::checked!("tolerance.study.edit", edit))
        .icon("edit")
        .contract(&TypedContract::<ToleranceStudyEditParams>::new())
        .output(output_schema_for::<ToleranceStudyNamed>)
        .params(
            "study: id|name, name?, variables?, closing_dimensions?, cases? (a list that is given replaces the whole list; what is left out stays) \
             → study: id, name. One undo step",
        ),
    CommandSpec::new(LIST, "List Tolerance Studies", crate::checked!("tolerance.study.list", list))
        .icon("list")
        .noundo()
        .read_only()
        .contract(&TypedContract::<ToleranceStudyListParams>::new())
        .output(output_schema_for::<ToleranceStudyListed>)
        .params("→ studies: [{study: id, name, variables, closing_dimensions, cases, lost: [names of variables whose source is gone], lost_cases: [names]}]"),
    CommandSpec::new(INSPECT, "Inspect Tolerance Study", crate::checked!("tolerance.study.inspect", inspect))
        .icon("measure")
        .noundo()
        .read_only()
        .contract(&TypedContract::<ToleranceStudyKeyParams>::new())
        .output(output_schema_for::<ToleranceStudyInspected>)
        .params(
            "study: id|name → study, name, variables: [{name, state: fixed|linked|lost|unreadable, nominal?: mm now, parameter?, \
             drawing_dimension?, plus, minus, reason?}], closing_dimensions: [{name, equation, requirement?}], cases?: [{name, state: linked|lost, configuration?, pose?, reason?}]",
        ),
    CommandSpec::new(REMOVE, "Remove Tolerance Study", crate::checked!("tolerance.study.remove", remove))
        .icon("delete")
        .contract(&TypedContract::<ToleranceStudyKeyParams>::new())
        .output(output_schema_for::<ToleranceStudyNamed>)
        .params("study: id|name → study: the removed id, name. One undo step"),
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

/// The place in the design's list of the study `key` names, by id or name.
pub(super) fn index(s: &Session, key: &Value, cmd: &str) -> Result<usize> {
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

fn variables(given: &[StudyVariableInput], cmd: &str) -> Result<Vec<StudyVariable>> {
    // Counted before a row is read, so that a huge request costs no more than reading it.
    if given.len() > MAX_VARIABLES {
        return Err(bad(cmd, StudyRefusal::TooManyVariables.to_string()));
    }
    given
        .iter()
        .enumerate()
        .map(|(i, input)| {
            // Every field is named: one that is added has to be saved too, or be refused here.
            let StudyVariableInput { name, nominal: _, parameter: _, drawing_dimension: _, tolerance: _, plus: _, minus: _ } = input;
            let limits = limits(i, input, cmd)?;
            Ok(StudyVariable { name: name.trim().to_string(), nominal: source(i, input, cmd)?, lower: limits.lower, upper: limits.upper })
        })
        .collect()
}

fn closing_dimensions(given: &[StudyClosingInput], cmd: &str) -> Result<Vec<StudyClosing>> {
    if given.len() > MAX_CLOSING_DIMENSIONS {
        return Err(bad(cmd, StudyRefusal::TooManyClosingDimensions.to_string()));
    }
    given
        .iter()
        .enumerate()
        .map(|(i, StudyClosingInput { name, equation, requirement })| {
            let StudyEquationInput::Linear { terms } = equation;
            if terms.len() > MAX_TERMS {
                return Err(bad(cmd, format!("{}: `terms` accepts at most {MAX_TERMS} items", study::row("closing_dimensions", i, name))));
            }
            let term = |StudyTermInput { variable, coefficient }: &StudyTermInput| StudyTerm {
                variable: variable.trim().to_string(),
                coefficient: coefficient.unwrap_or(1.0),
            };
            Ok(StudyClosing {
                name: name.trim().to_string(),
                equation: StudyEquation::Linear { terms: terms.iter().map(term).collect() },
                requirement: requirement.map(|StudyRequirement { min, max }| SavedRequirement { min, max }),
            })
        })
        .collect()
}

/// Refuses a source that gives no length now, except one of `kept`: a study with a lost source can
/// still be renamed, or repaired row by row.
fn check_sources(s: &Session, rows: &[StudyVariable], kept: &[StudyVariable], cmd: &str) -> Result<()> {
    let mut sources = Sources::new(s, "variable");
    for (i, row) in rows.iter().enumerate().filter(|(_, row)| !kept.iter().any(|k| k.nominal == row.nominal)) {
        sources.nominal(&row.nominal).map_err(|e| bad(cmd, format!("{}: {}", study::row("variables", i, &row.name), e.why())))?;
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
    let name = match &params.name {
        Some(name) => free_name(s, name, None, CREATE)?,
        None => super::motion::free_name("Tolerance Study ", s.doc.tolerance_studies.iter().map(|t| t.name.as_str())),
    };
    let mut study = ToleranceStudy {
        id: solidcraft_doc::ids::ObjectId::NIL,
        name,
        variables: variables(&params.variables, CREATE)?,
        closing_dimensions: closing_dimensions(&params.closing_dimensions, CREATE)?,
        cases: super::tolerance_study_cases::read(s, params.cases.as_deref().unwrap_or_default(), CREATE)?,
    };
    study.validate().map_err(|e| invalid(CREATE, e))?;
    check_sources(s, &study.variables, &[], CREATE)?;
    study.id = s.doc_mut().new_object_id()?;
    let named = ToleranceStudyNamed { study: study.id, name: study.name.clone(), param_warnings: Vec::new() };
    s.doc_mut().tolerance_studies.push(study);
    reply(CREATE, named)
}

fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    let params: ToleranceStudyEditParams = crate::schema::read(EDIT, p)?;
    let at = index(s, &params.study, EDIT)?;
    let before = saved(s, &params.study, EDIT)?;
    let mut after = before.clone();
    if let Some(name) = &params.name {
        after.name = free_name(s, name, Some(at), EDIT)?;
    }
    if let Some(given) = &params.variables {
        after.variables = variables(given, EDIT)?;
    }
    if let Some(given) = &params.closing_dimensions {
        after.closing_dimensions = closing_dimensions(given, EDIT)?;
    }
    if let Some(given) = &params.cases {
        after.cases = super::tolerance_study_cases::read(s, given, EDIT)?;
    }
    after.validate().map_err(|e| invalid(EDIT, e))?;
    check_sources(s, &after.variables, &before.variables, EDIT)?;
    let named = ToleranceStudyNamed { study: after.id, name: after.name.clone(), param_warnings: Vec::new() };
    // An edit that changes nothing leaves the document shared, or it adds an empty undo step.
    if after != *before
        && let Some(study) = s.doc_mut().tolerance_studies.get_mut(at)
    {
        *study = after;
    }
    reply(EDIT, named)
}

fn remove(s: &mut Session, p: &Value) -> Result<Value> {
    let params: ToleranceStudyKeyParams = crate::schema::read(REMOVE, p)?;
    let at = index(s, &params.study, REMOVE)?;
    let gone = s.doc_mut().tolerance_studies.remove(at);
    reply(REMOVE, ToleranceStudyNamed { study: gone.id, name: gone.name, param_warnings: Vec::new() })
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    let ToleranceStudyListParams {} = crate::schema::read(LIST, p)?;
    let sources = Sources::new(s, "variable");
    let summary = |t: &ToleranceStudy| ToleranceStudySummary {
        study: t.id,
        name: t.name.clone(),
        variables: t.variables.len(),
        closing_dimensions: t.closing_dimensions.len(),
        cases: t.cases.len(),
        lost_cases: t.cases.iter().filter(|c| super::tolerance_study_cases::lost(s, c).is_some()).map(|c| c.name.clone()).collect(),
        lost: t.variables.iter().filter(|v| !sources.exists(&v.nominal)).map(|v| v.name.clone()).collect(),
    };
    let studies = s.doc.tolerance_studies.iter().map(summary).collect();
    reply(LIST, ToleranceStudyListed { studies, param_warnings: Vec::new() })
}

fn shown_variable(v: &StudyVariable, sources: &mut Sources<'_>) -> StudyVariableShown {
    let read = sources.nominal(&v.nominal);
    let (parameter, drawing_dimension) = match &v.nominal {
        NominalSource::Value(_) => (None, None),
        NominalSource::Parameter(name) => (Some(name.clone()), None),
        NominalSource::DrawingDimension(at) => (None, Some((*at).into())),
    };
    let state = match (&v.nominal, &read) {
        (_, Err(SourceError::Lost(_))) => StudyLinkState::Lost,
        (_, Err(SourceError::Unreadable(_))) => StudyLinkState::Unreadable,
        (NominalSource::Value(_), Ok(_)) => StudyLinkState::Fixed,
        (_, Ok(_)) => StudyLinkState::Linked,
    };
    StudyVariableShown {
        name: v.name.clone(),
        state,
        reason: read.as_ref().err().map(|e| e.why().to_string()),
        nominal: read.ok(),
        parameter,
        drawing_dimension,
        plus: v.upper,
        minus: v.lower,
    }
}

fn shown_closing(c: &StudyClosing) -> StudyClosingShown {
    let StudyEquation::Linear { terms } = &c.equation;
    let term = |t: &StudyTerm| StudyTermShown { variable: t.variable.clone(), coefficient: t.coefficient };
    StudyClosingShown {
        name: c.name.clone(),
        equation: StudyEquationShown::Linear { terms: terms.iter().map(term).collect() },
        requirement: c.requirement.map(|r| StudyRequirement { min: r.min, max: r.max }),
    }
}

fn shown_case(s: &Session, c: &StudyCase) -> StudyCaseShown {
    let reason = super::tolerance_study_cases::lost(s, c);
    StudyCaseShown {
        name: c.name.clone(),
        state: if reason.is_some() { StudyLinkState::Lost } else { StudyLinkState::Linked },
        configuration: c.configuration,
        pose: (c.pose != Pose::Designed).then(|| super::drawing_view::pose_value(c.pose.clone())),
        reason,
    }
}

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let params: ToleranceStudyKeyParams = crate::schema::read(INSPECT, p)?;
    let study = saved(s, &params.study, INSPECT)?;
    let mut sources = Sources::new(s, "variable");
    let shown = ToleranceStudyInspected {
        study: study.id,
        name: study.name.clone(),
        variables: study.variables.iter().map(|v| shown_variable(v, &mut sources)).collect(),
        closing_dimensions: study.closing_dimensions.iter().map(shown_closing).collect(),
        cases: study.cases.iter().map(|c| shown_case(s, c)).collect(),
        param_warnings: Vec::new(),
    };
    reply(INSPECT, shown)
}
