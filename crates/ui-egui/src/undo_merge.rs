//! Several undo steps merged into one: a chat message's changes, a 3D line with the Along Axis
//! constraints its tool adds, an inline sketch command, a canvas edit. [`UndoMark`] notes where the
//! history was before the steps; [`merge_undo`] folds the steps made since into one.

use std::sync::Arc;

use solidcraft_engine::Snapshot;
use solidcraft_engine::doc::Document;

/// Which undo step is the last one done: the history's depth and its top step.
#[derive(Clone, Debug)]
pub struct UndoMark {
    pub(crate) depth: usize,
    pub(crate) top: Option<Box<Snapshot>>,
}

impl UndoMark {
    pub fn of(undo: &[Snapshot]) -> Self {
        // Not the model the step goes back to: the history drops that with the step or past its
        // memory budget, and the chat keeps a mark for every message that changed the design.
        let top = undo.last().cloned().map(|mut step| {
            step.evaluated = None;
            Box::new(step)
        });
        UndoMark { depth: undo.len(), top }
    }

    /// Whether `undo` is still as it was when marked.
    pub fn is_at(&self, undo: &[Snapshot]) -> bool {
        self.depth == undo.len()
            && match (&self.top, undo.last()) {
                (Some(a), Some(b)) => same_step(a, b),
                (a, b) => a.is_none() && b.is_none(),
            }
    }
}

/// Where the undo history was when a gesture began, so all its steps fold into one. The step that
/// was on top then is found again by what it is, not by the history's length: a full history drops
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
        let UndoMark { depth, top } = &*self.0;
        let first = match top {
            None => 0,
            Some(top) => (0..undo.len().min(*depth)).rev().find(|&i| undo.get(i).is_some_and(|s| same_step(s, top))).map_or(*depth, |i| i + 1),
        };
        undo.truncate(first + 1);
    }
}

impl PartialEq for GestureStart {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

fn same_step(a: &Snapshot, b: &Snapshot) -> bool {
    Arc::ptr_eq(&a.doc, &b.doc)
        && a.label == b.label
        && a.section == b.section
        && a.visibility == b.visibility
        && a.active_sketch == b.active_sketch
        && a.pending_moves == b.pending_moves
}

/// Merge the undo steps made since `start_doc` (with the history at `start`) into one, labelled
/// `label`; how many steps it took in (0: none were made, the history no longer reaches that far, or
/// they changed several parts of the design, whose steps are each undone in their own part).
pub(crate) fn merge_undo(undo: &mut Vec<Snapshot>, start_doc: &Arc<Document>, start: &UndoMark, label: &str) -> usize {
    if start.is_at(undo) {
        return 0;
    }
    // The first step to merge follows the top step at the start; a full history drops its oldest
    // steps, so look at or below where that was, and past it for the design the first step saved.
    let below = 0..undo.len().min(start.depth);
    let trimmed = undo.len() >= start.depth;
    let first = match &start.top {
        None => Some(0),
        Some(top) => below.clone().rev().find(|&i| undo.get(i).is_some_and(|s| same_step(s, top))).map(|i| i + 1),
    }
    .or_else(|| below.rev().find(|&i| trimmed && undo.get(i).is_some_and(|s| Arc::ptr_eq(&s.doc, start_doc))));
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
