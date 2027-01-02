//! Which way the numbered pieces of a face are counted, kept once a feature refers to one (#38805):
//! the numbers then stay when a dimension changes ([`solidcraft_doc::PieceAxis`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Weak};

use solidcraft_doc::{Document, ModelState, PieceAxis};

use crate::Session;

/// Per feature, the names it refers to that were looked up, with the state it was evaluated to and
/// whether their direction is kept: while that state stands, looking again finds the same.
pub(crate) type PieceAxesAsked = BTreeMap<u64, (Weak<ModelState>, BTreeMap<String, bool>)>;

/// The names whose direction a feature of `doc` keeps.
fn kept_names(doc: &Document) -> BTreeSet<&str> {
    doc.features.iter().flat_map(|f| &f.piece_axes).map(|kept| kept.pieces.as_str()).collect()
}

/// Whether a feature after the timeline marker of `doc` refers to a numbered piece whose direction is
/// not kept: only the whole timeline shows it. The name the piece has now decides: the one from before
/// a later cut can be kept for another feature's pick, and says nothing about this one.
pub(crate) fn rolled_back_pieces_uncounted(doc: &Document, marker: usize) -> bool {
    let kept = kept_names(doc);
    let mut past = doc.features.iter().skip(marker).filter(|f| !f.suppressed).flat_map(solidcraft_doc::numbered_pieces_of);
    past.any(|numbered| !kept.contains(numbered.pieces))
}

impl Session {
    /// The directions still to keep, each with the feature that numbered the pieces: those of the
    /// pieces a feature refers to and that one does not keep yet, read from the numbers they have now.
    /// A name is looked up again only once something before the feature changed: a lost reference would
    /// otherwise search the whole timeline on every command.
    pub(crate) fn piece_axes_to_keep(&mut self) -> Vec<(u64, PieceAxis)> {
        let kept = kept_names(&self.doc);
        let mut found: Vec<(u64, PieceAxis)> = Vec::new();
        let mut asked = PieceAxesAsked::new();
        let mut now: BTreeMap<&str, bool> = BTreeMap::new();
        for f in &self.doc.features {
            let numbered = solidcraft_doc::numbered_pieces_of(f);
            if numbered.is_empty() {
                continue;
            }
            let Some(result) = self.model.result(f.id) else { continue };
            let before = self.piece_axes_asked.get(&f.id).filter(|(state, _)| Weak::as_ptr(state) == Arc::as_ptr(&result.state));
            let mut names = BTreeMap::new();
            for name in numbered.into_iter().flat_map(|numbered| numbered.names()) {
                // An undo can take a kept direction away again.
                let known = before.and_then(|(_, names)| names.get(name)).copied().filter(|was| !was || kept.contains(name));
                let is_kept = known.unwrap_or_else(|| {
                    *now.entry(name).or_insert_with(|| {
                        let axes = self.piece_axis(name);
                        found.extend(axes.iter().flatten().cloned());
                        axes.is_some()
                    })
                });
                names.insert(name.to_string(), is_kept);
            }
            asked.insert(f.id, (Arc::downgrade(&result.state), names));
        }
        self.piece_axes_asked = asked;
        found
    }

    /// The numbers still to keep for the edges of each Fillet and Chamfer that was built (#45115).
    pub(crate) fn edge_numbers_to_keep(&self) -> Vec<(u64, Vec<solidcraft_doc::EdgeNumbers>)> {
        let mut found = Vec::new();
        for f in self.doc.features.iter().filter(|f| solidcraft_doc::may_number_edges(f)) {
            if self.model.result(f.id).is_none_or(|r| r.error.is_some() || r.skipped || r.stale || r.is_unkept()) {
                continue;
            }
            found.extend(solidcraft_doc::edge_numbers_to_keep(&self.doc, &self.model.state_before(f.id), f).map(|numbers| (f.id, numbers)));
        }
        found
    }

    /// How the faces named `pieces` are counted, for each feature that may have numbered them and does
    /// not keep it yet. `None` when there are no such faces or no direction to read from them.
    fn piece_axis(&self, pieces: &str) -> Option<Vec<(u64, PieceAxis)>> {
        // The first feature with such faces numbered them; the ones after it carry the names on.
        // None before the one that made the face has any. A saved model can leave results out: a
        // feature whose result is missing may be the one, and an entry it has no use for is not read.
        let maker = solidcraft_doc::persistent_name::made_by(pieces);
        let mut may_have = Vec::new();
        for f in self.doc.features.iter().skip_while(|f| Some(f.id) != maker) {
            if !f.kernel_piece_order {
                may_have.push(f);
            }
            let Some(result) = self.model.result(f.id).filter(|r| !r.is_unkept()) else { continue };
            let mut numbered = result.state.bodies.iter().filter(|body| solidcraft_doc::has_numbered_pieces(body, pieces)).peekable();
            if numbered.peek().is_none() {
                may_have.clear();
                continue;
            }
            may_have.retain(|f| !f.piece_axes.iter().any(|kept| kept.pieces == pieces));
            if may_have.is_empty() {
                return Some(Vec::new());
            }
            // Pieces of one name on several bodies share the entry: only when it is true of each.
            let mut counted = numbered.map(|body| solidcraft_doc::counted_along(body, pieces));
            let axis = counted.next()??;
            return counted.all(|other| other.as_ref() == Some(&axis)).then(|| may_have.iter().map(|f| (f.id, axis.clone())).collect());
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pick on a piece cut again, `F2:top#[F9:side:l1]#2`, made after the marker: that `F2:top` is
    /// kept for an earlier pick does not tell how the pieces of the later cut are counted.
    #[test]
    fn a_direction_kept_from_before_a_cut_does_not_stand_for_the_pieces_after_it() {
        let on = |name: &str| solidcraft_doc::FeatureKind::ConstructionPlane {
            plane: solidcraft_doc::PlaneRef::Face {
                plane: cad_values::Plane::XY,
                at: cad_values::Vec3::ZERO,
                name: Some(name.into()),
                anchor: None,
                centred: true,
            },
        };
        let axis = |pieces: &str| PieceAxis { pieces: pieces.into(), along: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], faces: Vec::new() };
        let mut doc = Document::new("Rolled back");
        let first = doc.add_feature(on("F2:top#1"), None).unwrap();
        doc.add_feature(on("F2:top#[F9:side:l1]#2"), None).unwrap();
        assert!(rolled_back_pieces_uncounted(&doc, 1));
        doc.feature_mut(first).unwrap().piece_axes = vec![axis("F2:top")];
        assert!(rolled_back_pieces_uncounted(&doc, 1));
        doc.feature_mut(first).unwrap().piece_axes.push(axis("F2:top#[F9:side:l1]"));
        assert!(!rolled_back_pieces_uncounted(&doc, 1));
    }
}
