//! The cases of a saved tolerance study (#36587): the study in another configuration of the design, in
//! another position of its joints, or with other values for some of its variables.
//!
//! A case is read on a copy of the design made as a drawing view's is ([`crate::drawing_view`]): the
//! row put on as `config.activate` does, then the joints driven as `joint.drive` does. The design
//! never changes. Every row is read on that one copy.

use solidcraft_doc::config::RowKey;
use solidcraft_doc::drawing_view::{Pose, ViewConfiguration};
use solidcraft_doc::tolerance_study::{CaseChange, MAX_CASES, NominalSource, StudyCase, StudyLimits, ToleranceStudy};
use solidcraft_feature_tolerance::study::{self, MAX_VARIABLES};

use super::tolerance_source::Sources;
use super::tolerance_study::deviations;
use super::tolerance_study_saved::{Given, at_place, find, new_id, nominal, variable_at};
use crate::drawing_view::{ViewSessions, gone_joints};
use crate::params::bad;
use crate::schema::drawing_view::{ConfigurationParam, DrawnJointResult, PoseParam};
use crate::schema::tolerance_study_saved::{
    StudyCaseChangeInput, StudyCaseChangeShown, StudyCaseInput, StudyCaseSet, StudyCaseShown, StudyLinkState, StudyRowNamed,
};
use crate::{Result, Session};

/// The place of the case `key` names, by id or name.
pub(super) fn case_at(t: &ToleranceStudy, key: &str, cmd: &str) -> Result<usize> {
    find(t.cases.iter().map(|c| (c.id.as_str(), c.name.as_str())), key, "case", cmd)
}

/// The case `key` names.
pub(super) fn case<'a>(t: &'a ToleranceStudy, key: &str, cmd: &str) -> Result<&'a StudyCase> {
    t.cases.get(case_at(t, key, cmd)?).ok_or_else(|| bad(cmd, "the case was removed while it was read"))
}

fn configuration(s: &Session, given: &ConfigurationParam, cmd: &str) -> Result<Option<u64>> {
    Ok(match super::drawing_view::configuration_of(s, given, cmd)? {
        ViewConfiguration::Row(row) => Some(row),
        ViewConfiguration::Active => None,
    })
}

fn pose(s: &Session, given: &PoseParam, cmd: &str) -> Result<Pose> {
    super::drawing_view::pose_of(s, given, cmd)
}

fn changes(t: &ToleranceStudy, given: &[StudyCaseChangeInput], cmd: &str) -> Result<Vec<CaseChange>> {
    if given.len() > MAX_VARIABLES {
        return Err(bad(cmd, format!("`changes` accepts at most {MAX_VARIABLES} items")));
    }
    let one = |(i, input): (usize, &StudyCaseChangeInput)| {
        // Every field is named: one that is added has to be saved too.
        let StudyCaseChangeInput { variable, nominal: number, expression, drawing_dimension, tolerance, plus, minus } = input;
        let place = format!("changes[{i}]");
        let refused = |why: &str| bad(cmd, format!("{place}: {why}"));
        let at = variable_at(t, variable, cmd).map_err(|e| at_place(e, &place, cmd))?;
        let given = Given { nominal: *number, expression: expression.as_deref(), drawing_dimension: drawing_dimension.as_ref() };
        let nominal =
            if number.is_some() || expression.is_some() || drawing_dimension.is_some() { Some(nominal(given).map_err(refused)?) } else { None };
        let limits = if tolerance.is_some() || plus.is_some() || minus.is_some() {
            Some(StudyLimits::from_mm(deviations(*tolerance, *plus, *minus).map_err(refused)?))
        } else {
            None
        };
        Ok(CaseChange { variable: t.variables.get(at).map(|v| v.id.clone()).unwrap_or_default(), nominal, limits })
    };
    given.iter().enumerate().map(one).collect()
}

/// Adds a case. Its rows, joints and variables are looked up now; its name and numbers are checked with
/// the whole record.
pub(super) fn add(s: &Session, t: &mut ToleranceStudy, input: &StudyCaseInput, at: Option<usize>, cmd: &str) -> Result<String> {
    let StudyCaseInput { id, name, configuration: row, pose: position, changes: given } = input;
    let (place, name) = (t.cases.len(), name.trim());
    if place >= MAX_CASES {
        return Err(bad(cmd, format!("`cases` accepts at most {MAX_CASES} items")));
    }
    let made = || {
        Ok(StudyCase {
            id: new_id(t, id.as_deref(), name),
            name: name.to_string(),
            configuration: row.as_ref().map(|c| configuration(s, c, cmd)).transpose()?.flatten(),
            pose: position.as_ref().map(|p| pose(s, p, cmd)).transpose()?.unwrap_or_default(),
            changes: changes(t, given, cmd)?,
        })
    };
    let case = made().map_err(|e| at_place(e, &study::row("cases", place, name), cmd))?;
    let id = case.id.clone();
    t.cases.insert(at.unwrap_or(place).min(place), case);
    Ok(id)
}

pub(super) fn edit(s: &Session, t: &mut ToleranceStudy, key: &str, set: &StudyCaseSet, cmd: &str) -> Result<String> {
    let at = case_at(t, key, cmd)?;
    let StudyCaseSet { name, configuration: row, pose: position, changes: given } = set;
    let place = study::row("cases", at, key.trim());
    let in_case = |e| at_place(e, &place, cmd);
    let row = row.as_ref().map(|c| configuration(s, c, cmd)).transpose().map_err(in_case)?;
    let position = position.as_ref().map(|p| pose(s, p, cmd)).transpose().map_err(in_case)?;
    let changes = given.as_ref().map(|given| changes(t, given, cmd)).transpose().map_err(in_case)?;
    let Some(case) = t.cases.get_mut(at) else { return Err(bad(cmd, "the case was removed while it was read")) };
    if let Some(name) = name {
        case.name = name.trim().to_string();
    }
    if let Some(row) = row {
        case.configuration = row;
    }
    if let Some(position) = position {
        case.pose = position;
    }
    if let Some(changes) = changes {
        case.changes = changes;
    }
    Ok(case.id.clone())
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

/// What `case` names that the design no longer has, the sources of its own values included. These are
/// looked up in the design as it is: a value that only the case's state cannot give is no lost one.
pub(super) fn lost(s: &Session, case: &StudyCase, sources: &mut Sources<'_>) -> Option<String> {
    lost_state(s, case).or_else(|| {
        case.changes.iter().enumerate().find_map(|(i, change)| {
            let e = sources.nominal(change.nominal.as_ref()?).err().filter(|e| e.state == StudyLinkState::Lost)?;
            Some(format!("changes[{i}] (`{}`): {}", change.variable, e.why))
        })
    })
}

pub(super) fn named(case: &StudyCase) -> StudyRowNamed {
    StudyRowNamed { id: case.id.clone(), name: case.name.clone() }
}

pub(super) fn shown(s: &Session, case: &StudyCase, sources: &mut Sources<'_>, cmd: &str) -> Result<StudyCaseShown> {
    let change = |change: &CaseChange| {
        let limits = change.limits.as_ref().map(StudyLimits::mm).transpose().map_err(|e| super::tolerance_study_saved::invalid(cmd, e))?;
        let (expression, drawing_dimension) = match &change.nominal {
            None => (None, None),
            Some(NominalSource::Expression(text)) => (Some(text.clone()), None),
            Some(NominalSource::DrawingDimension(at)) => (None, Some((*at).into())),
        };
        Ok(StudyCaseChangeShown {
            variable: change.variable.clone(),
            expression,
            drawing_dimension,
            plus: limits.map(|l| l.upper),
            minus: limits.map(|l| l.lower),
        })
    };
    let reason = lost(s, case, sources);
    Ok(StudyCaseShown {
        id: case.id.clone(),
        name: case.name.clone(),
        state: if reason.is_some() { StudyLinkState::Lost } else { StudyLinkState::Linked },
        configuration: case.configuration,
        pose: (case.pose != Pose::Designed).then(|| super::drawing_view::pose_value(case.pose.clone())),
        changes: case.changes.iter().map(change).collect::<Result<_>>()?,
        reason,
    })
}

/// The state a case was read in.
#[derive(Default)]
pub(super) struct State {
    pub(super) joints: Option<Vec<DrawnJointResult>>,
    pub(super) errors: Vec<String>,
}

/// What `read` gives on the design in `case`, with the state it was read in.
pub(super) fn on_copy<T>(s: &Session, case: &StudyCase, cmd: &str, read: impl Fn(&Session) -> Result<T>) -> Result<(State, T)> {
    if let Some(why) = lost_state(s, case) {
        return Err(bad(cmd, why));
    }
    let mut states = ViewSessions::new(s);
    let choice = states.state(case.configuration, &case.pose);
    let joints = super::drawing_view::position_result(s, &mut states, &choice, &case.pose).drawn;
    let (from, errors) = states.drawing(&choice).map_err(|why| bad(cmd, format!("the design cannot be put in this case: {why}")))?;
    let errors = errors.to_vec();
    Ok((State { joints, errors }, read(from)?))
}
