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

/// Refuses `after` if it cannot be evaluated on `s`, whose joints are in `pose`, for a reason a row did
/// not have in `before`. Each row is compared with the one of its id.
pub(super) fn check(s: &Session, after: &ToleranceStudy, before: Option<&ToleranceStudy>, pose: &Pose) -> Result<()> {
    let studied = match before {
        Some(before) => &stand_in(s, after, before, pose),
        None => after,
    };
    evaluated(s, &definition_of(studied), pose.clone()).map(|_| ())
}

/// `after` with a value in place of everything that is wrong and was so in `before`.
fn stand_in(s: &Session, after: &ToleranceStudy, before: &ToleranceStudy, pose: &Pose) -> ToleranceStudy {
    let mut sources = Sources::of_study(s, pose.clone());
    let mut study = after.clone();
    for v in &mut study.variables {
        if let Some(was) = before.variables.iter().find(|was| was.id == v.id) {
            variable(v, was, &mut sources);
        }
    }
    for m in &mut study.measures {
        if let Some(was) = before.measures.iter().find(|was| was.id == m.id) {
            measure(m, was, &sources);
        }
    }
    study
}

/// Whether `text` gives no length and is one of the texts `was` the row had.
fn was_unreadable(text: &str, was: &[&str], sources: &Sources<'_>) -> bool {
    was.contains(&text) && sources.read(text).is_err()
}

/// Whether both can be read and the lower one is above the upper one.
fn crossed(lower: &str, upper: &str, sources: &Sources<'_>) -> bool {
    matches!((sources.read(lower), sources.read(upper)), (Ok(lower), Ok(upper)) if lower > upper)
}

/// Whether all can be read and the deviations from the nominal size cannot be worked out.
fn sizes_lost(nominal: &NominalSource, sizes: &LengthPair, sources: &mut Sources<'_>) -> bool {
    matches!(
        (sources.nominal(nominal), sources.read(&sizes.lower), sources.read(&sizes.upper)),
        (Ok(nominal), Ok(lower), Ok(upper)) if Limits::between(nominal, lower, upper).is_err()
    )
}

fn variable(v: &mut StudyVariable, was: &StudyVariable, sources: &mut Sources<'_>) {
    let same = v.limits == was.limits;
    if v.nominal == was.nominal && sources.nominal(&v.nominal).is_err() {
        v.nominal = NominalSource::Expression(NOTHING.into());
    } else if v.nominal == was.nominal
        && same
        && let StudyLimits::Sizes(sizes) = &v.limits
        && sizes_lost(&v.nominal, sizes, sources)
    {
        v.limits = StudyLimits::Exact;
    }
    let (StudyLimits::Deviations(pair) | StudyLimits::Sizes(pair)) = &mut v.limits else { return };
    let texts = was.limits.texts();
    let [lower, upper] = [&pair.lower, &pair.upper].map(|text| was_unreadable(text, &texts, sources));
    // With one side unknown the other has nothing to be compared with: it stands on both, so that it
    // is still read.
    match (lower, upper) {
        (true, true) => *pair = LengthPair { lower: NOTHING.into(), upper: NOTHING.into() },
        (true, false) => pair.lower.clone_from(&pair.upper),
        (false, true) => pair.upper.clone_from(&pair.lower),
        (false, false) if same && crossed(&pair.lower, &pair.upper, sources) => v.limits = StudyLimits::Exact,
        (false, false) => {}
    }
}

fn measure(m: &mut StudyMeasure, was: &StudyMeasure, sources: &Sources<'_>) {
    let texts = was.texts();
    if m.equation.constant.as_deref().is_some_and(|text| was_unreadable(text, &texts, sources)) {
        m.equation.constant = None;
    }
    // The target is no part of it: a new one does not cross the limits.
    let limits = |m: &StudyMeasure| m.requirement.as_ref().map(|r| (r.lower.clone(), r.upper.clone()));
    let same = limits(m) == limits(was);
    let Some(r) = &mut m.requirement else { return };
    for side in [&mut r.lower, &mut r.upper, &mut r.target] {
        if side.as_deref().is_some_and(|text| was_unreadable(text, &texts, sources)) {
            *side = None;
        }
    }
    if same && matches!((&r.lower, &r.upper), (Some(lower), Some(upper)) if crossed(lower, upper, sources)) {
        (r.lower, r.upper) = (None, None);
    }
    if *r == StudyRequirement::default() {
        m.requirement = None;
    }
}
