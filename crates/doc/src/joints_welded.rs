//! Welded parts act as one fixed joint (#24180, 12 Dec 2026): they move as one and cannot be
//! pulled apart. The parts a weld's picks name are tied together, and with every part welded to
//! one of them, into a weldment.
//!
//! - A move of some of a weldment's bodies takes the rest along ([`Document::welded_to`]).
//! - In an assembly each weld joining parts of two occurrences is one rigid joint for the solver
//!   ([`Document::weld_joints`]), held where the parts stand, as a rigid group's are: drags,
//!   joints and motion carry the weldment, and a joint that would pull it apart conflicts with
//!   the weld's joint, which every conflict names `W1 weld` ([`weld_joint_name`]).
//!
//! shortcut: a weld ties only the parts its picks name; one naming a single part (a spot picked
//! on its top sheet) or none (a floating weld) ties nothing. Tie the parts its beads touch when
//! such a weld must hold its parts too.

use std::collections::{BTreeMap, BTreeSet};

use super::{Joint, occurrence_world, rigid_groups::rigid_joint};
use crate::weld::WeldRecord;
use crate::{Document, ModelState, mat_inverse, mat_mul};

/// The parts weld `record`'s picks name, by body name.
fn parts(record: &WeldRecord) -> BTreeSet<&str> {
    record.settings.picks.values().flatten().filter_map(|p| p.body.as_deref()).collect()
}

/// The name of the rigid joint weld `record` stands for in the solver, which the conflicts and
/// refusals it causes give: `W1 weld`, or the weld's label and `weld`.
pub fn weld_joint_name(record: &WeldRecord) -> String {
    format!("{} weld", record.name())
}

impl Document {
    /// The bodies welded to any of `bodies`, directly or through other welds, that are not among
    /// them, each with the id of the weld that ties it in. Empty when none of them is welded.
    pub fn welded_to(&self, bodies: &[String]) -> Vec<(String, u64)> {
        let ties: Vec<(BTreeSet<&str>, u64)> = self.welds.iter().map(|w| (parts(w), w.id)).filter(|(p, _)| p.len() > 1).collect();
        let mut reached: BTreeSet<&str> = bodies.iter().map(String::as_str).collect();
        let mut out = Vec::new();
        loop {
            let mut grew = false;
            for (tied, id) in &ties {
                if tied.iter().any(|b| reached.contains(b)) {
                    for &b in tied {
                        if reached.insert(b) {
                            out.push((b.to_owned(), *id));
                            grew = true;
                        }
                    }
                }
            }
            if !grew {
                return out;
            }
        }
    }

    /// One rigid joint per weld whose parts lie in two or more occurrences (`st` is the model,
    /// its bodies named in the world as the weld's picks name them): from the first occurrence
    /// to each other, holding it where it stands now. Ids count down from `u64::MAX` past the
    /// design's joints and `held`'s.
    pub fn weld_joints(&self, st: &ModelState, held: &[Joint]) -> Vec<Joint> {
        if self.welds.is_empty() || self.occurrences.is_empty() {
            return Vec::new();
        }
        let placed: BTreeMap<String, u64> =
            self.body_frames_with_source(st).into_iter().map(|(world, _, _, path, _)| (world, path.last().copied().unwrap_or(0))).collect();
        let taken: BTreeSet<u64> = self.assembly.joints.iter().chain(held).map(|j| j.id).collect();
        let mut next = u64::MAX;
        let mut out = Vec::new();
        for weld in &self.welds {
            let occurrences: BTreeSet<u64> = parts(weld).into_iter().filter_map(|b| placed.get(b).copied()).collect();
            let mut each = occurrences.into_iter();
            let Some(a) = each.next() else { continue };
            let Some(from_a) = mat_inverse(&occurrence_world(self, a)) else { continue };
            for b in each {
                while taken.contains(&next) {
                    next = next.saturating_sub(1);
                }
                out.push(rigid_joint(next, weld_joint_name(weld), a, &mat_mul(&from_a, &occurrence_world(self, b)), b));
                next = next.saturating_sub(1);
            }
        }
        out
    }
}
