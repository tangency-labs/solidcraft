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

use super::tolerance_source::Sources;
use super::tolerance_study_check::Before;
use super::tolerance_study_saved::{at_place, find, insert, limits_of, nominal_of};
use crate::drawing_view::{ViewSessions, gone_joints};
use crate::params::bad;
use crate::schema::drawing_view::{ConfigurationParam, PoseParam};
use crate::schema::tolerance_study::StudyCaseUsed;
use crate::schema::tolerance_study_saved::{StudyCaseChangeInput, StudyCaseInput, StudyCaseSet, StudyCaseShown, StudyLinkState};
use crate::{EngineError, Result, Session};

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
    let Some(case) = t.cases.get_mut(at) else { return Err(bad(cmd, "the case was removed while it was read")) };
    let StudyCaseSet { name, configuration: row, pose, changes: given } = set;
    let place = case_place(at, case.shown_name());
    let in_case = |e| at_place(e, &place, cmd);
    let row = row.as_ref().map(|c| configuration(s, c, cmd)).transpose().map_err(in_case)?;
    let pose = pose.as_ref().map(|p| super::drawing_view::pose_of(s, p, cmd)).transpose().map_err(in_case)?;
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

/// Refuses a study, or one of its cases, that cannot be evaluated for a reason it did not have `before`
/// ([`super::tolerance_study_check`]). A case is checked in its own state of the design; one that the
/// edit does not reach is left alone, as each state is a copy of the design to be built.
pub(super) fn check(s: &Session, after: &ToleranceStudy, before: Option<&ToleranceStudy>) -> Result<()> {
    let designed = Pose::Designed;
    let study = before.map(|study| Before { study, on: s, pose: &designed });
    super::tolerance_study_check::check(s, after, study.as_ref(), &designed)?;
    for (i, case) in after.cases.iter().enumerate() {
        let was = before.and_then(|b| b.cases.iter().find(|c| c.id == case.id).map(|c| (c, b.in_case(c))));
        let now = after.in_case(case);
        let same_state = was.as_ref().filter(|(c, _)| c.configuration == case.configuration && c.pose == case.pose);
        if same_state.is_some_and(|(_, was)| same_values(&now, was)) {
            continue;
        }
        let place = |e| at_place(e, &case_place(i, case.shown_name()), CMD);
        let on = |from: &Session| {
            // In a state the case was in already its rows are compared as they were there, else with the
            // study's in the design as it is.
            let before = match same_state {
                Some((_, was)) => Some(Before { study: was, on: from, pose: &case.pose }),
                None => before.map(|study| Before { study, on: s, pose: &designed }),
            };
            Ok(super::tolerance_study_check::check(from, &now, before.as_ref(), &case.pose))
        };
        match on_copy(s, case, CMD, on) {
            Ok((_, checked)) => checked.map_err(place)?,
            // The design could not be put in this case before the edit either. The drawing dimensions it
            // had cannot be measured; everything else, a new dimension included, is checked on the design
            // as it is.
            Err(_) if let Some((_, was)) = same_state => {
                let before = Before { study: was, on: s, pose: &designed };
                super::tolerance_study_check::check(s, &unmeasured(&now, was), Some(&before), &designed).map_err(place)?;
            }
            Err(e) => return Err(place(e)),
        }
    }
    Ok(())
}

/// The command a refusal is worded for until its caller names its own.
const CMD: &str = "tolerance.study.edit";

/// Whether two studies have the same rows with the same values, whatever their names.
fn same_values(a: &ToleranceStudy, b: &ToleranceStudy) -> bool {
    let variables = |t: &ToleranceStudy| t.variables.iter().map(|v| (v.id.clone(), v.nominal.clone(), v.limits.clone())).collect::<Vec<_>>();
    let measures = |t: &ToleranceStudy| t.measures.iter().map(|m| (m.id.clone(), m.equation.clone(), m.requirement.clone())).collect::<Vec<_>>();
    variables(a) == variables(b) && measures(a) == measures(b)
}

/// The study with a value in place of each drawing dimension that its variable had in `was` already.
fn unmeasured(t: &ToleranceStudy, was: &ToleranceStudy) -> ToleranceStudy {
    let mut t = t.clone();
    for v in t.variables.iter_mut().filter(|v| v.nominal.text().is_none()) {
        if was.variables.iter().any(|w| w.id == v.id && w.nominal == v.nominal) {
            v.nominal = NominalSource::Expression("0 mm".into());
        }
    }
    t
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

/// How what a case names stands.
pub(super) enum Standing {
    Linked,
    Lost(String),
    /// It reads drawing dimensions of its own in a state of the design that has not been built.
    Unchecked,
}

/// The first of a case's own values of which `sources` says that its source is gone. `drawings`: its
/// drawing dimensions, else its expressions.
fn lost_value(case: &StudyCase, sources: &mut Sources<'_>, drawings: bool) -> Option<String> {
    case.changes.iter().find_map(|change| {
        let texts = change.limits.iter().flat_map(|l| l.texts()).map(|text| NominalSource::Expression(text.to_owned()));
        change.nominal.iter().cloned().chain(texts).filter(|source| source.text().is_none() == drawings).find_map(|source| {
            let e = sources.nominal(&source).err().filter(|e| e.state == StudyLinkState::Lost)?;
            Some(format!("variable `{}`: {e}", change.variable))
        })
    })
}

/// How `case` stands, without building its state of the design. `sources` are the design's as it is:
/// geometry that only the case's configuration has is not in it, so there it cannot tell.
pub(super) fn standing(s: &Session, case: &StudyCase, sources: &mut Sources<'_>) -> Standing {
    if let Some(why) = lost_state(s, case).or_else(|| lost_value(case, sources, false)) {
        return Standing::Lost(why);
    }
    let measures = case.changes.iter().any(|change| change.nominal.as_ref().is_some_and(|n| n.text().is_none()));
    if !measures {
        Standing::Linked
    } else if case.configuration.is_some() || case.pose != Pose::Designed {
        Standing::Unchecked
    } else {
        lost_value(case, sources, true).map_or(Standing::Linked, Standing::Lost)
    }
}

/// `case` as `tolerance.study.inspect` shows it: what [`standing`] cannot tell is looked up in the
/// case's own state of the design.
pub(super) fn shown_case(s: &Session, case: &StudyCase, sources: &mut Sources<'_>, cmd: &str) -> StudyCaseShown {
    let (state, reason) = match standing(s, case, sources) {
        Standing::Linked => (StudyLinkState::Linked, None),
        Standing::Lost(why) => (StudyLinkState::Lost, Some(why)),
        Standing::Unchecked => {
            let read = |from: &Session| Ok(lost_value(case, &mut Sources::of_study(from, case.pose.clone()), true));
            match on_copy(s, case, cmd, read) {
                Ok((_, None)) => (StudyLinkState::Linked, None),
                Ok((_, Some(why))) => (StudyLinkState::Lost, Some(why)),
                Err(EngineError::BadParams { msg, .. }) => (StudyLinkState::Unreadable, Some(msg)),
                Err(e) => (StudyLinkState::Unreadable, Some(e.to_string())),
            }
        }
    };
    StudyCaseShown {
        id: case.id.clone(),
        name: case.shown_name().to_string(),
        state,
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
