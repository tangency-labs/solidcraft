//! Butt welds round an axis that a hole or a notch interrupts: a branch's hole through a girth weld (B46-8).
//! The run stops at it and starts again after it, as on a straight seam ([`super::broken_seam`]).

use std::f64::consts::{PI, TAU};

use super::{BuiltWeld, Result, Stretch, WeldNotice, broken_seam};
use crate::weld_float::{exact_path, path_course};
use crate::weld_groove_revolved::RevolvedFill;

/// The weld `built` round the groove `fill`, opened where holes or notches interrupt it, and told: how many
/// beads and how long, and the course all the way round from the first one's start, with what of it is open. From/To
/// and lengths are one row along that ("Runs on", AlexanderMech, 24 Dec 2026).
///
/// # Errors
/// [`super::WeldBuildRefusal::Picks`] where nothing is left to weld; the errors of the kernel calls.
pub(super) fn stopped(fill: &RevolvedFill, mut built: BuiltWeld) -> Result<BuiltWeld> {
    let Some((_, broken)) = &fill.broken else { return Ok(built) };
    // (of the face laid, which on touching pipes is wider than the mark read)
    let broken = broken.open(&fill.section, fill.turn, &fill.fill.region)?;
    let (beads, radius) = (broken.beads(), broken.radius());
    let length = |[from, to]: [f64; 2]| Stretch { from: from * radius, to: to * radius };
    let laid: Vec<Stretch> = beads.iter().copied().map(length).collect();
    built.notices.extend(broken_seam::told(&[length([0.0, TAU])], &laid)?);
    built.bodies = broken.cut(built.bodies)?;
    if let Some(&[start, _]) = beads.first() {
        let halves = [[start, start + PI], [start + PI, start + TAU]].map(|half| broken.course(half));
        built.notices.push(WeldNotice::PathCourse { points: path_course(&exact_path(&halves)?)? });
        let next = beads.iter().skip(1).map(|bead| bead[0]).chain([start + TAU]);
        let stretches = beads.iter().zip(next).map(|(bead, next)| [bead[1], next].map(|turn| (turn - start) * radius)).collect();
        built.notices.push(WeldNotice::PathOpen { stretches });
    }
    Ok(built)
}

/// Whether `notice` says a hole or a notch interrupts the whole joint: lengths laid along the beads left of
/// it are clear of it.
pub(super) fn tells(notice: &WeldNotice) -> bool {
    matches!(notice, WeldNotice::Groove(note) if note.text.starts_with("a hole or a notch interrupts the seam"))
}
