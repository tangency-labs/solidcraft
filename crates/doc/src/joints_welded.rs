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
//! - Where the timeline is replayed, a weld is known only once the bodies it ties are built, and the
//!   joints may have placed some of its parts by then: it holds them as they start ([`Replayed`]).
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
use crate::{Document, IDENTITY, Mat, ModelState, mat_inverse, mat_mul};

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

impl Document {
    /// The occurrences welded to each other, directly or through other welds, in `st`.
    fn weldments(&self, st: &ModelState) -> Vec<Vec<u64>> {
        let mut welded: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
        for joint in self.weld_joints(st, &self.rigid_group_joints()) {
            let (a, b) = (joint.a.occurrence, joint.b.occurrence);
            welded.entry(a).or_default().insert(b);
            welded.entry(b).or_default().insert(a);
        }
        let (mut out, mut seen) = (Vec::new(), BTreeSet::new());
        for first in welded.keys() {
            let (mut weldment, mut walk) = (Vec::new(), vec![*first]);
            while let Some(part) = walk.pop() {
                if seen.insert(part) {
                    weldment.push(part);
                    walk.extend(welded.get(&part).into_iter().flatten());
                }
            }
            if !weldment.is_empty() {
                out.push(weldment);
            }
        }
        out
    }

    /// The occurrences with a captured start ([`crate::Occurrence::base_transform`]) that welds carry
    /// along with a part joints place from the start of the timeline. Such a start has to go with the
    /// joints as the other parts of the weldment do, which have none: it is where the part stands less
    /// its captured moves ([`Self::starts_of_welded`]).
    pub fn welded_with_starts(&self, st: &ModelState) -> std::collections::HashSet<u64> {
        // First: a drag asks this on each step, of designs without a weld too.
        if self.welds.is_empty() {
            return Default::default();
        }
        let with_start: BTreeSet<u64> = self.occurrences.iter().filter(|o| o.base_transform.is_some()).map(|o| o.id).collect();
        if with_start.is_empty() {
            return Default::default();
        }
        let jointed = self.jointed_from_start();
        let carried = self.weldments(st).into_iter().filter(|weldment| weldment.iter().any(|part| jointed.contains(part)));
        carried.flatten().filter(|part| with_start.contains(part) && !jointed.contains(part)).collect()
    }

    /// The starts of [`Self::welded_with_starts`] that are not where the part stands less its captured
    /// moves, as they should be.
    pub fn starts_of_welded(&self, st: &ModelState) -> Vec<(u64, Mat)> {
        let welded = self.welded_with_starts(st);
        if welded.is_empty() {
            return Vec::new();
        }
        let Ok((moved, _)) = self.replay_occurrence_transforms() else { return Vec::new() };
        let parts = self.occurrences.iter().filter(|o| welded.contains(&o.id));
        parts
            .filter_map(|o| {
                let to = moved.get(&o.id).filter(|to| placement_moved(to, &o.transform))?;
                let mut part = o.clone();
                part.adjust_base_for_direct_move(to, &o.transform);
                Some((o.id, part.base_transform?))
            })
            .collect()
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
    solve_and_put_back(doc, stood, st, held, analysis).0
}

/// [`solve_after_moves`], and the parts whose move the joints did not keep, with where they stood.
fn solve_and_put_back(
    doc: &Document,
    stood: &BTreeMap<u64, Mat>,
    st: &ModelState,
    held: &Held,
    analysis: Analysis,
) -> (Solution, BTreeMap<u64, Mat>) {
    let sol = solve_holding_with_analysis(doc, st, held, analysis);
    if doc.welds.is_empty() || sol.world.is_empty() {
        return (sol, BTreeMap::new());
    }
    let now = Worlds::of(doc);
    let groups = doc.rigid_group_joints();
    let jointed: BTreeSet<u64> =
        doc.assembly.joints.iter().filter(|j| !j.suppressed).chain(&groups).flat_map(|j| [j.a.occurrence, j.b.occurrence]).collect();
    let put_back = |(id, to): (&u64, &Mat)| {
        // What only welds hold keeps its move: they hold it where it was moved to.
        let (was, at) = (stood.get(id).filter(|_| jointed.contains(id))?, now.world(*id));
        (placement_moved(was, &at) && placement_moved(&at, to)).then_some((*id, *was))
    };
    let back: BTreeMap<u64, Mat> = sol.world.iter().filter_map(put_back).collect();
    if back.is_empty() {
        return (sol, back);
    }
    let Some(unmoved) = doc.with_joint_solution(&Solution { world: back.clone(), ..Solution::default() }) else { return (sol, BTreeMap::new()) };
    let mut sol = solve_holding_with_analysis(&unmoved, st, held, analysis);
    // A part back where it was is exactly there, without the solve's rounding.
    for (id, was) in &back {
        let to = sol.world.entry(*id).or_insert(*was);
        if !placement_moved(was, to) {
            *to = *was;
        }
    }
    (sol, back)
}

/// The parts of a design with welds while its timeline is replayed.
///
/// The parts start as they stand in the design, less their captured moves, and so stand to each other
/// as the joints' last values have them. The joints start at the values they had before they were
/// captured, and are solved for features that read placements before every body is built. A weld with
/// a part not built yet is not in that solve: a joint then moved one of its parts alone, and the weld,
/// which holds its parts where they stand, held them that much apart from then on. Each replay added
/// as much again (#45977).
#[derive(Clone, Debug)]
pub struct Replayed {
    /// Where the joints last had every occurrence ([`solve_after_moves`]).
    stood: BTreeMap<u64, Mat>,
    /// How far the joints have taken each occurrence since the start, as a motion in the world.
    /// The parts of a weld go together, so one that differs was not welded in an earlier solve.
    taken: BTreeMap<u64, Mat>,
    /// Until the first solve: the occurrences that start where the design has them because joints
    /// connect them, with the motion, in their own frame, to the start recorded for them.
    starts: BTreeMap<u64, Mat>,
    /// The occurrences put at that recorded start since no joint could place them, each with the
    /// one of `starts` it went with. Until a joint does, they take nothing along.
    unplaced: BTreeMap<u64, u64>,
}

impl Replayed {
    /// `doc` at the start of its timeline. `starts`: see [`Self::starts`].
    pub fn of(doc: &Document, starts: BTreeMap<u64, Mat>) -> Self {
        Self { stood: worlds_by_id(doc), taken: BTreeMap::new(), starts, unplaced: BTreeMap::new() }
    }

    /// Every move made in `doc` so far is kept: there is no joint to put a part back.
    pub fn keep_moves(&mut self, doc: &Document) {
        self.stood = worlds_by_id(doc);
    }

    /// [`solve_after_moves`] for `doc`, with the parts of each weld held as they started and as their
    /// own moves have moved them since. A part whose joints cannot be solved, such as one on a
    /// suppressed sketch, is put at its recorded start in `doc` first.
    pub fn place(&mut self, doc: &mut Document, st: &ModelState) -> Solution {
        let before = (!self.starts.is_empty() || !self.unplaced.is_empty()).then(|| self.clone());
        let sol = self.place_from_here(doc, st);
        let Some(mut before) = before else { return sol };
        let placed = doc.jointed_without(&sol.errors.iter().map(|(joint, ..)| *joint).collect());
        let waiting = before.unplaced.len();
        before.unplaced.retain(|_, with| !placed.contains(with));
        let starts: Vec<(u64, Mat)> = std::mem::take(&mut before.starts).into_iter().filter(|(part, _)| !placed.contains(part)).collect();
        if starts.is_empty() && before.unplaced.len() == waiting {
            self.starts.clear();
            return sol;
        }
        for (part, by) in starts {
            before.put_at_start(doc, part, &by);
        }
        *self = before;
        self.place_from_here(doc, st)
    }

    /// Puts `part` at its recorded start, `by` from where it started, with what is inside it.
    fn put_at_start(&mut self, doc: &mut Document, part: u64, by: &Mat) {
        let was = worlds_by_id(doc);
        for o in doc.occurrences.iter_mut().filter(|o| o.id == part) {
            o.transform = mat_mul(&o.transform, by);
        }
        for (id, to) in worlds_by_id(doc) {
            let Some(from) = was.get(&id).filter(|from| **from != to) else { continue };
            let Some(inverse) = mat_inverse(from) else { continue };
            let by = mat_mul(&to, &inverse);
            for at in [self.stood.get_mut(&id), Some(self.taken.entry(id).or_insert(IDENTITY))].into_iter().flatten() {
                *at = mat_mul(&by, at);
            }
            self.unplaced.insert(id, part);
        }
    }

    fn place_from_here(&mut self, doc: &Document, st: &ModelState) -> Solution {
        let at = worlds_by_id(doc);
        let along = self.taken_along(doc, st, &at);
        let moved = (!along.is_empty()).then(|| doc.with_joint_solution(&Solution { world: along.clone(), ..Solution::default() })).flatten();
        // A part taken along was not moved by a capture: the joints do not put it back.
        for (id, to) in &along {
            if let (Some(stood), Some(at)) = (self.stood.get_mut(id), at.get(id))
                && !placement_moved(stood, at)
            {
                *stood = *to;
            }
        }
        let doc_at = moved.as_ref().unwrap_or(doc);
        let (mut sol, back) = solve_and_put_back(doc_at, &self.stood, st, &Held::new(), Analysis::Placement);
        for (id, to) in along {
            sol.world.entry(id).or_insert(to);
        }
        self.stood = worlds_by_id(doc.with_joint_solution(&sol).as_ref().unwrap_or(doc));
        for (id, to) in &self.stood {
            // A move the joints did not keep is no motion of theirs.
            let Some(from) = back.get(id).or_else(|| at.get(id)) else { continue };
            if from != to
                && let Some(inverse) = mat_inverse(from)
            {
                let by = mat_mul(to, &inverse);
                let taken = self.taken.entry(*id).or_insert(IDENTITY);
                *taken = mat_mul(&by, taken);
            }
        }
        sol
    }

    /// The parts of welds that the joints have not taken as far as another part of the same weldment,
    /// with where they are once taken along with it. A part fixed in place leads its weldment: the
    /// others come back to it, and it never goes along. `at`: where every occurrence is.
    fn taken_along(&self, doc: &Document, st: &ModelState, at: &BTreeMap<u64, Mat>) -> BTreeMap<u64, Mat> {
        let mut along = BTreeMap::new();
        if self.taken.is_empty() {
            return along;
        }
        let fixed = doc.fixed_in_place();
        for weldment in doc.weldments(st) {
            let leads = match weldment.iter().find(|part| fixed.contains(part)) {
                Some(part) => self.taken.get(part).unwrap_or(&IDENTITY),
                None => {
                    let placed = weldment.iter().filter(|part| !self.unplaced.contains_key(part));
                    let Some(leads) = placed.filter_map(|part| self.taken.get(part)).find(|by| placement_moved(&IDENTITY, by)) else { continue };
                    leads
                }
            };
            for part in weldment.into_iter().filter(|part| !fixed.contains(part) && !self.unplaced.contains_key(part)) {
                let own = self.taken.get(&part).unwrap_or(&IDENTITY);
                let (Some(own), Some(stands)) = (mat_inverse(own), at.get(&part)) else { continue };
                let to = mat_mul(leads, &mat_mul(&own, stands));
                if placement_moved(stands, &to) {
                    along.insert(part, to);
                }
            }
        }
        along
    }
}
