//! Which way the numbered pieces of a face are counted, kept once a feature refers to one (#38805):
//! the numbers then stay when a dimension changes ([`solidcraft_doc::PieceAxis`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Weak};

use solidcraft_doc::{ModelState, PieceAxis};

use crate::Session;

/// Per feature, the names it refers to for which no direction was found, with the state it was
/// evaluated to: while that state stands, looking again finds nothing either.
pub(crate) type PieceAxesMissed = BTreeMap<u64, (Weak<ModelState>, Vec<String>)>;

impl Session {
    /// The directions still to keep, each with the feature that numbered the pieces: those of the
    /// pieces a feature refers to and no feature keeps yet, read from the numbers they have now.
    /// What was not found is looked up again only once something before the feature changed: a lost
    /// reference would otherwise search the whole timeline on every command.
    pub(crate) fn piece_axes_to_keep(&mut self) -> Vec<(u64, PieceAxis)> {
        let doc = &self.doc;
        let mut found: Vec<(u64, PieceAxis)> = Vec::new();
        let mut missed = PieceAxesMissed::new();
        let mut missed_now: BTreeSet<&str> = BTreeSet::new();
        for f in &doc.features {
            let names = solidcraft_doc::numbered_pieces_of(f);
            if names.is_empty() {
                continue;
            }
            let Some(result) = self.model.result(f.id) else { continue };
            let before = self
                .piece_axes_missed
                .get(&f.id)
                .filter(|(state, _)| Weak::as_ptr(state) == Arc::as_ptr(&result.state))
                .map_or(&[][..], |(_, names)| names);
            for name in names {
                let kept = doc.features.iter().flat_map(|f| &f.piece_axes).chain(found.iter().map(|(_, axis)| axis));
                if kept.into_iter().any(|axis| axis.pieces == name) {
                    continue;
                }
                if !missed_now.contains(name) && !before.iter().any(|b| b == name) {
                    let axes = self.piece_axis(name);
                    if !axes.is_empty() {
                        found.extend(axes);
                        continue;
                    }
                    missed_now.insert(name);
                }
                missed.entry(f.id).or_insert_with(|| (Arc::downgrade(&result.state), Vec::new())).1.push(name.to_string());
            }
        }
        self.piece_axes_missed = missed;
        found
    }

    /// How the faces named `pieces` are counted, for each feature that may have numbered them.
    fn piece_axis(&self, pieces: &str) -> Vec<(u64, PieceAxis)> {
        // The first feature with such faces numbered them; the ones after it carry the names on.
        // None before the one that made the face has any. A saved model can leave results out: a
        // feature whose result is missing may be the one, and an entry it has no use for is not read.
        let maker = solidcraft_doc::persistent_name::made_by(pieces);
        let mut may_have = Vec::new();
        for f in self.doc.features.iter().skip_while(|f| Some(f.id) != maker) {
            if !f.kernel_piece_order {
                may_have.push(f.id);
            }
            let Some(result) = self.model.result(f.id).filter(|r| !r.is_unkept()) else { continue };
            let mut counted = result
                .state
                .bodies
                .iter()
                .filter(|body| solidcraft_doc::has_numbered_pieces(body, pieces))
                .map(|body| solidcraft_doc::counted_along(body, pieces));
            if let Some(first) = counted.next() {
                // Pieces of one name on several bodies share the entry: only when it is true of each.
                let axis = first.filter(|first| counted.all(|other| other.as_ref() == Some(first)));
                return axis.map_or_else(Vec::new, |axis| may_have.into_iter().map(|id| (id, axis.clone())).collect());
            }
            may_have.clear();
        }
        Vec::new()
    }
}
