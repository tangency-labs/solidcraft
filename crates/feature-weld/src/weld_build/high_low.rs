//! Butt plates standing off each other (linear misalignment, ISO 6520-1 no. 507), as the user is told
//! it: past the weld tolerance of the weld's own standard and level, or the user's own (#24180 W30).

use super::{GAP_SLACK, WeldNotice, level};
use crate::weld::WeldSettings;
use crate::weld_groove::{HighLow, WeldNote};
use crate::weld_tolerance::{Deviation, Joint, Sizes};

/// The notice of plates `off` as the groove builder read them; none where they are not, or within
/// the tolerance of `s`.
pub(super) fn told(s: &WeldSettings, off: Option<HighLow>) -> Option<WeldNotice> {
    let HighLow { by, thickness: t, tube } = off?;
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
    // (the weld's grade reads the numbers and the row back from these words, [`crate::weld_grade`])
    let what = if tube { "walls" } else { "plates" };
    let text = format!(
        "the {what} are offset by {by:.2} mm on the arrow side: linear misalignment (ISO 6520-1 no. 507) past {limit} for {what} {t:.2} mm thick"
    );
    Some(WeldNotice::Groove(WeldNote { text, warning: false }))
}
