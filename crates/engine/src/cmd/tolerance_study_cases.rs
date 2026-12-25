//! The cases of a tolerance study (#36587): the study read in another configuration of the design, in
//! another position of its joints, or both.
//!
//! A case is read on a copy of the design made as a drawing view's is ([`crate::drawing_view`]): the
//! row put on as `config.activate` does, then the joints driven as `joint.drive` does. The design
//! never changes. A drawing dimension is read in the state its view draws, starting from the copy: a
//! view that follows the design follows the case, and one set to a configuration or a position of its
//! own keeps it.

use solidcraft_doc::config::RowKey;
use solidcraft_doc::drawing_view::{Pose, ViewConfiguration};
use solidcraft_doc::tolerance_study::{MAX_CASES, StudyCase, check_cases};
use solidcraft_feature_tolerance::study;

use crate::drawing_view::{ViewSessions, gone_joints};
use crate::params::bad;
use crate::schema::drawing_view::DrawnJointResult;
use crate::schema::tolerance_study::{StudyCaseConfiguration, StudyCaseInput};
use crate::{EngineError, Result, Session};

/// The cases `given` names, their rows and joints found in the design.
pub(super) fn read(s: &Session, given: &[StudyCaseInput], cmd: &str) -> Result<Vec<StudyCase>> {
    // Counted before a row or a joint is looked up.
    if given.len() > MAX_CASES {
        return Err(bad(cmd, format!("`cases` accepts at most {MAX_CASES} items")));
    }
    let cases = given
        .iter()
        .enumerate()
        .map(|(i, StudyCaseInput { name, configuration, pose })| {
            let name = name.trim();
            let configuration = match configuration.as_ref().map(|c| super::drawing_view::configuration_of(s, c, cmd)).transpose() {
                Ok(Some(ViewConfiguration::Row(row))) => Some(row),
                Ok(Some(ViewConfiguration::Active) | None) => None,
                Err(e) => return Err(in_case(e, i, name, cmd)),
            };
            let pose = match pose.as_ref().map(|p| super::drawing_view::pose_of(s, p, cmd)).transpose() {
                Ok(pose) => pose.unwrap_or_default(),
                Err(e) => return Err(in_case(e, i, name, cmd)),
            };
            Ok(StudyCase { name: name.to_string(), configuration, pose })
        })
        .collect::<Result<Vec<_>>>()?;
    check_cases(&cases).map_err(|e| match e {
        solidcraft_doc::DocError::Invalid(why) => bad(cmd, why),
        other => bad(cmd, other.to_string()),
    })?;
    Ok(cases)
}

/// `e` with the row of the case it was found in.
fn in_case(e: EngineError, index: usize, name: &str, cmd: &str) -> EngineError {
    match e {
        EngineError::BadParams { msg, .. } => bad(cmd, format!("{}: {msg}", study::row("cases", index, name))),
        other => other,
    }
}

/// What `case` names that the design no longer has.
pub(super) fn lost(s: &Session, case: &StudyCase) -> Option<String> {
    if let Some(row) = case.configuration
        && s.doc.configs.row(RowKey::Id(row)).is_none()
    {
        return Some(format!("configuration {row} is no longer in the design; choose another for this case"));
    }
    if let Pose::Study(at) = &case.pose
        && at.drawn(&s.doc.assembly.studies).is_none()
    {
        return Some(format!("motion study {} is no longer in the design; set another pose for this case", at.id));
    }
    let gone: Vec<String> = gone_joints(s, &case.pose).iter().map(u64::to_string).collect();
    (!gone.is_empty()).then(|| format!("the design no longer has joint {}; set another pose for this case", gone.join(", ")))
}

/// The state a case was read in.
pub(super) struct InCase {
    pub(super) configuration: Option<StudyCaseConfiguration>,
    pub(super) joints: Option<Vec<DrawnJointResult>>,
    pub(super) errors: Vec<String>,
}

/// What `read` gives on the design in `case`, with the state it was read in. The copy is dropped
/// before the next case, so a study holds one copy at a time.
pub(super) fn evaluate<T>(s: &Session, index: usize, case: &StudyCase, cmd: &str, read: impl Fn(&Session) -> Result<T>) -> Result<(InCase, T)> {
    let refused = |why: String| bad(cmd, format!("{}: {why}", study::row("cases", index, &case.name)));
    if let Some(why) = lost(s, case) {
        return Err(refused(why));
    }
    let mut states = ViewSessions::new(s);
    let choice = states.state(case.configuration, &case.pose);
    let joints = super::drawing_view::position_result(s, &mut states, &choice, &case.pose).drawn;
    let row = case.configuration.and_then(|row| s.doc.configs.row(RowKey::Id(row)));
    let (from, errors) = states.drawing(&choice).map_err(|why| refused(format!("the design cannot be put in this case: {why}")))?;
    let state = InCase { configuration: row.map(|r| StudyCaseConfiguration { id: r.id, name: r.name.clone() }), joints, errors: errors.to_vec() };
    let result = read(from).map_err(|e| in_case(e, index, &case.name, cmd))?;
    Ok((state, result))
}
