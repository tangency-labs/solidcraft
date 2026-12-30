//! The parts the weld in the panel joins (W40): those picked, and those its bead was found to lie on; and the
//! picks whose part is gone.
use super::{Built, Slot, WeldDialog, chip, joint_key, off_thread, row_items, take};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::ModelState;
use solidcraft_engine::doc::kernel_stamp::RunsOn;
use std::sync::Arc;

/// The parts found, with the picks ([`joint_key`]) they were found for.
pub(super) type Found = (String, Vec<String>);

/// Look, off the window thread, for the parts the beads of `built` lie on besides the picked ones. None
/// for a weld with no bead.
pub(super) fn look(runs_on: &RunsOn, built: &Built) -> Option<Slot<Found>> {
    let beads = built.beads.as_ref().ok()?.beads.clone();
    let ((settings, world), picks) = (built.from.clone(), built.joint.picks.clone());
    Some(off_thread(runs_on.clone(), move || (picks, solidcraft_engine::weld_beads::weld_found_parts(&settings, &beads, &world))))
}

/// Take what [`look`] found, once there. True while it still looks.
pub(super) fn looking(state: &mut WeldDialog) -> bool {
    let Some(slot) = &state.jobs.found else { return false };
    // (read before the result: a thread that has ended leaves its slot to this panel alone)
    let ended = Arc::strong_count(slot) == 1;
    let found = take(slot);
    if ended || found.is_some() {
        state.jobs.found = None;
    }
    if found.is_some() {
        state.found = found;
    }
    state.jobs.found.is_some()
}

/// Tell the panel which parts of `world` the weld joins, those picked first (none for a weld on a sketch),
/// and which rows of its pick list name a part that is gone.
pub(super) fn show(state: &mut WeldDialog, items: &[Sel], world: &ModelState) {
    fn part_of(sel: &Sel) -> Option<&str> {
        match sel {
            Sel::Face { body, .. } | Sel::Edge { body, .. } => Some(body),
            _ => None,
        }
    }
    let gone = |sel: &Sel| part_of(sel).is_some_and(|part| world.body(part).is_none());
    let listed = items.iter().filter(|sel| chip(sel).is_some());
    state.panel.picks_lost = listed.enumerate().filter(|(_, sel)| gone(sel)).map(|(row, _)| row).collect();
    let found = state.found.as_ref().filter(|(picks, _)| *picks == joint_key(state, items)).map(|(_, parts)| parts.clone());
    state.panel.joins_read = found.is_some();
    let mut joins: Vec<(String, bool)> = Vec::new();
    if !state.panel.floating {
        for part in row_items(state, items).iter().filter(|sel| !gone(sel)).filter_map(part_of) {
            if !joins.iter().any(|(name, _)| name == part) {
                joins.push((part.to_owned(), false));
            }
        }
    }
    if !joins.is_empty() {
        joins.extend(found.into_iter().flatten().map(|part| (part, true)));
    }
    state.panel.joins = joins;
}
