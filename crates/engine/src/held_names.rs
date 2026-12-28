//! Names of bodies that are not in the model now: a feature that is suppressed, fails or is past the
//! history marker keeps the names it gives its bodies, and later features, materials and looks go by them.
//! A new body numbered by the program takes none of them (#41595, #41596): when the feature is back, two
//! bodies would want the name, and the new one would get what was done to the other.
//!
//! The names are changed as the command that made the bodies ends, before anything goes by them. The
//! evaluation knows nothing of it, so a design saved earlier builds the bodies it was saved with.

use std::collections::BTreeSet;

use solidcraft_doc::{Feature, FeatureKind, FeatureResult};

use crate::{MadeBodies, Session, made_in};

/// A body made anew can be the source of another one made anew, whose name follows: as many times as
/// names are looked at again.
const PASSES: usize = 8;

impl Session {
    /// The names features keep for bodies that are not built now.
    pub(crate) fn held_body_names(&self) -> BTreeSet<String> {
        let marker = self.doc.marker.unwrap_or(usize::MAX);
        let unbuilt = |(at, f): &(usize, &Feature)| f.suppressed || *at >= marker || self.result_at(*at, f).is_some_and(|r| r.error.is_some());
        self.doc.features.iter().enumerate().filter(unbuilt).flat_map(|(_, f)| stored_names(f)).cloned().collect()
    }

    fn result_at(&self, at: usize, f: &Feature) -> Option<&FeatureResult> {
        self.model.results.get(at).filter(|r| r.id == f.id).or_else(|| self.model.result(f.id))
    }

    /// Number the bodies just made past the names held for others ([`Self::held_body_names`]), and store
    /// their names. `made` is the feature just added, if one was; else each feature's bodies without a
    /// stored name are the new ones (a raised count, a cut that now splits a body). A name the user
    /// asked for stays, and so does one stored before.
    pub(crate) fn step_over_held_names(&mut self, made: Option<u64>) {
        // An edited feature is built beside its old self, whose names are its own.
        if self.redefining.is_some() || self.model.is_stale() {
            return;
        }
        let mut changed = false;
        for _ in 0..PASSES {
            let held = self.held_body_names();
            if held.is_empty() {
                break;
            }
            // What was read here is not read again as the names are pinned.
            let mut known = std::mem::take(&mut self.made_bodies);
            // The names given in this pass: two features that grow together choose different ones.
            let mut given = BTreeSet::new();
            let features = self.doc.features.iter().enumerate().filter(|(_, f)| made.is_none_or(|id| f.id == id));
            let renumbered: Vec<Feature> =
                features.filter_map(|(at, f)| self.renumbered(f, self.result_at(at, f)?, &mut known, &held, &mut given, made.is_some())).collect();
            self.made_bodies = known;
            if renumbered.is_empty() {
                break;
            }
            changed = true;
            let doc = self.doc_mut();
            for new in renumbered {
                if let Some(f) = doc.feature_mut(new.id) {
                    *f = new;
                }
            }
            self.refresh();
        }
        // A joined pattern's pieces are followed by their names of now ([`Session::settle_pattern_names`]).
        if changed && made.is_none() {
            self.note_pattern_pieces();
        }
    }

    /// `f` with other names stored for its new bodies, where one of them has a name in `held`; `None`
    /// where none has. `just_made`: all its bodies are new. The names of its bodies are taken from `known`
    /// ([`Session::made_bodies`]) while it was read from the same state. None of `given` is chosen; the
    /// names chosen are added to it.
    fn renumbered(
        &self,
        f: &Feature,
        r: &FeatureResult,
        known: &mut MadeBodies,
        held: &BTreeSet<String>,
        given: &mut BTreeSet<String>,
        just_made: bool,
    ) -> Option<Feature> {
        // Frame Members keep their names by line. An import's bodies are put in their components by name
        // as they are read, and are numbered there.
        if r.skipped
            || r.error.is_some()
            || matches!(f.kind, FeatureKind::FrameMember { .. } | FeatureKind::Import { .. } | FeatureKind::MeshImport { .. })
        {
            return None;
        }
        let made = made_in(known.remove(&f.id), f.id, &r.state);
        let (_, bodies, kept) = known.entry(f.id).or_insert(made);
        // The pieces a join split off its targets are not among the bodies it made.
        let pieces = r.state.split_off(f.id);
        if !bodies.iter().chain(kept.iter()).chain(pieces).any(|name| held.contains(name)) {
            return None;
        }
        let (mut bodies, mut kept, mut pieces) = (bodies.clone(), kept.clone(), pieces.to_vec());
        let (left_out, layout) = (r.state.pattern_left_out(f.id), r.state.pattern_body_layout(f.id));
        // The copies of a joined pattern that touch leave their names waiting in their places.
        if f.pieces_touch(bodies.len(), layout) {
            return None;
        }
        let slots = f.body_name_slots_left_out(bodies.len(), left_out);
        let empty = |stored: &[String], at: usize| stored.get(at).is_none_or(|name| name.trim().is_empty());
        let asked = |name: &String| f.requested_body_names.contains(name) || f.requested_kept_names.contains(name);
        let new_body = |k: usize, name: &String| {
            let unnamed = matches!(f.kind, FeatureKind::Pattern { .. }) || slots.get(k).is_some_and(|slot| empty(&f.body_names, *slot));
            !asked(name) && (just_made || unnamed && !f.body_names.contains(name))
        };
        let mut new: Vec<&mut String> = bodies.iter_mut().enumerate().filter(|(k, name)| new_body(*k, name)).map(|(_, name)| name).collect();
        let bodies_new = new.len();
        new.extend(kept.iter_mut().enumerate().filter(|(k, name)| !asked(name) && (just_made || empty(&f.kept_names, *k))).map(|(_, name)| name));
        let kept_new = new.len();
        // In a design of an older build the pieces have no name stored until it has settled which is which.
        let new_piece = |k: usize| just_made || !self.doc.pieces_named_before && empty(&f.split_names, k);
        new.extend(pieces.iter_mut().enumerate().filter(|(k, _)| new_piece(*k)).map(|(_, name)| name));
        if !new.iter().any(|name| held.contains(name.as_str())) {
            return None;
        }
        let mine: BTreeSet<String> = new.iter().map(|name| (**name).clone()).collect();
        let mut taken: BTreeSet<String> = held.union(&self.doc.reserved_body_names).chain(given.iter()).cloned().collect();
        taken.extend(self.doc.features.iter().filter(|g| g.id != f.id).flat_map(stored_names).cloned());
        let shown = self.model.state();
        taken.extend(r.state.bodies.iter().chain(&shown.bodies).map(|b| b.name.clone()).filter(|name| !mine.contains(name)));
        // The new ones keep their order: `Peg (2)`, `Peg (3)` become `Peg (3)`, `Peg (4)`.
        let mut changed = [false; 3];
        for (k, name) in new.into_iter().enumerate() {
            let free = next_free(name, &taken);
            if free != *name {
                changed[usize::from(k >= bodies_new) + usize::from(k >= kept_new)] = true;
                *name = free.clone();
                given.insert(free.clone());
            }
            taken.insert(free);
        }
        let mut out = f.clone();
        if changed[0] {
            out.pin_body_names(&bodies, left_out, layout);
        }
        if changed[1]
            && let Some(names) = out.kept_names_pinned(&kept)
        {
            out.kept_names = names;
        }
        if changed[2] {
            // A name stored for another piece stays, also while that piece waits for it.
            out.split_names.resize(pieces.len().max(f.split_names.len()), String::new());
            for (k, (stored, name)) in out.split_names.iter_mut().zip(pieces).enumerate() {
                if new_piece(k) {
                    *stored = name;
                }
            }
        }
        Some(out)
    }
}

/// Every name `f` stores for a body.
fn stored_names(f: &Feature) -> impl Iterator<Item = &String> {
    let lines = match &f.kind {
        FeatureKind::FrameMember { names, .. } => Some(names.values()),
        _ => None,
    };
    f.body_names.iter().chain(&f.kept_names).chain(&f.split_names).chain(lines.into_iter().flatten()).filter(|name| !name.trim().is_empty())
}

/// `name` where it is free, else the first free one after it: `Peg (3)` after `Peg (2)`, `Body4` after
/// `Body3`, `Lid (2)` after `Lid`.
fn next_free(name: &str, taken: &BTreeSet<String>) -> String {
    if !taken.contains(name) {
        return name.to_string();
    }
    let counted = name.strip_prefix("Body").filter(|_| solidcraft_doc::is_counted_body_name(name)).and_then(|n| n.parse::<usize>().ok());
    let numbered = || {
        let (base, n) = name.strip_suffix(')')?.rsplit_once(" (")?;
        Some((format!("{base} ("), ")", n.parse::<usize>().ok()?))
    };
    let (before, after, n) = match counted {
        Some(n) => ("Body".to_string(), "", n),
        None => numbered().unwrap_or_else(|| (format!("{name} ("), ")", 1)),
    };
    // Every name taken can rule out one number at most.
    (1..=taken.len() + 1)
        .map(|k| format!("{before}{}{after}", n.saturating_add(k)))
        .find(|name| !taken.contains(name))
        .unwrap_or_else(|| name.to_string())
}
