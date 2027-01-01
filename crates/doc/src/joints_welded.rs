//! Welded parts act as one fixed joint (#24180, 12 Dec 2026): they move as one and cannot be
//! pulled apart. The parts a weld's picks name and the parts its beads touch are tied together,
//! and with every part welded to one of them, into a weldment: a spot picked on its top sheet
//! ties the sheet under it too (18 Dec).
//!
//! - A move of some of a weldment's bodies takes the rest along ([`Document::welded_to`]).
//! - In an assembly each weld joining parts of two occurrences is one rigid joint for the solver
//!   ([`Document::weld_joints`]), held where the parts stand, as a rigid group's are: drags,
//!   joints and motion carry the weldment, and a joint that would pull it apart conflicts with
//!   the weld's joint, which every conflict names `W1 weld` ([`weld_joint_name`]).
//! - A part that was moved and that its joints put back leaves the parts welded to it where they
//!   were: the solve after a move takes the hold from before it ([`solve_after_moves`]).
//!
//! A weld converted to bodies (`weld.to_bodies`) ties those bodies too, and the parts its beads
//! touched then.
//!
//! The parts a bead touches are known once its beads are built ([`Document::weld_touches`], filled
//! by the engine: by the view, or before a command that moves or solves parts where no view
//! draws them).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

use super::{
    Analysis, Held, Joint, Solution, occurrence_world, occurrence_worlds, placed::Worlds, placement_moved, rigid_groups::rigid_joint,
    solve_holding_with_analysis,
};
use crate::weld::WeldRecord;
use crate::{Document, Mat, ModelState, mat_inverse, mat_mul};

/// Per weld id, the parts its beads touch, by body name ([`Document::weld_touches`]).
pub type WeldTouches = Arc<Mutex<BTreeMap<u64, BTreeSet<String>>>>;

impl Document {
    /// The parts weld `record` ties, by body name: those its picks name and those its beads touch.
    /// A suppressed weld builds nothing and ties nothing.
    pub fn weld_parts(&self, record: &WeldRecord) -> BTreeSet<String> {
        if record.suppressed { BTreeSet::new() } else { self.parts_at_weld(record) }
    }

    /// The parts weld `record` is on, by body name, also while it is suppressed: those its picks
    /// name and those its beads touched when they were built.
    pub fn parts_at_weld(&self, record: &WeldRecord) -> BTreeSet<String> {
        let mut parts: BTreeSet<String> = record.settings.picks.values().flatten().filter_map(|p| p.body.clone()).collect();
        if let Ok(touched) = self.weld_touches.lock()
            && let Some(more) = touched.get(&record.id)
        {
            parts.extend(more.iter().cloned());
        }
        parts
    }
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
        let ties: Vec<(BTreeSet<String>, u64)> = self.welds.iter().map(|w| (self.weld_parts(w), w.id)).filter(|(p, _)| p.len() > 1).collect();
        let mut reached: BTreeSet<&str> = bodies.iter().map(String::as_str).collect();
        let mut out = Vec::new();
        loop {
            let mut grew = false;
            for (tied, id) in &ties {
                if tied.iter().any(|b| reached.contains(b.as_str())) {
                    for b in tied {
                        if reached.insert(b) {
                            out.push((b.clone(), *id));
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

    /// One rigid joint per weld whose parts lie in two or more placements (`st` is the model, its
    /// bodies named in the world as the weld's picks name them): from the first placement to each
    /// other, holding it where it stands now. A placement is its whole path, so two copies of one
    /// sub-assembly are two (their parts share the inner occurrence); each side is anchored as a
    /// picked joint origin is ([`super::origin_anchor`]). Ids count down from `u64::MAX` past the
    /// design's joints and `held`'s.
    pub fn weld_joints(&self, st: &ModelState, held: &[Joint]) -> Vec<Joint> {
        if self.welds.is_empty() || self.occurrences.is_empty() {
            return Vec::new();
        }
        let placed: BTreeMap<String, Vec<u64>> = self.body_frames_with_source(st).into_iter().map(|(world, _, _, path, _)| (world, path)).collect();
        let worlds: BTreeMap<Vec<u64>, crate::Mat> = self.placements().into_iter().map(|(_, path, m)| (path, m)).collect();
        // a side's anchor, what it is inside, and the world of the part it holds: the copy's own
        // placement where it is inside another copy than the first
        let side = |path: &Vec<u64>| {
            let (anchor, inside) = super::origin_anchor(self, path);
            let world = match worlds.get(path) {
                Some(m) if !inside.is_empty() => *m,
                _ => occurrence_world(self, anchor),
            };
            (anchor, inside, world)
        };
        // a converted weld's body in the root has no placement to move with: it must not hold the
        // parts to the root either
        let copies: BTreeSet<&str> =
            self.weld_bodies.iter().filter_map(|b| self.feature(b.feature)).flat_map(|f| f.body_names.iter().map(String::as_str)).collect();
        let taken: BTreeSet<u64> = self.assembly.joints.iter().chain(held).map(|j| j.id).collect();
        let mut next = u64::MAX;
        let mut out = Vec::new();
        for weld in &self.welds {
            let paths: BTreeSet<&Vec<u64>> =
                self.weld_parts(weld).iter().filter_map(|b| placed.get(b).filter(|path| !path.is_empty() || !copies.contains(b.as_str()))).collect();
            let mut each = paths.into_iter().map(&side);
            let Some((a, a_inside, a_world)) = each.next() else { continue };
            let Some(from_a) = mat_inverse(&a_world) else { continue };
            for (b, b_inside, b_world) in each {
                while taken.contains(&next) {
                    next = next.saturating_sub(1);
                }
                let mut joint = rigid_joint(next, weld_joint_name(weld), a, &mat_mul(&from_a, &b_world), b);
                (joint.a.inside, joint.b.inside) = (a_inside.clone(), b_inside);
                out.push(joint);
                next = next.saturating_sub(1);
            }
        }
        out
    }
}

/// Where every occurrence of `doc` is in the world, by id, for [`solve_after_moves`].
pub fn worlds_by_id(doc: &Document) -> BTreeMap<u64, Mat> {
    let mut worlds = BTreeMap::new();
    // The first occurrence of an id is the one a search finds.
    for (o, world) in doc.occurrences.iter().zip(occurrence_worlds(doc)) {
        worlds.entry(o.id).or_insert(world);
    }
    worlds
}

/// [`solve_holding_with_analysis`] of a design whose parts were moved since its joints last placed
/// them. `stood`: where they were then ([`worlds_by_id`]).
///
/// A weld holds its parts where they stand, which after a move is where the move put them. A part
/// its joints put back would so take the parts welded to it along by as much as it goes back
/// (#45332). Its move does not hold, so the joints are solved again as if it had not been made.
pub fn solve_after_moves(doc: &Document, stood: &BTreeMap<u64, Mat>, st: &ModelState, held: &Held, analysis: Analysis) -> Solution {
    let sol = solve_holding_with_analysis(doc, st, held, analysis);
    if doc.welds.is_empty() || sol.world.is_empty() {
        return sol;
    }
    let now = Worlds::of(doc);
    let put_back = |(id, to): (&u64, &Mat)| {
        let (was, at) = (stood.get(id)?, now.world(*id));
        (placement_moved(was, &at) && placement_moved(&at, to)).then_some((*id, *was))
    };
    let back: BTreeMap<u64, Mat> = sol.world.iter().filter_map(put_back).collect();
    if back.is_empty() {
        return sol;
    }
    let Some(unmoved) = doc.with_joint_solution(&Solution { world: back.clone(), ..Solution::default() }) else { return sol };
    let mut sol = solve_holding_with_analysis(&unmoved, st, held, analysis);
    // A part back where it was is exactly there, without the solve's rounding.
    for (id, was) in back {
        let to = sol.world.entry(id).or_insert(was);
        if !placement_moved(&was, to) {
            *to = was;
        }
    }
    sol
}
