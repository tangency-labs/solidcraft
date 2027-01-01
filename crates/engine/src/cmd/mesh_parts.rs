//! Whether the overlapping parts of a mesh an older build converted are united in a design just opened
//! ([`solidcraft_doc::mesh_parts`]).

use std::collections::BTreeSet;

use solidcraft_doc::{Document, FeatureKind, Model, ModelState, mesh_parts};

use super::open_saved_model::difference;
use crate::Session;

/// Unite them in `s`, just opened, where every name the design has of their faces still finds its face
/// and every step leaves the bodies it did, and else keep the body it was saved with. It is no unsaved
/// change and no undo step, and nothing is evaluated again where no parts overlap. Returns whether the design says anything new of them.
pub(crate) fn settle(s: &mut Session) -> bool {
    let Some((doc, kept)) = mesh_parts::settled(&s.doc, &s.model) else { return false };
    let clean = !s.document_differs();
    let unsettled = (s.doc.clone(), s.model.clone());
    let ids: Vec<u64> = doc.features.iter().map(|f| f.id).collect();
    let changed: Vec<u64> = ids.into_iter().filter(|id| doc.feature(*id) != s.doc.feature(*id)).collect();
    let keep = s.model.pinned_prefix(&s.doc, &changed);
    s.set_doc(doc);
    // Each conversion has the body it had: no result changes.
    s.model.refingerprint_shared(&s.doc, keep);
    if !kept.is_empty() {
        if s.model.results.iter().any(|r| r.is_unkept()) {
            super::piece_names::evaluate_afresh(s);
        }
        let apart = (s.doc.clone(), s.model.clone());
        s.set_doc(mesh_parts::united(&apart.0, &kept));
        s.refresh();
        if solidcraft_doc::progress::cancelled() {
            // Nothing was seen: the next open looks.
            (s.doc, s.model) = unsettled;
            return false;
        }
        if !(mesh_parts::holds(&apart.0, &kept, &apart.1, &s.model) && leaves_the_same_bodies(&apart.0, &apart.1, &s.model)) {
            (s.doc, s.model) = apart;
            s.refresh();
        }
    }
    if clean {
        s.saved = s.doc.clone();
        s.forget_dirty_answer();
    }
    true
}

/// Whether every step of `doc` leaves bodies of the same names in `now` as in `was`, and an Unstitch of
/// every face the same pieces. Later steps use a piece by the body's name alone, so no name of a face
/// tells that Body4 is another face now. Pieces that only come in another order are the same: the saved
/// names are settled after this (`piece_names.rs`).
fn leaves_the_same_bodies(doc: &Document, was: &Model, now: &Model) -> bool {
    let names = |state: &ModelState| state.bodies.iter().map(|b| b.name.clone()).collect::<BTreeSet<_>>();
    doc.features.iter().all(|f| {
        let (Some(before), Some(after)) = (was.result(f.id), now.result(f.id)) else { return false };
        if before.skipped || before.error.is_some() {
            return true;
        }
        if names(&before.state) != names(&after.state) {
            return false;
        }
        if !matches!(&f.kind, FeatureKind::Unstitch { faces, edges, .. } if faces.is_empty() && edges.is_empty()) {
            return true;
        }
        let mut pieces: Vec<_> = after.state.bodies.iter().filter(|b| b.feature == f.id).collect();
        before.state.bodies.iter().filter(|b| b.feature == f.id).all(|piece| {
            let same = pieces.iter().position(|b| difference(piece, Some(b)).is_none());
            same.map(|at| pieces.swap_remove(at)).is_some()
        })
    })
}

/// Take into `doc`, edited meanwhile, what `from`, the same design as it was settled beside the window,
/// says of its converted meshes. Whether there was one to settle.
pub(crate) fn take(doc: &mut Document, from: &Document) -> bool {
    let mut taken = false;
    for f in &from.features {
        let FeatureKind::MeshConvert { united_faces: settled, parts_unsettled: false, .. } = &f.kind else { continue };
        if let Some(FeatureKind::MeshConvert { united_faces, parts_unsettled: parts_unsettled @ true, .. }) =
            doc.feature_mut(f.id).map(|f| &mut f.kind)
        {
            *united_faces = *settled;
            *parts_unsettled = false;
            taken = true;
        }
    }
    taken
}
