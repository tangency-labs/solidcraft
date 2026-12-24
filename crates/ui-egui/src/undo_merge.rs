//! Several undo steps merged into one: a chat message's changes, a 3D line with the Along Axis
//! constraints its tool adds, an inline sketch command, a canvas edit. [`UndoMark`] notes where the
//! history was before the steps; [`merge_undo`] folds the steps made since into one.

use std::sync::Arc;

use solidcraft_engine::doc::Document;
use solidcraft_engine::{Snapshot, StepId};

/// Which undo step is the last one done: the history's depth and its top step.
#[derive(Clone, Debug)]
pub struct UndoMark {
    pub(crate) depth: usize,
    pub(crate) top: Option<StepId>,
}

impl UndoMark {
    pub fn of(undo: &[Snapshot]) -> Self {
        UndoMark { depth: undo.len(), top: undo.last().map(|step| step.id) }
    }

    /// Whether `undo` is still as it was when marked.
    pub fn is_at(&self, undo: &[Snapshot]) -> bool {
        self.depth == undo.len() && self.top == undo.last().map(|step| step.id)
    }
}

/// Where the undo history was when a gesture began, so all its steps fold into one. The step that
/// was on top then is found again by its id, not by the history's length: a full history drops
/// its oldest step for each new one and keeps its length (#37132).
#[derive(Clone, Debug)]
pub struct GestureStart(Arc<UndoMark>);

impl GestureStart {
    pub(crate) fn of(undo: &[Snapshot]) -> Self {
        GestureStart(Arc::new(UndoMark::of(undo)))
    }

    /// Keep only the first of the steps made since: it goes back to before the gesture.
    pub(crate) fn fold(&self, undo: &mut Vec<Snapshot>) {
        undo.truncate(self.first(undo) + 1);
    }

    /// Drop the steps made since: what they did belongs to the step on top at the start.
    pub(crate) fn join(&self, undo: &mut Vec<Snapshot>) {
        undo.truncate(self.first(undo));
    }

    /// The first step made since, if there is one.
    pub(crate) fn first_step<'a>(&self, undo: &'a [Snapshot]) -> Option<&'a Snapshot> {
        undo.get(self.first(undo))
    }

    /// For a card that stays open: when Undo has taken the step on top at the start, the steps made
    /// from here on are the card's.
    pub(crate) fn follow_undo(&mut self, undo: &[Snapshot]) {
        if self.0.top.is_some_and(|top| !undo.iter().any(|step| step.id == top)) {
            *self = GestureStart::of(undo);
        }
    }

    /// Where the first step made since is, or would be. With the step on top at the start gone, that
    /// is where it was in the history then.
    fn first(&self, undo: &[Snapshot]) -> usize {
        match self.0.top {
            None => 0,
            Some(top) => undo.iter().rposition(|step| step.id == top).map_or(self.0.depth, |at| at + 1),
        }
    }
}

impl PartialEq for GestureStart {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// Whether `now` is the design `then` after a save left its saved notes out (`file.save_as` with
/// `design_notes: false`): that gives every step a new design, perhaps named after the file.
fn left_notes_out(then: &Document, now: &Document) -> bool {
    if then.design_notes.entries.is_empty() || !now.design_notes.entries.is_empty() || then.features.len() != now.features.len() {
        return false;
    }
    let mut without = then.clone();
    without.design_notes.clear();
    without.name.clone_from(&now.name);
    without == *now
}

/// Merge the undo steps made since `start_doc` (with the history at `start`) into one, labelled
/// `label`; how many steps it took in (0: none were made, the history no longer reaches that far, or
/// they changed several parts of the design, whose steps are each undone in their own part).
pub(crate) fn merge_undo(undo: &mut Vec<Snapshot>, start_doc: &Arc<Document>, start: &UndoMark, label: &str) -> usize {
    if start.is_at(undo) {
        return 0;
    }
    // The first step to merge follows the top step at the start. A full history can have dropped
    // that one: look below where it was for the design the first step saved.
    let below = 0..undo.len().min(start.depth);
    let trimmed = undo.len() >= start.depth;
    let first = match start.top {
        None => Some(0),
        Some(top) => undo.iter().rposition(|step| step.id == top).map(|at| at + 1),
    }
    .or_else(|| below.clone().rev().find(|&i| trimmed && undo.get(i).is_some_and(|s| Arc::ptr_eq(&s.doc, start_doc))))
    .or_else(|| below.rev().find(|&i| trimmed && undo.get(i).is_some_and(|s| left_notes_out(start_doc, &s.doc))));
    let Some(first) = first.filter(|&f| f < undo.len()) else {
        return 0;
    };
    let part = undo.get(first).map(|s| s.part);
    if undo.iter().skip(first).any(|s| Some(s.part) != part) {
        return 0;
    }
    let steps = undo.len() - first;
    let grouped: usize = undo[first..].iter().map(|s| s.steps).sum();
    // The merged step brings back the section as it was before the first step that changed it.
    let section = undo.get(first..).and_then(|merged| merged.iter().find_map(|s| s.section.clone()));
    undo.truncate(first + 1);
    if let Some(s) = undo.get_mut(first) {
        s.label = label.to_string();
        s.steps = grouped.max(1);
        s.section = s.section.take().or(section);
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step() -> Snapshot {
        Snapshot::with_doc(Arc::default())
    }

    fn ids(undo: &[Snapshot]) -> Vec<StepId> {
        undo.iter().map(|step| step.id).collect()
    }

    /// Steps that hold the same state are told apart, wherever a full history has moved them.
    #[test]
    fn a_gesture_folds_its_own_steps_in_a_full_history() {
        let steps: Vec<_> = (0..6).map(|_| step()).collect();
        let start = GestureStart::of(&steps[..3]);
        let mut undo = steps[2..6].to_vec();
        start.fold(&mut undo);
        assert_eq!(ids(&undo), ids(&steps[2..4]), "the first step of the gesture stays");
        start.join(&mut undo);
        assert_eq!(ids(&undo), ids(&steps[2..3]), "joined to the step before it");
        start.fold(&mut undo);
        assert_eq!(ids(&undo), ids(&steps[2..3]), "a gesture that made no step folds nothing");
    }

    /// #33142: a turn whose start a full history dropped is still merged when a save during it took
    /// the saved notes out of the steps, which gives each a new design.
    #[test]
    fn a_start_is_found_after_a_save_left_the_notes_out() {
        let base = Document::new("Part");
        let design = |edits: u64, notes: bool, name: &str| {
            let mut doc = base.clone();
            doc.name = name.into();
            doc.next_id += edits;
            if notes {
                doc.design_notes.push(Default::default());
            }
            Arc::new(doc)
        };
        let start_doc = design(3, true, "Part");
        // The step on top at the start is gone, as are the notes.
        let start = UndoMark { depth: 3, top: Some(step().id) };
        let mut undo: Vec<_> = (2..5).map(|n| Snapshot::with_doc(design(n, false, "Copy"))).collect();
        let first = undo[1].id;
        assert_eq!(merge_undo(&mut undo, &start_doc, &start, "Agent"), 2);
        assert_eq!((undo.len(), undo[1].id, undo[1].label.as_str()), (2, first, "Agent"));
        // No design of the history is the turn's start: nothing is merged.
        let mut undo: Vec<_> = (5..8).map(|n| Snapshot::with_doc(design(n, false, "Copy"))).collect();
        assert_eq!(merge_undo(&mut undo, &start_doc, &start, "Agent"), 0);
    }

    /// An open card whose starting step was undone folds the steps it makes after that.
    #[test]
    fn an_open_card_follows_an_undo_past_its_start() {
        let mut undo: Vec<_> = (0..3).map(|_| step()).collect();
        let mut start = GestureStart::of(&undo);
        undo.pop();
        start.follow_undo(&undo);
        let kept = ids(&undo);
        undo.extend([step(), step()]);
        start.follow_undo(&undo);
        start.fold(&mut undo);
        assert_eq!((undo.len(), &ids(&undo)[..2]), (3, &kept[..]));
    }
}
