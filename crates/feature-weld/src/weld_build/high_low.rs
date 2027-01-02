//! Butt plates standing off each other (linear misalignment, ISO 6520-1 no. 507), as the user is told
//! it: past the weld tolerance of the weld's own standard and level, or the user's own (#24180 W30).

use std::cmp::Ordering;

use super::{GAP_SLACK, WeldNotice, level};
use crate::weld::WeldSettings;
use crate::weld_grade::Grade;
use crate::weld_groove::{HighLow, WeldNote};
use crate::weld_tolerance::{Deviation, Joint, Sizes};

/// The notice of plates `off` as the groove builder read them; none where they are not, or within
/// the tolerance of `s`.
pub(super) fn told(s: &WeldSettings, off: Option<HighLow>) -> Option<WeldNotice> {
    let off = off.filter(HighLow::is_valid)?;
    let HighLow { by, thickness: t, tube } = off;
    let band = s.tolerance(Joint::Butt, Deviation::Misalignment, Sizes { t, tube, ..Sizes::default() }, level(s))?;
    if by <= band.silent + GAP_SLACK {
        return None;
    }
    let limit = if band.user {
        format!("the {:.2} mm set for this weld", band.silent)
    } else if band.source.starts_with("AWS") {
        format!("{}, {:.2} mm", band.source, band.silent)
    } else {
        format!("{}, level {:?}, {:.2} mm", band.source, level(s), band.silent)
    };
    let what = if tube { "walls" } else { "plates" };
    let text = format!(
        "the {what} are offset by {by:.2} mm on the arrow side: linear misalignment (ISO 6520-1 no. 507) past {limit} for {what} {t:.2} mm thick"
    );
    Some(WeldNotice::Groove(WeldNote::high_low(text, off)))
}

/// Merge repeated linear-misalignment notices that render the same visible `text` and `warning`
/// into one entry, retaining the measurement that governs the worst grade (then the largest excess
/// over the standard's outside or silent limit, then the largest offset).
pub(super) fn dedup(s: &WeldSettings, notices: &mut Vec<WeldNotice>) {
    let mut kept: Vec<WeldNotice> = Vec::with_capacity(notices.len());
    for notice in notices.drain(..) {
        if let WeldNotice::Groove(ref next) = notice
            && let Some(next_hl) = next.high_low.filter(HighLow::is_valid)
            && let Some(WeldNotice::Groove(prev)) = kept
                .iter_mut()
                .find(|seen| matches!(seen, WeldNotice::Groove(n) if n.high_low.is_some() && n.text == next.text && n.warning == next.warning))
        {
            if prev.high_low.is_none_or(|prev_hl| worse(s, next_hl, prev_hl)) {
                prev.high_low = Some(next_hl);
            }
            continue;
        }
        kept.push(notice);
    }
    *notices = kept;
}

/// Whether `cand` is strictly worse than `curr` for `s`, so it should govern a merged notice's grade.
fn worse(s: &WeldSettings, cand: HighLow, curr: HighLow) -> bool {
    let rank = |hl: HighLow| -> (Grade, f64, f64) {
        let sizes = Sizes { t: hl.thickness, tube: hl.tube, ..Sizes::default() };
        let band = s.tolerance(Joint::Butt, Deviation::Misalignment, sizes, level(s));
        let grade = if band.is_some_and(|b| b.outside.is_some_and(|most| hl.by > most + crate::weld_grade::OUTSIDE_ALLOWANCE)) {
            Grade::Fault
        } else {
            Grade::Notice
        };
        let margin = band.map_or(f64::NEG_INFINITY, |b| b.outside.map_or(hl.by - b.silent, |most| hl.by - most));
        (grade, margin, hl.by)
    };
    let (a, b) = (rank(cand), rank(curr));
    match a.0.cmp(&b.0) {
        Ordering::Equal => match a.1.total_cmp(&b.1) {
            Ordering::Equal => a.2.total_cmp(&b.2).is_gt(),
            other => other.is_gt(),
        },
        other => other.is_gt(),
    }
}
