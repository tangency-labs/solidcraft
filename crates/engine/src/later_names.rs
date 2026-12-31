//! A cut that splits a body into more pieces than before names the new one after the body it came off:
//! `Bar (2)`. The features are built in their order, so a copy that a later feature made, `Bar (2)` too,
//! isn't there yet: the piece took its name, and with it the copy's material and the later steps on it
//! (#45233).
//!
//! A new piece is numbered past such names as the command that made it ends, before anything goes by
//! them, and the feature stores the number. The evaluation knows nothing of it, so a design saved
//! earlier opens with the names it has. Only a name that a body had before the command counts.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Weak};

use solidcraft_doc::{Feature, FeatureKind, FeatureResult, ModelBody};

use crate::{MadeBodies, Session, cmd};

/// A piece that has its own number can leave another one's name to be looked at: as many times as names
/// are looked at again.
const PASSES: usize = 4;

impl Session {
    /// The bodies each feature makes now, before a command changes them. Those read from the model as it is
    /// stay; the others are read: of a design just opened, or of a model that came from elsewhere
    /// ([`Session::accept_computed`]). Pinning takes them from here ([`Session::pin_body_names`]).
    pub(crate) fn note_made_bodies(&mut self) {
        if self.model.is_stale() {
            return;
        }
        let mut known = std::mem::take(&mut self.made_bodies);
        let mut made_bodies = MadeBodies::with_capacity(known.len());
        let last = self.model.state();
        // The bodies of the last state by feature, read once for all the steps that need it.
        let mut left: Option<HashMap<u64, Vec<&ModelBody>>> = None;
        for (at, f) in self.doc.features.iter().enumerate() {
            let Some(r) = self.built(at, f) else { continue };
            // The file left out this step's own state: what is left of its bodies is in the last one.
            let state = if r.is_unkept() { &last } else { &r.state };
            if let Some(entry) = known.remove(&f.id).filter(|(seen, ..)| Weak::as_ptr(seen) == Arc::as_ptr(state)) {
                made_bodies.insert(f.id, entry);
                continue;
            }
            let bodies: Vec<&ModelBody> = if r.is_unkept() {
                let left = left.get_or_insert_with(|| {
                    let mut by_feature: HashMap<u64, Vec<&ModelBody>> = HashMap::new();
                    for b in &last.bodies {
                        by_feature.entry(b.feature).or_default().push(b);
                    }
                    by_feature
                });
                left.remove(&f.id).unwrap_or_default()
            } else {
                state.bodies.iter().filter(|b| b.feature == f.id).collect()
            };
            let (kept, made): (Vec<&ModelBody>, Vec<_>) = bodies.into_iter().partition(|b| b.kept_removed);
            let names = |bodies: Vec<&ModelBody>| bodies.into_iter().map(|b| b.name.clone()).collect();
            made_bodies.insert(f.id, (Arc::downgrade(state), names(made), names(kept)));
        }
        if self.later_steps_wait() {
            made_bodies.extend(known);
        }
        self.made_bodies = made_bodies;
    }

    /// Whether the steps after a sketch wait for it to be finished: they are out of the model, and their
    /// bodies are the ones they had when it was opened.
    pub(crate) fn later_steps_wait(&self) -> bool {
        self.sketch_entry.is_some() || self.sketch_finish_pending
    }

    /// The result of `f`, the feature at `at`, where it was built.
    fn built(&self, at: usize, f: &Feature) -> Option<&FeatureResult> {
        let r = self.model.results.get(at).filter(|r| r.id == f.id).or_else(|| self.model.result(f.id));
        r.filter(|r| r.error.is_none() && !r.skipped && !r.stale && !matches!(f.kind, FeatureKind::FrameMember { .. }))
    }

    /// Give the pieces that the command split off a body names that no body of a later feature had before
    /// it. Called with the command's change evaluated and its names not yet stored; evaluates again only
    /// where a name clashed.
    pub(crate) fn number_pieces_past_later_bodies(&mut self) {
        // An edited feature is tried beside its old self, whose names are its own.
        if self.redefining.is_some() || self.model.is_stale() || self.deferred_dirty || self.live_drag {
            return;
        }
        for _ in 0..PASSES {
            let numbered = self.pieces_numbered_past_later_bodies();
            if numbered.is_empty() {
                return;
            }
            let doc = self.doc_mut();
            for new in numbered {
                if let Some(f) = doc.feature_mut(new.id) {
                    *f = new;
                }
            }
            self.refresh();
        }
    }

    /// The features whose new pieces took such a name, with other names stored for those pieces.
    fn pieces_numbered_past_later_bodies(&self) -> Vec<Feature> {
        let new: Vec<_> = self
            .doc
            .features
            .iter()
            .enumerate()
            .filter_map(|(at, f)| {
                let r = self.built(at, f).filter(|r| !r.is_unkept())?;
                let pieces = self.new_pieces(f, r);
                (!pieces.is_empty()).then_some((at, f, r, pieces))
            })
            .collect();
        if new.is_empty() {
            return Vec::new();
        }
        // The names bodies had before the command, with the place of the last feature that made one so called
        // and still stores the name.
        let mut had: HashMap<&str, usize> = HashMap::new();
        for (at, f) in self.doc.features.iter().enumerate() {
            let Some((_, made, kept)) = self.made_bodies.get(&f.id) else { continue };
            let stored: HashSet<&str> = f.stored_body_names().map(String::as_str).collect();
            had.extend(made.iter().chain(kept).map(String::as_str).filter(|name| stored.contains(name)).map(|name| (name, at)));
        }
        let clashes = |at: usize, name: &str| had.get(name).is_some_and(|later| *later > at);
        if !new.iter().any(|(at, _, _, pieces)| pieces.iter().any(|name| clashes(*at, name))) {
            return Vec::new();
        }
        // A body kept as it was saved hides the pieces of the rebuilt one by their names, so those before it
        // keep the ones they get (#44285).
        let kept_as_saved = cmd::kept_body::kept_as_saved(&self.doc).iter().filter_map(|k| self.doc.feature_index(k.base)).max();
        let shown = self.model.state();
        // Also the names of bodies that are gone and that the design keeps a material for.
        let recorded = self.doc.recorded_body_names();
        let reserved = self.doc.reserved_body_names.iter().map(String::as_str);
        let stored = self.doc.features.iter().flat_map(Feature::stored_body_names).map(String::as_str);
        let taken: HashSet<&str> = stored.chain(reserved).chain(had.keys().copied()).collect();
        // Two features that split bodies in one command choose different names.
        let mut given: BTreeSet<String> = BTreeSet::new();
        let mut out = Vec::new();
        for (at, f, r, pieces) in &new {
            if kept_as_saved.is_some_and(|base| *at < base) || !pieces.iter().any(|name| clashes(*at, name)) {
                continue;
            }
            let layout = r.state.pattern_body_layout(f.id);
            let mut made: Vec<String> = r.state.bodies.iter().filter(|b| b.feature == f.id && !b.kept_removed).map(|b| b.name.clone()).collect();
            // The copies of a joined pattern that touch leave their names waiting in their places.
            if f.pieces_touch(made.len(), layout) {
                continue;
            }
            // The new pieces keep their order: `Bar (2)`, `Bar (3)` become `Bar (3)`, `Bar (4)`.
            let others: HashSet<&str> =
                r.state.bodies.iter().chain(&shown.bodies).map(|b| b.name.as_str()).filter(|name| !pieces.contains(name)).collect();
            for name in made.iter_mut().filter(|name| pieces.contains(name.as_str())) {
                let free = |n: &str| !taken.contains(n) && !others.contains(n) && !recorded.contains(n) && !given.contains(n);
                if clashes(*at, name) || !free(name) {
                    let tries = taken.len() + others.len() + recorded.len() + given.len() + 1;
                    if let Some(next) = next_number(name, tries, free) {
                        *name = next;
                    }
                }
                given.insert(name.clone());
            }
            let mut named = (*f).clone();
            store_names(&mut named, &made, r);
            if named != **f {
                out.push(named);
            }
        }
        out
    }

    /// The names of the pieces that `f` split off a body and didn't before the command: neither made by
    /// it then, nor stored for it.
    fn new_pieces<'a>(&'a self, f: &'a Feature, r: &'a FeatureResult) -> HashSet<&'a str> {
        let before = self.made_bodies.get(&f.id);
        // The same bodies as before the command.
        if before.is_some_and(|(state, ..)| Weak::as_ptr(state) == Arc::as_ptr(&r.state)) {
            return HashSet::new();
        }
        let mut pieces: HashSet<&str> =
            r.state.bodies.iter().filter(|b| b.feature == f.id && b.split_from.is_some()).map(|b| b.name.as_str()).collect();
        if !pieces.is_empty() {
            let made = before.into_iter().flat_map(|(_, made, _)| made);
            for name in f.stored_body_names().chain(made) {
                pieces.remove(name.as_str());
            }
        }
        pieces
    }
}

/// Store `made`, the names of the bodies `f` makes with the result `r`, in their places. A name stored for a
/// body that `f` doesn't make now stays.
fn store_names(f: &mut Feature, made: &[String], r: &FeatureResult) {
    let (left_out, layout) = (r.state.pattern_left_out(f.id), r.state.pattern_body_layout(f.id));
    if layout.is_some() || f.pins_every_body_name() {
        f.pin_body_names(made, left_out, layout);
        return;
    }
    let slots = f.body_name_slots_left_out(made.len(), left_out);
    let len = slots.last().map_or(0, |last| last + 1).max(f.body_names.len());
    f.body_names.resize(len, String::new());
    for (slot, name) in slots.into_iter().zip(made) {
        if let Some(stored) = f.body_names.get_mut(slot) {
            stored.clone_from(name);
        }
    }
}

/// `name`, which ends in a number as a piece's does, with the first higher number that is `free`; it is
/// one of the next `tries`.
fn next_number(name: &str, tries: usize, free: impl Fn(&str) -> bool) -> Option<String> {
    let (body, number) = name.strip_suffix(')')?.rsplit_once(" (")?;
    let number: usize = number.parse().ok()?;
    (1..=tries).map(|k| format!("{body} ({})", number.saturating_add(k))).find(|name| free(name))
}
