//! What a loft is refused for and warned of, its sections, rails and ends numbered from 1.

use scx_brep::op::{Warning, WarningKind};
use scx_make::loft::{Crossed, LoftError, LoftRefusal, WireAt};
use scx_make::{MakeError, RailFault};
use solidcraft_kernel_api::{BackendError, Note};

use super::WHAT;
use crate::drawn::invalid;
use crate::refusal::sorted;
use crate::warned::Said;

/// Where a guide rail runs, for one that misses a section's curves.
const RAIL_OUTSIDE: &str = "a guide rail runs along the outside of the loft, through a point of every section's outline (a single curve through the middle of every section is a centerline instead)";

/// scx's refusal `e` of a loft.
pub(super) fn refused(e: &MakeError) -> BackendError {
    let MakeError::Loft(LoftError::Refused(refusal)) = e else { return sorted(WHAT, e.kind(), e) };
    invalid(match *refusal {
        LoftRefusal::OffSection { rail, section } => {
            format!("guide rail {} crosses section {}'s plane away from its curves: {RAIL_OUTSIDE}", rail + 1, section + 1)
        }
        LoftRefusal::RailCrossing { rail, at: WireAt::Section(section), fault } => {
            let why = match fault {
                RailFault::Short => "does not reach",
                RailFault::Touches => "touches without crossing the plane of",
                RailFault::Twice => "crosses more than once the plane of",
                RailFault::InPlane => "lies in the plane of",
                RailFault::TooNear => "runs too near to tell where it crosses the plane of",
                _ => "does not cross once the plane of",
            };
            format!("guide rail {} {why} section {}: a rail has to run from the first section to the last, through every one", rail + 1, section + 1)
        }
        LoftRefusal::RailsMeet { section } => format!("the guide rails meet a section at the same point (section {})", section + 1),
        LoftRefusal::RailsCross { first, second, section } => {
            format!("guide rails {} and {} come round section {} in another order than round the first section", first + 1, second + 1, section + 1)
        }
        LoftRefusal::RailsMeetApart { span, .. } => format!(
            "the two guide rails pass each other round the sections between sections {} and {}: each has to end on its own side of the other, or cross it at one point",
            span + 1,
            span + 2
        ),
        LoftRefusal::Pinched { .. } => {
            "the loft would thin to nothing between its sections: move the sections or the end point, or add a section where it narrows".to_owned()
        }
        LoftRefusal::TurnsOver { .. } => {
            "the loft would turn inside out between its sections, so its wall would cross itself: move or turn a section, or add one between them"
                .to_owned()
        }
        LoftRefusal::WallsCross { how: Crossed::Width, .. } => {
            "a flat wall of the loft would turn over between its sections: turn or move a section, or add one between them".to_owned()
        }
        LoftRefusal::WallsCross { .. } => "the loft walls cross between its sections: turn or move a section, or add a guide rail".to_owned(),
        _ => return sorted(WHAT, e.kind(), e),
    })
}

/// What the warnings of lofts alone say.
pub(super) fn said(w: &Warning) -> Option<Said> {
    let text = match w.kind {
        WarningKind::SectionMayCross { section, .. } => format!(
            "section {} of the loft may cross itself: it comes too close to itself to tell. The loft is built as if it does not",
            section + 1
        ),
        WarningKind::SectionNotChecked { section, .. } => {
            format!("whether section {} of the loft crosses itself could not be checked. The loft is built as if it does not", section + 1)
        }
        WarningKind::SectionMayStraddleCorner { section } => format!(
            "section {} of the loft may stand across a corner of the guide rail: the loft runs smoothly through it, so its size beside that section may be wrong. If the rail turns a corner there, place a section where the turn starts and one where it ends",
            section + 1
        ),
        WarningKind::LoftWallMayCross { .. } => {
            "a wall of the loft may run back or through itself between two sections: look at it there, and turn or move a section, or add one between them, if it does".to_owned()
        }
        _ => return None,
    };
    Some(Said::Note(Note { text, at: Vec::new() }))
}
