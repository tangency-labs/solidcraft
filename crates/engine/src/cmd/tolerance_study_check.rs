//! What an edit of a saved tolerance study may leave behind (#36587). A study can break without being
//! touched: a parameter it reads is gone, or slides its lower limit past the upper one. Such a study can
//! still be renamed or repaired row by row, and what was wrong before never lets a new mistake in.

use solidcraft_doc::drawing_view::Pose;
use solidcraft_doc::tolerance_study::{LengthPair, NominalSource, StudyLimits, StudyMeasure, StudyRequirement, StudyVariable, ToleranceStudy};
use solidcraft_feature_tolerance::study::Limits;

use super::tolerance_source::Sources;
use super::tolerance_study::evaluated;
use super::tolerance_study_saved::definition_of;
use crate::{Result, Session};

/// Stands in for a length that cannot be read.
const NOTHING: &str = "0 mm";

/// A study before an edit, and the state of the design it was in: its session and the joints' pose.
pub(super) struct Before<'a> {
    pub(super) study: &'a ToleranceStudy,
    pub(super) on: &'a Session,
    pub(super) pose: &'a Pose,
}

/// Refuses `after` if it cannot be evaluated on `s`, whose joints are in `pose`, for a reason a row did
/// not have `before`. Each row is compared with the one of its id.
pub(super) fn check(s: &Session, after: &ToleranceStudy, before: Option<&Before<'_>>, pose: &Pose) -> Result<()> {
    let studied = match before {
        Some(before) => &stand_in(s, after, before, pose),
        None => after,
    };
    evaluated(s, &definition_of(studied), pose.clone()).map(|_| ())
}

/// `after` with a value in place of everything that is wrong now and was so before.
fn stand_in(s: &Session, after: &ToleranceStudy, before: &Before<'_>, pose: &Pose) -> ToleranceStudy {
    let mut both = Both { now: Sources::of_study(s, pose.clone()), then: Sources::of_study(before.on, before.pose.clone()) };
    let mut study = after.clone();
    for v in &mut study.variables {
        if let Some(was) = before.study.variables.iter().find(|was| was.id == v.id) {
            variable(v, was, &mut both);
        }
    }
    for m in &mut study.measures {
        if let Some(was) = before.study.measures.iter().find(|was| was.id == m.id) {
            measure(m, was, &both);
        }
    }
    study
}

/// What the design gives now and what it gave the study before.
struct Both<'a> {
    now: Sources<'a>,
    then: Sources<'a>,
}

impl Both<'_> {
    /// Whether `text` gives no length and is one of the texts `was` the row had, when it gave none
    /// either.
    fn was_unreadable(&self, text: &str, was: &[&str]) -> bool {
        was.contains(&text) && self.now.read(text).is_err() && self.then.read(text).is_err()
    }

    /// Whether the lower one is above the upper one, now and before.
    fn was_crossed(&self, lower: &str, upper: &str) -> bool {
        let crossed = |sources: &Sources<'_>| matches!((sources.read(lower), sources.read(upper)), (Ok(lower), Ok(upper)) if lower > upper);
        crossed(&self.now) && crossed(&self.then)
    }

    /// Whether all can be read and the deviations from the nominal size cannot be worked out, now and
    /// before.
    fn were_sizes_lost(&mut self, nominal: &NominalSource, sizes: &LengthPair) -> bool {
        let lost = |sources: &mut Sources<'_>| {
            matches!(
                (sources.nominal(nominal), sources.read(&sizes.lower), sources.read(&sizes.upper)),
                (Ok(nominal), Ok(lower), Ok(upper)) if Limits::between(nominal, lower, upper).is_err()
            )
        };
        lost(&mut self.now) && lost(&mut self.then)
    }
}

fn variable(v: &mut StudyVariable, was: &StudyVariable, both: &mut Both<'_>) {
    let same = v.limits == was.limits;
    if v.nominal == was.nominal && both.now.nominal(&v.nominal).is_err() && both.then.nominal(&v.nominal).is_err() {
        v.nominal = NominalSource::Expression(NOTHING.into());
    } else if v.nominal == was.nominal
        && same
        && let StudyLimits::Sizes(sizes) = &v.limits
        && both.were_sizes_lost(&v.nominal, sizes)
    {
        v.limits = StudyLimits::Exact;
    }
    let (StudyLimits::Deviations(pair) | StudyLimits::Sizes(pair)) = &mut v.limits else { return };
    let texts = was.limits.texts();
    let [lower, upper] = [&pair.lower, &pair.upper].map(|text| both.was_unreadable(text, &texts));
    // With one side unknown the other has nothing to be compared with: it stands on both, so that it
    // is still read.
    match (lower, upper) {
        (true, true) => *pair = LengthPair { lower: NOTHING.into(), upper: NOTHING.into() },
        (true, false) => pair.lower.clone_from(&pair.upper),
        (false, true) => pair.upper.clone_from(&pair.lower),
        (false, false) if same && both.was_crossed(&pair.lower, &pair.upper) => v.limits = StudyLimits::Exact,
        (false, false) => {}
    }
}

fn measure(m: &mut StudyMeasure, was: &StudyMeasure, both: &Both<'_>) {
    let texts = was.texts();
    if m.equation.constant.as_deref().is_some_and(|text| both.was_unreadable(text, &texts)) {
        m.equation.constant = None;
    }
    // The target is no part of it: a new one does not cross the limits.
    let limits = |m: &StudyMeasure| m.requirement.as_ref().map(|r| (r.lower.clone(), r.upper.clone()));
    let same = limits(m) == limits(was);
    let Some(r) = &mut m.requirement else { return };
    for side in [&mut r.lower, &mut r.upper, &mut r.target] {
        if side.as_deref().is_some_and(|text| both.was_unreadable(text, &texts)) {
            *side = None;
        }
    }
    if same && matches!((&r.lower, &r.upper), (Some(lower), Some(upper)) if both.was_crossed(lower, upper)) {
        (r.lower, r.upper) = (None, None);
    }
    if *r == StudyRequirement::default() {
        m.requirement = None;
    }
}
