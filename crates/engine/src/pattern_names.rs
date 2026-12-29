//! The names of a joined Pattern's pieces after any command that changes them: its skips, count or
//! spacing, a parameter, or the size of what it copies.
//!
//! [`Session::settle_pattern_names`] compares the pieces a command left with those before it and
//! lets each keep its name ([`solidcraft_doc::pattern_with_names_followed`]). Every command ends
//! there, so it doesn't matter which one made the change.
//!
//! The copies' own numbers, which name their faces and edges, are kept there too
//! ([`Session::keep_copy_places`]).

use std::collections::BTreeMap;
use std::sync::Arc;

use solidcraft_doc::{Document, Model, ModelState, PatternPieces};

use crate::Session;

/// A joined Pattern as its names were last settled: the design and the model just before and just
/// after it, and its pieces once they were asked for. A Pattern opened suppressed or past
/// the marker has only its saved pieces, without the old model.
#[derive(Clone)]
pub(crate) struct NotedPattern {
    doc: Arc<Document>,
    states: Option<(Arc<ModelState>, Arc<ModelState>)>,
    pieces: Option<Arc<PatternPieces>>,
}

pub(crate) type NotedPatterns = BTreeMap<u64, NotedPattern>;

impl NotedPattern {
    fn pieces(&self, id: u64) -> Option<Arc<PatternPieces>> {
        self.pieces.clone().or_else(|| {
            let (before, after) = self.states.as_ref()?;
            solidcraft_doc::pattern_pieces(&self.doc, before, after, id).map(Arc::new)
        })
    }

    fn same_build(&self, other: &Self) -> bool {
        matches!((&self.states, &other.states), (Some((_, a)), Some((_, b))) if Arc::ptr_eq(a, b))
    }
}

impl Session {
    /// Whether the model is that of the design, with no edit or drag frame waiting.
    fn patterns_are_built(&self) -> bool {
        !self.model.is_stale() && !self.deferred_dirty && !self.sketch_finish_pending && !self.live_drag
    }

    /// The design the model is built from: the one a drag's frames hold, while they do.
    fn built_design(&self) -> Arc<Document> {
        self.held_design().unwrap_or_else(|| self.doc.clone())
    }

    /// Pattern `id` as it is built now, of `doc` ([`Session::built_design`]).
    fn built_pattern(&self, id: u64, doc: &Arc<Document>) -> Option<NotedPattern> {
        let r = self.model.result(id).filter(|r| r.error.is_none() && !r.skipped && !r.stale && !r.is_unkept())?;
        Some(NotedPattern { doc: doc.clone(), states: Some((self.model.state_before(id), r.state.clone())), pieces: None })
    }

    /// Note each joined Pattern as it is now, before a command changes it.
    pub(crate) fn note_pattern_pieces(&mut self) {
        if !self.patterns_are_built() {
            return;
        }
        let ids: Vec<u64> = self.doc.features.iter().filter(|f| solidcraft_doc::names_follow_copies(f)).map(|f| f.id).collect();
        self.noted_patterns.retain(|id, _| ids.contains(id));
        if ids.is_empty() {
            return;
        }
        let doc = self.built_design();
        for id in ids {
            let Some(mut now) = self.built_pattern(id, &doc) else {
                if let Some(pieces) = self.doc.feature(id).and_then(|f| f.inactive_pattern_pieces.clone()) {
                    self.noted_patterns.entry(id).or_insert_with(|| NotedPattern { doc: self.doc.clone(), states: None, pieces: Some(pieces) });
                }
                continue;
            };
            if let Some(noted) = self.noted_patterns.get(&id).filter(|noted| noted.same_build(&now)) {
                now.pieces.clone_from(&noted.pieces);
            }
            self.noted_patterns.insert(id, now);
        }
    }

    /// Note the Patterns anew: the design was replaced together with its names.
    pub(crate) fn renote_patterns(&mut self) {
        self.noted_patterns.clear();
        self.note_pattern_pieces();
    }

    pub(crate) fn forget_noted_pattern(&mut self, id: u64) {
        self.noted_patterns.remove(&id);
    }

    /// Take what `of`, the session this is a trial of, noted.
    pub(crate) fn take_noted_patterns(&mut self, of: &Session) {
        self.noted_patterns.clone_from(&of.noted_patterns);
    }

    /// Let the pieces of Pattern `id` keep the names they had when it was noted. Whether any name
    /// changed: the design must be evaluated then.
    pub(crate) fn follow_pattern_names(&mut self, id: u64) -> bool {
        let Some(noted) = self.noted_patterns.get(&id) else { return false };
        let Some(mut now) = self.built_pattern(id, &self.built_design()) else {
            // The names alone don't say which copies were joined when they were pinned. Keep
            // that layout across save, reopen and undo, without running the hidden steps.
            if self.model.result(id).is_some_and(|r| r.skipped)
                && let Some(f) = self.doc.feature(id)
                && f.inactive_pattern_pieces.is_none()
                && solidcraft_doc::names_follow_copies(f)
                && let Some(pieces) = noted.pieces(id)
                && let Some(f) = self.doc_mut().feature_mut(id)
            {
                f.inactive_pattern_pieces = Some(pieces);
            }
            return false;
        };
        if now.same_build(noted) {
            return false;
        }
        let (Some(old), Some(f)) = (noted.doc.feature(id), self.doc.feature(id)) else { return false };
        // Names given with the edit stay as they were given.
        let given = old.requested_body_names != f.requested_body_names;
        let named = match (noted.pieces(id), now.pieces(id)) {
            (Some(was), Some(pieces)) if !given => {
                let named = solidcraft_doc::pattern_with_names_followed(&self.doc, id, old, &was, &pieces);
                now.pieces = Some(pieces);
                named
            }
            _ => None,
        };
        self.noted_patterns.insert(id, now);
        if named.is_none() && f.inactive_pattern_pieces.is_none() {
            return false;
        }
        let Some(f) = self.doc_mut().feature_mut(id) else { return false };
        let changed = named.is_some();
        if let Some(named) = named {
            *f = named;
        }
        f.inactive_pattern_pieces = None;
        changed
    }

    /// After a command: let the pieces of every joined Pattern it changed keep their names, and with
    /// them the later steps on them.
    pub(crate) fn settle_pattern_names(&mut self) {
        if !self.patterns_are_built() {
            return;
        }
        self.keep_copy_places();
        // A saved layout can outlive its note, for example when a feature is
        // replaced. Discard it on settlement only. Opening just reads the notes.
        let stale: Vec<_> = self
            .doc
            .features
            .iter()
            .filter(|f| {
                f.inactive_pattern_pieces.is_some() && (!solidcraft_doc::names_follow_copies(f) || self.built_pattern(f.id, &self.doc).is_some())
            })
            .map(|f| f.id)
            .collect();
        for id in stale {
            if let Some(f) = self.doc_mut().feature_mut(id) {
                f.inactive_pattern_pieces = None;
            }
        }
        if self.noted_patterns.is_empty() {
            return;
        }
        // In timeline order: a Pattern can copy a piece of an earlier one.
        let ids: Vec<u64> = self.doc.features.iter().map(|f| f.id).filter(|id| self.noted_patterns.contains_key(id)).collect();
        for id in ids {
            if self.follow_pattern_names(id) {
                self.refresh();
            }
        }
        self.note_pattern_pieces();
    }

    /// Store where each Pattern and Mirror of features lays out its copies now, so that every copy
    /// keeps its number, and with it the names of its faces and edges, when a count changes later
    /// (#39109, `Feature::copy_places`).
    pub(crate) fn keep_copy_places(&mut self) {
        let places = places_to_keep(&self.doc, &self.model);
        if !places.is_empty() {
            let keep = self.model.pinned_prefix(&self.doc, &[]);
            self.forget_document_caches();
            store_places(&mut self.doc, &mut self.model, places, keep);
        }
    }
}

/// The grids each Pattern and Mirror of features has to keep now, by its id.
type CopyPlaces = Vec<(u64, Vec<Vec<solidcraft_doc::CopyLevel>>)>;

/// The places [`Session::keep_copy_places`] has to store: none while the model isn't that of
/// `doc`, or only shows it.
pub(crate) fn places_to_keep(doc: &Document, model: &Model) -> CopyPlaces {
    if model.is_stale() || model.has_unkept() || model.is_shown_only() {
        return Vec::new();
    }
    solidcraft_doc::copy_places_to_keep(doc, model)
}

/// Store `places` in `doc`. The copies have these numbers already, so no fingerprint changes and
/// nothing is evaluated.
pub(crate) fn store_places(doc: &mut Arc<Document>, model: &mut Model, places: CopyPlaces, keep: usize) {
    let changed = Arc::make_mut(doc);
    for (id, places) in places {
        if let Some(f) = changed.feature_mut(id) {
            f.copy_places = places;
        }
    }
    model.refingerprint_shared(doc, keep);
}
