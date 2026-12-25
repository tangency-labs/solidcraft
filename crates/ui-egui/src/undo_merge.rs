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

    /// Whether no step was made since.
    pub(crate) fn is_at(&self, undo: &[Snapshot]) -> bool {
        self.0.is_at(undo)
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
    .or_else(|| below.rev().find(|&i| trimmed && undo.get(i).is_some_and(|s| s.holds(start_doc))));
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

    /// #33142: a turn whose start a full history dropped is still merged whole when a save during it
    /// renames the design and takes the saved notes out of every step, though the turn came back to the
    /// content it started from again and again.
    #[test]
    fn a_turns_start_is_found_after_a_save_rewrote_the_history() {
        use serde_json::json;
        let dir = std::env::temp_dir().join(format!("solidcraft-turn-start-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for notes in [false, true] {
            let mut s = solidcraft_engine::Session::default();
            let set = |s: &mut solidcraft_engine::Session, value: usize| {
                s.execute("parameters.change", &json!({"name": "a", "expression": value.to_string()})).unwrap()
            };
            s.execute("parameters.add", &json!({"name": "a", "expression": "0", "unit": ""})).unwrap();
            s.doc_mut().design_notes.push(Default::default());
            s.execute("file.save_as", &json!({"path": dir.join("Part.sc"), "cache": false})).unwrap();
            for i in 1..=200 {
                set(&mut s, 2 + i % 2);
            }
            let full = s.undo.len();
            // The turn: it leaves its starting value and comes back to it, until none of the steps from
            // before it is left.
            let (start_doc, start) = (s.doc.clone(), UndoMark::of(&s.undo));
            for i in 1..=full {
                set(&mut s, 2 + i % 2);
            }
            assert_eq!(s.undo.len(), full, "a full history");
            assert!(!s.undo.iter().any(|step| Some(step.id) == start.top));
            let first = s.undo[0].id;
            s.execute("file.save_as", &json!({"path": dir.join("Copy.sc"), "cache": false, "design_notes": notes})).unwrap();
            assert!(!s.undo.iter().any(|step| Arc::ptr_eq(&step.doc, &start_doc)), "every step has a new design");
            assert_eq!(merge_undo(&mut s.undo, &start_doc, &start, "Agent"), full, "notes kept: {notes}");
            assert_eq!(ids(&s.undo), [first]);
        }
        let _ = std::fs::remove_dir_all(&dir);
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
