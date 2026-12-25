//! The cases of a saved tolerance study (#36587): the study in another configuration of the design, in
//! another position of its joints, or with other values for some of its variables.
//!
//! A case is read on a copy of the design made as a drawing view's is ([`crate::drawing_view`]): the
//! row put on as `config.activate` does, then the joints driven as `joint.drive` does. The design
//! never changes. Every row is read on that one copy.

use serde_json::json;
use solidcraft_doc::config::RowKey;
use solidcraft_doc::drawing_view::{Pose, ViewConfiguration};
use solidcraft_doc::tolerance_study::{CaseChange, MAX_CASES, NominalSource, StudyCase, ToleranceStudy, case_place};

use super::tolerance_source::{SourceError, Sources};
use super::tolerance_study_saved::{at_place, find, insert, limits_of, nominal_of};
use crate::drawing_view::{ViewSessions, gone_joints};
use crate::params::bad;
use crate::schema::drawing_view::{ConfigurationParam, PoseParam};
use crate::schema::tolerance_study::StudyCaseUsed;
use crate::schema::tolerance_study_saved::{StudyCaseChangeInput, StudyCaseInput, StudyCaseSet, StudyCaseShown, StudyLinkState};
use crate::{Result, Session};

/// The place of the case with id `id`.
pub(super) fn case_at(t: &ToleranceStudy, id: &str, cmd: &str) -> Result<usize> {
    find(t.cases.iter().map(|c| &c.id), id, "case", cmd)
}

/// The case with id `id`.
pub(super) fn case<'a>(t: &'a ToleranceStudy, id: &str, cmd: &str) -> Result<&'a StudyCase> {
    t.cases.get(case_at(t, id, cmd)?).ok_or_else(|| bad(cmd, "the case was removed while it was read"))
}

fn configuration(s: &Session, given: &ConfigurationParam, cmd: &str) -> Result<Option<u64>> {
    Ok(match super::drawing_view::configuration_of(s, given, cmd)? {
        ViewConfiguration::Row(row) => Some(row),
        ViewConfiguration::Active => None,
    })
}

fn changes(given: &[StudyCaseChangeInput]) -> Vec<CaseChange> {
    // Taken apart field by field: one that is added has to be saved too.
    let one = |StudyCaseChangeInput { variable, nominal, limits }: &StudyCaseChangeInput| CaseChange {
        variable: variable.clone(),
        nominal: nominal.as_ref().map(nominal_of),
        limits: limits.as_ref().map(limits_of),
    };
    given.iter().map(one).collect()
}

/// Adds a case. Its configuration and joints are looked up now; the rest is checked with the whole
/// record.
pub(super) fn add(s: &Session, t: &mut ToleranceStudy, input: &StudyCaseInput, at: Option<usize>, cmd: &str) -> Result<()> {
    let StudyCaseInput { id, name, configuration: row, pose, changes: given } = input;
    let place = case_place(t.cases.len(), name.as_ref().unwrap_or(id).trim());
    let in_case = |e| at_place(e, &place, cmd);
    let case = StudyCase {
        id: id.clone(),
        name: name.clone(),
        configuration: row.as_ref().map(|c| configuration(s, c, cmd)).transpose().map_err(in_case)?.flatten(),
        pose: pose.as_ref().map(|p: &PoseParam| super::drawing_view::pose_of(s, p, cmd)).transpose().map_err(in_case)?.unwrap_or_default(),
        changes: changes(given),
    };
    insert(&mut t.cases, case, at, MAX_CASES, || bad(cmd, format!("`cases` accepts at most {MAX_CASES} items")))
}

pub(super) fn edit(s: &Session, t: &mut ToleranceStudy, id: &str, set: &StudyCaseSet, cmd: &str) -> Result<()> {
    let at = case_at(t, id, cmd)?;
    let StudyCaseSet { name, configuration: row, pose, changes: given } = set;
    let row = row.as_ref().map(|c| configuration(s, c, cmd)).transpose()?;
    let pose = pose.as_ref().map(|p| super::drawing_view::pose_of(s, p, cmd)).transpose()?;
    let Some(case) = t.cases.get_mut(at) else { return Err(bad(cmd, "the case was removed while it was read")) };
    if let Some(name) = name {
        case.name = Some(name.clone());
    }
    if let Some(row) = row {
        case.configuration = row;
    }
    if let Some(pose) = pose {
        case.pose = pose;
    }
    if let Some(given) = given {
        case.changes = changes(given);
    }
    Ok(())
}

/// The first of a case's own values that gives no length in the design as it is and that `wanted` picks.
fn failing(case: &StudyCase, sources: &mut Sources<'_>, wanted: impl Fn(&NominalSource, &SourceError) -> bool) -> Option<String> {
    case.changes.iter().find_map(|change| {
        let texts = change.limits.iter().flat_map(|l| l.texts()).map(|text| NominalSource::Expression(text.to_owned()));
        change.nominal.iter().cloned().chain(texts).find_map(|source| {
            let e = sources.nominal(&source).err().filter(|e| wanted(&source, e))?;
            Some(format!("variable `{}`: {e}", change.variable))
        })
    })
}

/// Refuses a case's own value that the design cannot give, except one of `kept`. A drawing dimension may
/// need the case's state of the design, so there only a lost one is refused.
pub(super) fn check(s: &Session, t: &ToleranceStudy, kept: &[NominalSource], cmd: &str) -> Result<()> {
    let mut sources = Sources::of_study(s, Pose::Designed);
    for (i, case) in t.cases.iter().enumerate() {
        let wrong = |source: &NominalSource, e: &SourceError| (source.text().is_some() || e.state == StudyLinkState::Lost) && !kept.contains(source);
        if let Some(why) = failing(case, &mut sources, wrong) {
            return Err(bad(cmd, format!("{}, {why}", case_place(i, case.shown_name()))));
        }
    }
    Ok(())
}

/// What of the design `case` names that is gone: its row, its joints or its motion study.
fn lost_state(s: &Session, case: &StudyCase) -> Option<String> {
    if let Some(row) = case.configuration
        && s.doc.configs.row(RowKey::Id(row)).is_none()
    {
        return Some(format!("configuration {row} is no longer in the design; choose another with `tolerance.study.edit`"));
    }
    if let Pose::Study(at) = &case.pose
        && at.drawn(&s.doc.assembly.studies).is_none()
    {
        return Some(format!("motion study {} is no longer in the design; set another pose with `tolerance.study.edit`", at.id));
    }
    let gone: Vec<String> = gone_joints(s, &case.pose).iter().map(u64::to_string).collect();
    (!gone.is_empty()).then(|| format!("the design no longer has joint {}; set another pose with `tolerance.study.edit`", gone.join(", ")))
}

/// What `case` names that the design no longer has, the sources of its own values included.
pub(super) fn lost(s: &Session, case: &StudyCase, sources: &mut Sources<'_>) -> Option<String> {
    lost_state(s, case).or_else(|| failing(case, sources, |_, e| e.state == StudyLinkState::Lost))
}

pub(super) fn shown_case(s: &Session, case: &StudyCase, sources: &mut Sources<'_>) -> StudyCaseShown {
    let reason = lost(s, case, sources);
    StudyCaseShown {
        id: case.id.clone(),
        name: case.shown_name().to_string(),
        state: if reason.is_some() { StudyLinkState::Lost } else { StudyLinkState::Linked },
        configuration: case.configuration,
        pose: (case.pose != Pose::Designed).then(|| super::drawing_view::pose_value(case.pose.clone())),
        changes: json!(case.changes),
        reason,
    }
}

/// What `read` gives on the design in `case`, with the state it was read in.
pub(super) fn on_copy<T>(s: &Session, case: &StudyCase, cmd: &str, read: impl Fn(&Session) -> Result<T>) -> Result<(StudyCaseUsed, T)> {
    if let Some(why) = lost_state(s, case) {
        return Err(bad(cmd, why));
    }
    let mut states = ViewSessions::new(s);
    let choice = states.state(case.configuration, &case.pose);
    let joints = super::drawing_view::position_result(s, &mut states, &choice, &case.pose).drawn;
    let (from, errors) = states.drawing(&choice).map_err(|why| bad(cmd, format!("the design cannot be put in this case: {why}")))?;
    let used = StudyCaseUsed { id: case.id.clone(), name: case.shown_name().to_string(), joints, errors: errors.to_vec() };
    Ok((used, read(from)?))
}
