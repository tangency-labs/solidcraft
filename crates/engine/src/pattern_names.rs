//! The names of a joined Pattern's pieces after any command that changes them: its skips, count or
//! spacing, a parameter, or the size of what it copies.
//!
//! [`Session::settle_pattern_names`] compares the pieces a command left with those before it and
//! lets each keep its name ([`solidcraft_doc::pattern_with_names_followed`]). Every command ends
//! there, so it doesn't matter which one made the change.

use std::collections::BTreeMap;
use std::sync::Arc;

use solidcraft_doc::{Document, ModelState, PatternPieces};

use crate::Session;

/// A joined Pattern as its names were last settled: the design and the model just before and just
/// after it, and its pieces once they were asked for. One that isn't built now (suppressed, or past
/// the marker) stays as it was.
#[derive(Clone)]
pub(crate) struct NotedPattern {
    doc: Arc<Document>,
    before: Arc<ModelState>,
    after: Arc<ModelState>,
    pieces: Option<Arc<PatternPieces>>,
}

pub(crate) type NotedPatterns = BTreeMap<u64, NotedPattern>;

impl NotedPattern {
    fn pieces(&self, id: u64) -> Option<Arc<PatternPieces>> {
        self.pieces.clone().or_else(|| solidcraft_doc::pattern_pieces(&self.doc, &self.before, &self.after, id).map(Arc::new))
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
        Some(NotedPattern { doc: doc.clone(), before: self.model.state_before(id), after: r.state.clone(), pieces: None })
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
            let Some(mut now) = self.built_pattern(id, &doc) else { continue };
            if let Some(noted) = self.noted_patterns.get(&id).filter(|noted| Arc::ptr_eq(&noted.after, &now.after)) {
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
        if self.model.result(id).is_none_or(|r| Arc::ptr_eq(&r.state, &noted.after)) {
            return false;
        }
        let Some(mut now) = self.built_pattern(id, &self.built_design()) else { return false };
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
        let Some(named) = named else { return false };
        let Some(f) = self.doc_mut().feature_mut(id) else { return false };
        *f = named;
        true
    }

    /// After a command: let the pieces of every joined Pattern it changed keep their names, and with
    /// them the later steps on them.
    pub(crate) fn settle_pattern_names(&mut self) {
        if self.noted_patterns.is_empty() || !self.patterns_are_built() {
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
}
