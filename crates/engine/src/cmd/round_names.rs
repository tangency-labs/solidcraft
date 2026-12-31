//! The names of the faces of rounds, in a design an older build saved (#36528): as it opens, the steps
//! on such faces get the names the faces have today ([`solidcraft_doc::round_names`]). The names in the
//! saved bodies say which faces they were.

use std::collections::BTreeSet;
use std::sync::Arc;

use solidcraft_doc::{Document, ModelState, SavedModel};

use crate::Session;

/// Give the steps of `s`, just opened, that are on faces of rounds the names those faces have now,
/// by the bodies of `saved`, the model saved with the design. Nothing for a design this build saved.
/// It is no unsaved change and no undo step.
pub(super) fn settle(s: &mut Session, saved: Option<&SavedModel>) {
    if !s.doc.rounds_named_before {
        return;
    }
    let clean = !s.document_differs();
    if s.doc.names_round_pieces() {
        let states = saved.and_then(|m| m.states_after().ok()).unwrap_or_default();
        let older = saved.map(SavedModel::made_by_older_kernel).unwrap_or_default();
        let steps: Vec<(u64, bool)> = s.doc.features.iter().map(|f| (f.id, f.suppressed)).collect();
        // The state before the step, as it was saved: unknown after a step the file has no state of.
        let mut was = saved.map(|_| Arc::new(ModelState::default()));
        let mut now = Arc::new(ModelState::default());
        for (at, (id, suppressed)) in steps.iter().enumerate() {
            rename(s, *id, was.as_deref(), &now, &older);
            if !suppressed {
                was = states.get(at).cloned().flatten();
            }
            if let Some(result) = s.model.result(*id).filter(|r| !r.skipped) {
                now = result.state.clone();
            }
        }
        // The joints and the colours are on the finished bodies.
        let shown = s.model.state();
        rename(s, 0, was.as_deref(), &shown, &older);
    }
    s.doc_mut().rounds_named_before = false;
    if clean {
        s.saved = s.doc.clone();
        s.forget_dirty_answer();
    }
}

/// Rename the faces of step `id`, and build it and the steps after it again where that changes any.
fn rename(s: &mut Session, id: u64, was: Option<&ModelState>, now: &ModelState, older: &BTreeSet<u64>) {
    let renamed = s.doc.renamed_round_pieces(id, was, now, older);
    if renamed.is_empty() {
        return;
    }
    let mut doc = (*s.doc).clone();
    doc.rename_round_pieces(&renamed);
    doc.renamed_faces.extend(renamed);
    s.set_doc(doc);
    s.refresh();
}

/// Whether an older build saved `doc` with a step on a face of a round that [`settle`] has not
/// looked at yet.
pub(super) fn unsettled(doc: &Document) -> bool {
    doc.rounds_named_before && doc.names_round_pieces()
}

/// Take into `doc` the names that the steps of `from`, the same design as it was settled beside the
/// window, got. Whether that changed any.
pub(super) fn take(doc: &mut Document, from: &Document) -> bool {
    doc.rename_round_pieces(&from.renamed_faces)
}
