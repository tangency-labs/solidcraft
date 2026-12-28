//! A partial penetration butt weld whose depth changes along the plates (W25; "Yes, depth can change", 22 Dec
//! 2026): [`WeldSettings::depths`], each at a place counted from the weld's start as From/To is, and straight
//! from one to the next.

use solidcraft_kernel::Body;

use super::touching::NO_HOLLOW;
use super::{BuiltWeld, GroovePick, Result, TOUCH, WeldBuildRefusal, WeldNote, WeldNotice, WeldSettings, extent_on, groove_run, row_of, run_length};
use crate::weld::WeldPick;

/// The depths of `s` along the joint between `picks`, `[place, depth]` in order from the joint's own start,
/// where its stretches are counted from. None for a weld of one depth.
///
/// None too where the joint does not read as a straight one (tubes): its own builder is asked, and [`laid`] refuses.
///
/// # Errors
/// [`WeldBuildRefusal::Path`] for a place past the joint's end.
pub(super) fn of(s: &WeldSettings, parts: &[(&str, &Body)], pair: [usize; 2], picks: [&GroovePick<'_>; 2]) -> Result<Vec<[f64; 2]>> {
    let Some(last) = s.depths.last() else { return Ok(Vec::new()) };
    let Ok((run, turned)) = groove_run(picks) else { return Ok(Vec::new()) };
    let length = run_length(run);
    if last.at > length + TOUCH {
        return Err(WeldBuildRefusal::Path(format!("a depth is set {:.2} mm along the joint, which is {length:.2} mm long", last.at)));
    }
    let from_last = counted(s, parts, &pair, run)?.is_some_and(|extent| extent.turned);
    if turned == from_last {
        return Ok(s.depths.iter().map(|d| [d.at, d.depth]).collect());
    }
    Ok(s.depths.iter().rev().map(|d| [length - d.at, d.depth]).collect())
}

/// The start the depths of `s`, with no From/To or lengths beside them, are counted from on the run `ends`,
/// for the weld to save, so that an edit of the plates does not turn them round.
pub(super) fn start(s: &WeldSettings, parts: &[(&str, &Body)], order: &[usize], ends: [[f64; 3]; 2]) -> Result<Option<WeldPick>> {
    if s.depths.is_empty() {
        return Ok(None);
    }
    Ok(counted(s, parts, order, ends)?.and_then(|extent| extent.start))
}

/// The lengths of `s` on `run` ([`extent_on`]), or its whole run as one where it has none: they say which end
/// the weld starts at.
fn counted(s: &WeldSettings, parts: &[(&str, &Body)], order: &[usize], run: [[f64; 3]; 2]) -> Result<Option<super::Extent>> {
    if row_of(s, 0.0, false).is_some() {
        return extent_on(s, parts, order, run);
    }
    extent_on(&WeldSettings { extent: Some([0.0, run_length(run)]), ..s.clone() }, parts, order, run)
}

/// What the user is told of a weld laid with the depths of `s`; under an added fillet, which lies on the groove's
/// face, that they are not laid (W642).
pub(super) fn told(s: &WeldSettings) -> Option<WeldNotice> {
    let places: Vec<String> = s.depths.iter().map(|d| format!("{:.2} mm at {:.2} mm", d.depth, d.at)).collect();
    let text = if s.add_fillet {
        "the depths set along the joint are not laid: the added fillet lies on the groove's face, so the groove is filled whole under it".to_owned()
    } else {
        format!("the depth changes along the joint: {}", places.join(", "))
    };
    (!places.is_empty()).then_some(WeldNotice::Groove(WeldNote { text, warning: false }))
}

/// `built`, refused where the depths of `s` were not laid: by a builder of another joint than a straight one
/// between two plates. On parts that touch, with no groove, no depth is drawn, one or several: built, told.
///
/// # Errors
/// [`WeldBuildRefusal::NotBuiltYet`].
pub(super) fn laid(s: &WeldSettings, mut built: BuiltWeld) -> Result<BuiltWeld> {
    let Some(told) = told(s).filter(|told| !built.notices.contains(told)) else { return Ok(built) };
    if !built.notices.contains(&WeldNotice::NoHollow { why: NO_HOLLOW }) {
        return Err(WeldBuildRefusal::NotBuiltYet(
            "a depth that changes along this joint: it is laid in a groove on a straight joint between two plates",
        ));
    }
    built.notices.push(told);
    Ok(built)
}
