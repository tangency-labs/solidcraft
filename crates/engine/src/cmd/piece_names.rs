//! The names of the pieces a join split a body into, in a design an older build saved (#37253).
//!
//! A join keeps pieces that touch only along a line or at a point apart as bodies of their own: one
//! keeps the body's name, the others get `Wheel (1)` and so on. Older builds could give the name to
//! another piece than this one does, and a later step on `Wheel` would then land on another piece.
//! As such a design opens, its pieces are compared with the bodies saved after the same step. Where
//! each saved body is one of the pieces, the join stores which piece keeps the name, as one made now
//! does ([`solidcraft_doc::Feature::name_kept_by`]): it holds from then on, whatever is undone or
//! edited. Where that cannot be told, the join stores the names as this build gives them, so no later
//! edit moves them, and the later steps to check are named. A join that made nothing as the design
//! opened (suppressed, or after the history marker) does the same once it is brought back
//! ([`brought_back`]).
//!
//! 0.71.0 stores the names, but opened some of those designs without looking and saved them with the
//! names it gave the pieces itself (#38829). A step with no record there was never looked at, and its
//! saved bodies can't tell: the later steps to check are named for it too. Not where 0.71.0 made the
//! step itself, which it leaves without a record where it splits several bodies at once ([`never_asked`]).

use std::collections::BTreeSet;
use std::sync::Arc;

use solidcraft_doc::{Document, Feature, ModelState, SavedModel, SplitBody, Touching};
use solidcraft_geom::Vec3Geom;

use super::open_saved_model::difference;
use crate::Session;

/// Give the pieces the joins of `s`, just opened, split bodies into the names its saved model
/// `saved` has them under, or say which later steps to check. Nothing for a design this build
/// saved. The record is no unsaved change and no undo step. The faces of rounds get their names of
/// today after that ([`super::round_names`]).
pub(crate) fn settle(s: &mut Session, saved: Option<&SavedModel>) -> Vec<String> {
    super::mesh_parts::settle(s);
    super::cap_names::settle(s);
    settle_pieces(s, saved)
}

/// [`settle`] after the names of the caps have already been settled.
pub(super) fn settle_pieces(s: &mut Session, saved: Option<&SavedModel>) -> Vec<String> {
    let mut said = name_pieces(s, saved);
    said.extend(settle_unstitch(s, saved));
    super::round_names::settle(s, saved);
    said
}

/// The pieces' part of [`settle_pieces`].
fn name_pieces(s: &mut Session, saved: Option<&SavedModel>) -> Vec<String> {
    if !s.doc.pieces_named_before {
        return Vec::new();
    }
    let clean = !s.document_differs();
    let ids: Vec<u64> = s.doc.features.iter().map(|f| f.id).collect();
    let never_asked = never_asked(&s.doc);
    let splits = |s: &Session| ids.iter().any(|id| s.model.result(*id).is_some_and(|r| !r.state.split_off(*id).is_empty()));
    let (mut unsure, mut sure): (Vec<(u64, SplitBody)>, Vec<(u64, SplitBody)>) = Default::default();
    // The bodies that joins keep as one, as they were saved.
    let mut one: Vec<(u64, String)> = Vec::new();
    if splits(s) {
        // Also of a model saved while its checks ran: a piece takes a name only where its shape is the
        // saved one, which a check that ended later doesn't change.
        let states = saved.and_then(|m| m.states_after().ok()).unwrap_or_default();
        let mut fresh = false;
        for (at, id) in ids.iter().enumerate() {
            // One that has a record was made or settled by a build that stores it: what was done to its
            // body before is as that build showed it.
            let stored = s.doc.feature(*id).is_some_and(|f| f.name_kept_by.is_some());
            if stored && unsure.is_empty() {
                continue;
            }
            let Some(after) = state_after(s, *id).filter(|state| !state.split_off(*id).is_empty()) else { continue };
            let mut bodies = after.bodies_split_by_join(*id);
            if !fresh && (bodies.is_empty() || !after.has_face_history()) {
                // Results taken from a saved model don't say what their faces came from, and what was made
                // from them may have its pieces in another order.
                fresh = true;
                evaluate_afresh(s);
                bodies = state_after(s, *id).map(|state| state.bodies_split_by_join(*id)).unwrap_or_default();
            }
            for split in bodies {
                let body = whole(&split).to_string();
                if !stored && (never_asked.contains(id) || !name_as_saved(s, *id, &split, states.get(at).and_then(Option::as_deref))) {
                    unsure.push((*id, split));
                } else {
                    // Its pieces are as they were saved here, so what was done to it before is too. Not
                    // by a step nobody looked at: this one may have been made after it.
                    let (told, rest) = unsure.into_iter().partition(|(id, earlier)| whole(earlier) == body && !never_asked.contains(id));
                    unsure = rest;
                    sure.extend(told);
                }
            }
        }
        // Those no later step has the pieces of under their names: saved as one body, perhaps.
        let bodies: BTreeSet<String> = unsure.iter().map(|(_, split)| whole(split).to_string()).collect();
        for body in bodies {
            let steps: Vec<u64> = unsure.iter().filter(|(_, split)| whole(split) == body).map(|(id, _)| *id).collect();
            let saved_after = |id: u64| ids.iter().position(|i| *i == id).and_then(|at| states.get(at)).and_then(Option::as_deref);
            if one_body_as_saved(s, &steps, &body, &saved_after) {
                unsure.retain(|(_, split)| whole(split) != body);
                one.extend(steps.into_iter().map(|id| (id, body.clone())));
            }
        }
    }
    // The pieces that cannot be told, or only by a later step, keep the names they are shown with, right
    // or to be checked. With nothing stored, a change of a count alone could give the name to another piece.
    for (id, split) in unsure.iter().chain(&sure) {
        keep_as_named(s, *id, split);
    }
    let doc = s.doc_mut();
    (doc.pieces_named_before, doc.pieces_never_asked) = (false, false);
    // The pieces' names are settled, and stored with them: the next command would store them as a change
    // of its own.
    s.pin_body_names();
    if clean {
        s.saved = s.doc.clone();
        s.forget_dirty_answer();
    }
    // A design whose bodies are all as they were saved has every step where it was.
    let shown = s.model.state();
    let same = |m: &SavedModel| {
        m.final_state()
            .is_ok_and(|was| was.bodies.len() == shown.bodies.len() && was.bodies.iter().all(|b| difference(b, shown.body(&b.name)).is_none()))
    };
    let kept_one = said_one(s, &one);
    if !unsure.is_empty() && saved.is_some_and(same) {
        // So the pieces have the names they were saved with too, which says nothing of the steps
        // nobody looked at.
        unsure.retain(|(id, _)| never_asked.contains(id));
    }
    if unsure.is_empty() {
        return kept_one;
    }
    // One line for each body, however many steps split it.
    let bodies: BTreeSet<&str> = unsure.iter().map(|(_, split)| whole(split)).collect();
    let checks = bodies.iter().filter_map(|body| {
        to_check(s, &unsure.iter().filter(|(_, split)| whole(split) == *body).collect::<Vec<_>>(), "The version of SolidCraft that saved this design")
    });
    kept_one.into_iter().chain(checks).collect()
}

/// The steps of `doc`, saved by 0.71.0 or a build beside it, that have no record of their pieces' names
/// because nobody looked at them. Every join, pattern and mirror those builds made has a record, an
/// empty one where it split nothing, but for one that split several bodies at once. Ids only go up, so
/// a step made after one with a record is theirs.
fn never_asked(doc: &Document) -> BTreeSet<u64> {
    if !doc.pieces_never_asked {
        return BTreeSet::new();
    }
    let joins = || doc.features.iter().filter(|f| solidcraft_doc::records_kept_piece(f) && !solidcraft_doc::names_pieces_by_size(f));
    let first = joins().filter(|f| f.name_kept_by.is_some()).map(|f| f.id).min().unwrap_or(u64::MAX);
    joins().filter(|f| f.name_kept_by.is_none() && f.id < first).map(|f| f.id).collect()
}

/// Whether an older build saved `doc` with a step on a face of a round, with a join that may split
/// a body into pieces and stores no name for them, or with an Unstitch whose pieces were ordered
/// by kernel face order, which [`settle`] has not looked at yet.
pub(crate) fn unsettled(doc: &Document) -> bool {
    doc.pieces_named_before && doc.features.iter().any(|f| !f.suppressed && nameless(f))
        || doc.has_active_unsettled_unstitch()
        || super::round_names::unsettled(doc)
}

/// Drop the faces an Unstitch of `doc`, a design just opened, keeps for its pieces
/// (`Feature::pieces_by_face`, #46046) where they don't give the pieces the names the design was saved
/// with: an older version counts the pieces, and its later steps are on those it counted. The same where
/// that can't be seen, as the Unstitch is suppressed, after the history marker or failed. `model`: the
/// design evaluated by this build. Whether any was dropped; the design is then evaluated again.
pub(crate) fn drop_unfit_pieces(doc: &mut std::sync::Arc<Document>, model: &solidcraft_doc::Model) -> bool {
    let fits = |f: &Feature| {
        model.result(f.id).is_some_and(|r| r.error.is_none() && !r.skipped && !f.suppressed && solidcraft_doc::fits_stored_names(&r.state, f))
    };
    let unfit: Vec<u64> = doc.features.iter().filter(|f| !f.pieces_by_face.is_empty() && !fits(f)).map(|f| f.id).collect();
    if unfit.is_empty() {
        return false;
    }
    let doc = std::sync::Arc::make_mut(doc);
    for id in unfit {
        if let Some(f) = doc.feature_mut(id) {
            f.pieces_by_face.clear();
        }
    }
    true
}

/// Whether `f` is an Unstitch without explicit face picks.
fn is_open_unstitch(f: &Feature) -> bool {
    matches!(&f.kind, solidcraft_doc::FeatureKind::Unstitch { faces, .. } if faces.is_empty())
}

/// Whether feature `f` at index `at` in `doc` is active (unsuppressed and before any history marker).
fn feature_active(doc: &Document, at: usize, f: &Feature) -> bool {
    !f.suppressed && doc.marker.is_none_or(|m| at < m)
}

/// Remove every settled (active) or deleted Unstitch ID from `doc.unstitch_names_unsettled`,
/// keeping only IDs of open Unstitches that are currently suppressed or behind the history marker.
pub(super) fn clear_active_unsettled_unstitches(doc: &mut Document) {
    let deferred: BTreeSet<u64> =
        doc.features.iter().enumerate().filter(|(at, f)| !feature_active(doc, *at, f) && is_open_unstitch(f)).map(|(_, f)| f.id).collect();
    doc.unstitch_names_unsettled.retain(|id| deferred.contains(id));
}

/// Whether `f` is a join that may split a body into pieces and stores no name for them.
fn nameless(f: &solidcraft_doc::Feature) -> bool {
    f.name_kept_by.is_none() && solidcraft_doc::records_kept_piece(f) && !solidcraft_doc::names_pieces_by_size(f)
}

/// Whether the settled `doc` has a join without a record, suppressed or not, that a command may have
/// split a body for the first time ([`evaluate_first_splits`]).
pub(crate) fn may_split_first(doc: &Document) -> bool {
    !doc.pieces_named_before && doc.features.iter().any(nameless)
}

/// A result says which piece has the name of the body a join split ([`ModelState::name_kept_by`])
/// where that and all it was built on were evaluated with the history of their faces. Where a join without a record splits a body
/// that it did not split in `was`, the state before the command, and its result doesn't say it, the
/// design is evaluated here, once, for the names to be stored.
pub(crate) fn evaluate_first_splits(s: &mut Session, was: &ModelState) {
    let untold = |f: &solidcraft_doc::Feature| {
        !f.suppressed
            && nameless(f)
            && was.split_off(f.id).is_empty()
            && state_after(s, f.id).is_some_and(|after| !after.split_off(f.id).is_empty() && after.name_kept_by(f.id).is_none_or(<[_]>::is_empty))
    };
    if !s.doc.pieces_named_before && s.doc.features.iter().any(untold) {
        evaluate_afresh(s);
    }
}

/// Evaluate the design with no result taken from a saved model. Cancelled part way, it keeps the
/// model it has, which is whole, and returns `false`.
pub(super) fn evaluate_afresh(s: &mut Session) -> bool {
    let mut model = solidcraft_doc::Model::new();
    model.set_validation(s.validation());
    // A linked file that can't be read now keeps the shape it has.
    model.take_last_imports(&s.model);
    model.evaluate_shared(&s.doc);
    if solidcraft_doc::progress::cancelled() {
        return false;
    }
    s.model = model;
    s.refresh();
    true
}

/// The record that keeps the names the pieces of join `f` of `doc` have in `after`, the state just
/// after it, for one that has none though the design is settled. `None` when there is nothing to store.
pub(crate) fn first_record(doc: &Document, f: &solidcraft_doc::Feature, after: &ModelState) -> Option<Vec<(u64, String)>> {
    if doc.pieces_named_before || !nameless(f) || after.split_off(f.id).is_empty() {
        return None;
    }
    after.name_kept_by(f.id).filter(|record| !record.is_empty()).map(<[_]>::to_vec)
}

/// What to say of the joins without a record — and older Unstitches deferred by suppression or the
/// history marker — that a command brought back: they were suppressed or after the history marker
/// in `was`, the design before it, and produce pieces now. An older version may have named the
/// pieces otherwise, and nothing saved says how. Asked before the names are stored
/// ([`Session::pin_body_names`]), so it is said once.
pub(crate) fn brought_back(s: &mut Session, was: &Document) -> Vec<String> {
    let was_off =
        |id: u64| was.features.iter().position(|f| f.id == id).is_some_and(|at| was.features[at].suppressed || was.marker.is_some_and(|m| at >= m));
    let mut notes = Vec::new();
    if !s.doc.pieces_named_before {
        let mut splits: Vec<(u64, SplitBody)> = Vec::new();
        for f in s.doc.features.iter().filter(|f| nameless(f) && was_off(f.id)) {
            let Some(after) = state_after(s, f.id).filter(|after| !after.split_off(f.id).is_empty()) else { continue };
            let named = |pieces: Vec<String>| SplitBody { source: 0, pieces: pieces.into_iter().map(|name| (name, None)).collect() };
            splits.extend(after.pieces_kept_apart(f.id).into_iter().map(|pieces| (f.id, named(pieces))));
        }
        let bodies: BTreeSet<&str> = splits.iter().map(|(_, split)| whole(split)).collect();
        let of = |body: &str| splits.iter().filter(|(_, split)| whole(split) == body).collect::<Vec<_>>();
        notes.extend(bodies.iter().filter_map(|body| to_check(s, &of(body), "An older version of SolidCraft")));
    }
    if !s.doc.unstitch_names_unsettled.is_empty() {
        let returned: Vec<u64> = s
            .doc
            .features
            .iter()
            .enumerate()
            .filter(|(at, f)| {
                feature_active(&s.doc, *at, f) && is_open_unstitch(f) && was_off(f.id) && s.doc.unstitch_names_unsettled.contains(&f.id)
            })
            .map(|(_, f)| f.id)
            .collect();
        for &id in &returned {
            if let Some(note) = unstitch_to_check(s, id, "An older version of SolidCraft") {
                notes.push(note);
            }
        }
        if !returned.is_empty() {
            let doc = s.doc_mut();
            doc.unstitch_names_unsettled.retain(|id| !returned.contains(id));
            clear_active_unsettled_unstitches(doc);
        }
    }
    notes
}

/// Add `notes` to the warnings of a command's reply.
pub(crate) fn warn(reply: &mut serde_json::Value, notes: Vec<String>) {
    let Some(out) = reply.as_object_mut().filter(|_| !notes.is_empty()) else { return };
    if let Some(warnings) = out.entry("warnings").or_insert_with(|| serde_json::json!([])).as_array_mut() {
        warnings.extend(notes.into_iter().map(Into::into));
    }
}

/// What every message about the steps to check says, for the window to find it in a reply.
pub const STEPS_TO_CHECK: &str = "may have named these pieces otherwise or kept them as one body, so check that";

/// The name of the body that was split, which its first piece has.
fn whole(split: &SplitBody) -> &str {
    split.pieces.first().map_or("", |(name, _)| name)
}

/// The state just after feature `id`, where it ran.
fn state_after(s: &Session, id: u64) -> Option<Arc<ModelState>> {
    s.model.result(id).filter(|r| !r.skipped && r.error.is_none()).map(|r| r.state.clone())
}

/// Have the pieces of `split`, a body feature `id` split, named as `was`, the saved state after it,
/// has them, storing the record that keeps the body's name on its piece. `false`, and nothing
/// stored, where the saved bodies don't say it.
fn name_as_saved(s: &mut Session, id: u64, split: &SplitBody, was: Option<&ModelState>) -> bool {
    let (Some(was), Some(now)) = (was, state_after(s, id)) else { return false };
    // For each name, the piece that has the shape saved under it: one, and another for each name.
    let mut order: Vec<usize> = Vec::new();
    for (at, (name, _)) in split.pieces.iter().enumerate() {
        let Some(body) = was.body(name) else { return false };
        let is = |k: &usize| split.pieces.get(*k).is_some_and(|(piece, _)| difference(body, now.body(piece)).is_none());
        // Nearly always the piece that has the name.
        let found = if is(&at) {
            at
        } else {
            let mut others = (0..split.pieces.len()).filter(|k| *k != at).filter(is);
            match (others.next(), others.next()) {
                (Some(k), None) => k,
                _ => return false,
            }
        };
        if order.contains(&found) {
            return false;
        }
        order.push(found);
    }
    // The record names the first piece alone. Where no name moved, storing it changes none now and
    // keeps them so when a size or a count changes.
    let as_named = order.iter().enumerate().all(|(at, k)| at == *k);
    let Some(face) = order.first().and_then(|k| split.pieces.get(*k)).and_then(|(_, face)| face.clone()) else { return as_named };
    let record = (split.source, face);
    if as_named {
        keep_as_named(s, id, split);
        return true;
    }
    let before = (s.doc.clone(), s.model.clone());
    let mut doc = (*s.doc).clone();
    let Some(f) = doc.feature_mut(id) else { return false };
    keep_record(f, record);
    s.set_doc(doc);
    s.refresh();
    let named = state_after(s, id).is_some_and(|now| split.pieces.iter().all(|(name, _)| difference_free(was, &now, name)));
    if !named {
        (s.doc, s.model) = before;
        s.refresh();
    }
    named
}

/// Have the features `steps`, which split `body` into pieces that only touch, keep it one body, where
/// the saved states after them (`saved_after`) have it so: SolidCraft 0.69.0 missed that some pieces
/// touch along a line or at a point, and left them in one body. They store it as `touching: one_body`,
/// which holds through later edits. `false`, and nothing stored, unless every body they split then is
/// as it was saved after each of them.
fn one_body_as_saved<'a>(s: &mut Session, steps: &[u64], body: &str, saved_after: &dyn Fn(u64) -> Option<&'a ModelState>) -> bool {
    let mut check: Vec<(u64, &ModelState, Vec<String>)> = Vec::new();
    for id in steps {
        let (Some(was), Some(now)) = (saved_after(*id), state_after(s, *id)) else { return false };
        let splits = now.bodies_split_by_join(*id);
        let mut pieces = splits.iter().filter(|split| whole(split) == body).flat_map(|split| split.pieces.iter().skip(1));
        if pieces.any(|(name, _)| was.body(name).is_some()) {
            return false;
        }
        check.push((*id, was, splits.iter().map(|split| whole(split).to_string()).collect()));
    }
    let before = (s.doc.clone(), s.model.clone());
    let mut doc = (*s.doc).clone();
    for f in doc.features.iter_mut().filter(|f| steps.contains(&f.id)) {
        f.touching = Touching::OneBody;
    }
    doc.joins_saved_as_one.extend(steps);
    s.set_doc(doc);
    s.refresh();
    let as_saved =
        check.iter().all(|(id, was, bodies)| state_after(s, *id).is_some_and(|now| bodies.iter().all(|name| difference_free(was, &now, name))));
    if !as_saved {
        (s.doc, s.model) = before;
        s.refresh();
    }
    as_saved
}

/// What the message says of a body kept as one, for the window to offer the separate bodies.
pub const KEPT_AS_ONE: &str = "stays one body, as it was saved";

/// What to say of the bodies the steps of `one` keep as one body: a line for each.
fn said_one(s: &Session, one: &[(u64, String)]) -> Vec<String> {
    let bodies: BTreeSet<&str> = one.iter().map(|(_, body)| body.as_str()).collect();
    let line = |body: &str| {
        let by: Vec<&str> = one.iter().filter(|(_, b)| b == body).filter_map(|(id, _)| s.doc.feature(*id)).map(|f| f.name.as_str()).collect();
        format!(
            "{body} {KEPT_AS_ONE}, though its pieces only touch along a line or at a point. In a new design {} would keep such pieces as separate bodies; Use Rebuilt Body separates them here too",
            listed(&by)
        )
    };
    bodies.into_iter().map(line).collect()
}

/// Whether join `f` of `doc` keeps pieces that only touch in one body because an older build saved
/// them so ([`one_body_as_saved`]), not because the user asked for one body.
fn is_one_as_saved(doc: &Document, f: &Feature) -> bool {
    f.touching == Touching::OneBody && !f.suppressed && doc.joins_saved_as_one.contains(&f.id)
}

/// After an edit of join `old` of `doc`: with its Touching changed, the user says whether it keeps one
/// body, no longer what an older build saved.
pub(super) fn touching_chosen(doc: &mut Document, old: &Feature) {
    if doc.joins_saved_as_one.contains(&old.id) && doc.feature(old.id).is_some_and(|f| f.touching != old.touching) {
        doc.joins_saved_as_one.remove(&old.id);
    }
}

/// The bodies the joins of the design keep as one because they were saved so, each with its joins.
pub(super) fn kept_as_one(s: &Session) -> Vec<(u64, String)> {
    let mut out = Vec::new();
    for f in s.doc.features.iter().filter(|f| is_one_as_saved(&s.doc, f)) {
        let Some(state) = state_after(s, f.id) else { continue };
        for name in state.feature_body_names(f.id) {
            if state.body(name).is_some_and(|b| !b.body.is_mesh() && b.body.material_region_count() > 1) {
                out.push((f.id, name.to_string()));
            }
        }
    }
    out
}

impl Session {
    /// The bodies join `id` keeps as one because they were saved so ([`KEPT_AS_ONE`]), which
    /// `timeline.use_rebuilt` separates.
    pub fn one_body_as_saved(&self, id: u64) -> Vec<String> {
        kept_as_one(self).into_iter().filter(|(join, _)| *join == id).map(|(_, body)| body).collect()
    }
}

/// Have the joins `ids` make the pieces that only touch bodies of their own, as in a new design.
pub(super) fn separate(s: &mut Session, ids: &BTreeSet<u64>) {
    let mut doc = (*s.doc).clone();
    for f in doc.features.iter_mut().filter(|f| ids.contains(&f.id)) {
        f.touching = Touching::Separate;
        // Which piece keeps the name is stored as for one made now, so no later count moves it.
        f.name_kept_by.get_or_insert_default();
    }
    doc.joins_saved_as_one.retain(|id| !ids.contains(id));
    s.set_doc(doc);
    s.refresh();
}

/// Store that the pieces of `split`, a body feature `id` split, keep the names they have now, where
/// a face tells the first of them from the others. It changes no result.
fn keep_as_named(s: &mut Session, id: u64, split: &SplitBody) {
    let Some(face) = split.pieces.first().and_then(|(_, face)| face.clone()) else { return };
    let keep = s.model.pinned_prefix(&s.doc, &[id]);
    if let Some(f) = s.doc_mut().feature_mut(id) {
        keep_record(f, (split.source, face));
    }
    s.model.refingerprint_shared(&s.doc, keep);
}

/// Store in `f` the piece that keeps the name of the body that feature `record.0` made.
fn keep_record(f: &mut solidcraft_doc::Feature, record: (u64, String)) {
    let kept = f.name_kept_by.get_or_insert_default();
    kept.retain(|(source, _)| *source != record.0);
    kept.push(record);
}

fn difference_free(was: &ModelState, now: &ModelState, name: &str) -> bool {
    was.body(name).is_some_and(|body| difference(body, now.body(name)).is_none())
}

/// What to say of a body that the features of `splits` split into pieces the saved design may have
/// named otherwise: the later steps made on one of them. `version` is who may have. `None` when there
/// is none.
fn to_check(s: &Session, splits: &[&(u64, SplitBody)], version: &str) -> Option<String> {
    let (first, (_, split)) = (splits.first()?.0, splits.last()?);
    let names: BTreeSet<&str> = splits.iter().flat_map(|(_, split)| &split.pieces).map(|(name, _)| name.as_str()).collect();
    let later: Vec<String> = s
        .doc
        .features
        .iter()
        .skip_while(|f| f.id != first)
        .filter(|f| !splits.iter().any(|(id, _)| *id == f.id) && on_a_piece(s, f, &names))
        .map(|f| f.name.clone())
        .collect();
    if later.is_empty() {
        return None;
    }
    let by: Vec<&str> = splits.iter().filter_map(|(id, _)| s.doc.feature(*id)).map(|f| f.name.as_str()).collect();
    let pieces: Vec<&str> = split.pieces.iter().map(|(name, _)| name.as_str()).collect();
    Some(format!(
        "{} {} {} into {}. {version} {STEPS_TO_CHECK} {}",
        listed(&by),
        if by.len() == 1 { "splits" } else { "split" },
        whole(split),
        listed(&pieces),
        match later.as_slice() {
            [one] => format!("{one}, made on one of them, is still on the piece you meant"),
            several =>
                format!("{}, made on them, are still on the pieces you meant", listed(&several.iter().map(String::as_str).collect::<Vec<_>>())),
        },
    ))
}

/// `a`, `a and b` or `a, b and c`.
fn listed(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_string(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// Whether feature `f` names, changes or uses up a body called one of `names`.
fn on_a_piece(s: &Session, f: &solidcraft_doc::Feature, names: &BTreeSet<&str>) -> bool {
    if f.suppressed {
        return false;
    }
    let other = names.iter().map(|n| (n.to_string(), format!("{n}\u{0}"))).collect();
    let mut renamed = f.kind.clone();
    renamed.remap_bodies(&other);
    renamed != f.kind
        || f.participants.iter().any(|p| names.contains(p.as_str()))
        || state_after(s, f.id).is_some_and(|state| state.feature_body_names(f.id).iter().any(|n| names.contains(n)))
}

/// Take into `doc` the pieces' names stored in `from`, the same design as it was settled beside
/// the window, for the joins that have none of their own, and which joins keep one body as saved; and
/// the names its steps on faces of rounds got.
pub(crate) fn take(doc: &mut Document, from: &Document) -> bool {
    // The rounds' first: the caps' are taken for a step that differs from its settled one in them alone.
    let mut taken = super::round_names::take(doc, from);
    taken |= super::mesh_parts::take(doc, from) | super::cap_names::take(doc, from);
    for f in &from.features {
        // Dropped as they are not those of the saved names ([`drop_unfit_pieces`]).
        if matches!(&f.kind, solidcraft_doc::FeatureKind::Unstitch { .. })
            && f.pieces_by_face.is_empty()
            && let Some(mine) = doc.feature_mut(f.id).filter(|mine| !mine.pieces_by_face.is_empty())
        {
            mine.pieces_by_face.clear();
            taken = true;
        }
        if is_one_as_saved(from, f)
            && let Some(mine) = doc.feature_mut(f.id).filter(|mine| mine.name_kept_by.is_none() && mine.touching == Touching::Separate)
        {
            mine.touching = Touching::OneBody;
            doc.joins_saved_as_one.insert(f.id);
            taken = true;
        }
        if f.name_kept_by.is_some()
            && !solidcraft_doc::names_pieces_by_size(f)
            && let Some(mine) = doc.feature_mut(f.id).filter(|mine| mine.name_kept_by.is_none() && !solidcraft_doc::names_pieces_by_size(mine))
        {
            mine.name_kept_by.clone_from(&f.name_kept_by);
            taken = true;
        }
        if matches!(&f.kind, solidcraft_doc::FeatureKind::Unstitch { faces, .. } if faces.is_empty())
            && let Some(mine) = doc.feature_mut(f.id)
            && matches!(&mine.kind, solidcraft_doc::FeatureKind::Unstitch { faces, .. } if faces.is_empty())
        {
            if mine.body_names != f.body_names && same_name_set(&mine.body_names, &f.body_names) {
                mine.body_names.clone_from(&f.body_names);
                taken = true;
            }
            if f.name_kept_by.is_some() && mine.name_kept_by.is_none() {
                mine.name_kept_by.clone_from(&f.name_kept_by);
                taken = true;
            }
        }
    }
    taken
}

/// Whether `a` is empty (unpinned) or holds the same multiset of body names as `b`.
fn same_name_set(a: &[String], b: &[String]) -> bool {
    if a.is_empty() {
        return !b.is_empty();
    }
    if a.len() != b.len() {
        return false;
    }
    let mut sa: Vec<&str> = a.iter().map(String::as_str).collect();
    let mut sb: Vec<&str> = b.iter().map(String::as_str).collect();
    sa.sort_unstable();
    sb.sort_unstable();
    sa == sb
}

/// Settle the piece names of Unstitch features saved before deterministic Unstitch piece ordering
/// (#42831): compare each still-unsettled active Unstitch's freshly evaluated pieces against the
/// saved model and store the saved names in the feature's `body_names` (and `name_kept_by` for an
/// edge-unstitch whose kept shell moved), so later steps stay on the pieces they were made on
/// through open and future edits. Each Unstitch is settled once and removed from
/// `unstitch_names_unsettled`; suppressed or post-marker ones remain listed until brought back.
fn settle_unstitch(s: &mut Session, saved: Option<&SavedModel>) -> Vec<String> {
    if !s.doc.has_active_unsettled_unstitch() {
        return Vec::new();
    }
    let clean = !s.document_differs();
    let unstitch_ids: Vec<(usize, u64)> = s
        .doc
        .features
        .iter()
        .enumerate()
        .filter(|(at, f)| feature_active(&s.doc, *at, f) && is_open_unstitch(f) && s.doc.unstitch_names_unsettled.contains(&f.id))
        .map(|(at, f)| (at, f.id))
        .collect();
    let mut notes = Vec::new();
    if !unstitch_ids.is_empty() {
        let states = saved.and_then(|m| m.states_after().ok()).unwrap_or_default();
        let final_saved = saved.and_then(|m| m.final_state().ok());
        let mut fresh = false;
        for &(at, id) in &unstitch_ids {
            if !fresh && state_after(s, id).is_some_and(|after| !after.has_face_history()) {
                // Results taken from a saved model don't say what their faces came from, and what
                // was made from them may have its pieces in the old order. If cancelled, keep the
                // pending IDs so a later open settles the names.
                if !evaluate_afresh(s) {
                    return Vec::new();
                }
                fresh = true;
            }
            let exact_was = states.get(at).and_then(Option::as_deref);
            let ok = if exact_was.is_some() {
                reconcile_unstitch(s, id, exact_was)
            } else if let Some(final_was) = final_saved.as_deref() {
                // Saved state right after this Unstitch was thinned out: only accept a match
                // against `final_saved` when the whole resulting final model matches `final_saved`,
                // so a later Move/edit cannot fool matching into pinning swapped names.
                let before = (s.doc.clone(), s.model.clone());
                if reconcile_unstitch(s, id, Some(final_was)) {
                    let shown = s.model.state();
                    let matches_final =
                        final_was.bodies.len() == shown.bodies.len() && final_was.bodies.iter().all(|b| difference(b, shown.body(&b.name)).is_none());
                    if matches_final {
                        true
                    } else {
                        (s.doc, s.model) = before;
                        s.refresh();
                        false
                    }
                } else {
                    false
                }
            } else {
                false
            };
            if !ok && let Some(note) = unstitch_to_check(s, id, "The version of SolidCraft that saved this design") {
                notes.push(note);
            }
        }
    }
    // Drop the active Unstitches just settled while keeping any suppressed or post-marker ones so
    // `brought_back` warns only when those are unsuppressed or rolled forward later.
    clear_active_unsettled_unstitches(s.doc_mut());
    s.pin_body_names();
    if clean {
        s.saved = s.doc.clone();
        s.forget_dirty_answer();
    }
    if !notes.is_empty()
        && let Some(m) = saved
        && m.final_state().is_ok_and(|was| {
            let shown = s.model.state();
            was.bodies.len() == shown.bodies.len() && was.bodies.iter().all(|b| difference(b, shown.body(&b.name)).is_none())
        })
    {
        notes.clear();
    }
    notes
}

/// Match the freshly built pieces of Unstitch feature `id` against `was`, storing the saved names
/// on the feature if they differ. Returns `true` when every piece is accounted for (or fewer than
/// two pieces were made).
fn reconcile_unstitch(s: &mut Session, id: u64, was: Option<&ModelState>) -> bool {
    let Some((source_body, by_edges)) = s.doc.feature(id).and_then(|f| match &f.kind {
        solidcraft_doc::FeatureKind::Unstitch { body, faces, edges } if faces.is_empty() => Some((body.0.clone(), !edges.is_empty())),
        _ => None,
    }) else {
        return true;
    };
    let Some(now) = state_after(s, id) else { return true };
    if !by_edges {
        let rebuilt: Vec<&solidcraft_doc::ModelBody> = now.bodies.iter().filter(|b| b.feature == id).collect();
        if rebuilt.len() < 2 {
            return true;
        }
        let Some(was) = was else { return false };
        let current_names: Vec<String> = rebuilt.iter().map(|b| b.name.clone()).collect();
        let Some(matched) = match_unstitch_pieces(&rebuilt, &current_names, was) else {
            return false;
        };
        let needs_update = s.doc.feature(id).is_some_and(|f| f.body_names != matched);
        if needs_update {
            let mut doc = (*s.doc).clone();
            if let Some(f) = doc.feature_mut(id) {
                f.body_names = matched;
            }
            s.set_doc(doc);
            s.refresh();
        }
        return true;
    }
    let Some(rest_body) = now.body(&source_body) else { return true };
    let cut_pieces: Vec<&solidcraft_doc::ModelBody> = now.bodies.iter().filter(|b| b.feature == id).collect();
    if cut_pieces.is_empty() {
        return true;
    }
    let Some(was) = was else { return false };
    let mut rebuilt = Vec::with_capacity(cut_pieces.len() + 1);
    rebuilt.push(rest_body);
    rebuilt.extend(cut_pieces);
    let current_names: Vec<String> = rebuilt.iter().map(|b| b.name.clone()).collect();
    let Some(matched) = match_unstitch_pieces(&rebuilt, &current_names, was) else {
        return false;
    };
    let Some(kept_slot) = matched.iter().position(|n| n == &source_body) else {
        return false;
    };
    let cut_names: Vec<String> = matched.iter().enumerate().filter(|(k, _)| *k != kept_slot).map(|(_, n)| n.clone()).collect();
    let kept_record = (kept_slot > 0).then(|| vec![(rest_body.feature, format!("piece:{kept_slot}"))]);
    let needs_update = s.doc.feature(id).is_some_and(|f| f.body_names != cut_names || (kept_record.is_some() && f.name_kept_by != kept_record));
    if needs_update {
        let mut doc = (*s.doc).clone();
        if let Some(f) = doc.feature_mut(id) {
            f.body_names = cut_names;
            if let Some(record) = kept_record {
                f.name_kept_by = Some(record);
            }
        }
        s.set_doc(doc);
        s.refresh();
    }
    true
}

/// Find the unique permutation of `names` assigning each rebuilt piece in `rebuilt` the name it
/// carried in `was`: exact shape equality first, then unambiguous exact bounding-box proximity for
/// pieces whose geometry shifted slightly across versions.
fn match_unstitch_pieces(rebuilt: &[&solidcraft_doc::ModelBody], names: &[String], was: &ModelState) -> Option<Vec<String>> {
    let m = rebuilt.len();
    if m != names.len() || m < 2 {
        return None;
    }
    let mut assigned: Vec<Option<String>> = vec![None; m];
    let mut missing: Vec<&str> = Vec::new();
    let mut exact_ok = true;
    for (idx, name) in names.iter().enumerate() {
        let Some(saved_body) = was.body(name) else {
            missing.push(name.as_str());
            continue;
        };
        let is_match = |slot: usize| rebuilt.get(slot).is_some_and(|piece| difference(saved_body, Some(piece)).is_none());
        let found = if is_match(idx) && assigned.get(idx).is_some_and(Option::is_none) {
            Some(idx)
        } else {
            let mut hits = (0..m).filter(|&slot| assigned.get(slot).is_some_and(Option::is_none) && is_match(slot));
            hits.next().filter(|_| hits.next().is_none())
        };
        match found {
            Some(slot) => {
                if let Some(entry) = assigned.get_mut(slot) {
                    *entry = Some(name.clone());
                }
            }
            None => {
                exact_ok = false;
                break;
            }
        }
    }
    if exact_ok {
        if missing.len() == 1
            && let Some(empty) = assigned.iter_mut().find(|slot| slot.is_none())
            && let Some(&only) = missing.first()
        {
            *empty = Some(only.to_string());
            missing.clear();
        }
        if missing.is_empty() {
            return assigned.into_iter().collect();
        }
    }
    // Fallback when an upstream kernel change altered piece geometry slightly: require every name
    // to be present in `was` and each saved body to be unambiguously closest to a distinct rebuilt
    // piece by exact bounding-box centre.
    let saved_bounds: Option<Vec<_>> = names
        .iter()
        .map(|n| was.body(n).and_then(|b| b.body.exact_bounds().ok()).filter(|b| !b.is_empty() && b.min.is_finite() && b.max.is_finite()))
        .collect();
    let rebuilt_bounds: Option<Vec<_>> =
        rebuilt.iter().map(|b| b.body.exact_bounds().ok().filter(|b| !b.is_empty() && b.min.is_finite() && b.max.is_finite())).collect();
    let (Some(sb), Some(rb)) = (saved_bounds, rebuilt_bounds) else {
        return None;
    };
    let mut approx: Vec<Option<String>> = vec![None; m];
    for (s_idx, name) in names.iter().enumerate() {
        let a = sb.get(s_idx)?;
        let ca = a.center();
        let diag = a.diagonal().max(1.0);
        let mut dists: Vec<(f64, usize)> = rb.iter().enumerate().map(|(r_idx, b)| ((ca - b.center()).length(), r_idx)).collect();
        dists.sort_by(|x, y| x.0.total_cmp(&y.0));
        let &(best_d, best_slot) = dists.first()?;
        let second_d = dists.get(1).map_or(f64::INFINITY, |x| x.0);
        if best_d > 0.1 * diag || !(2.0 * best_d < second_d) {
            return None;
        }
        if approx.get(best_slot).is_none_or(Option::is_some) {
            return None;
        }
        if let Some(entry) = approx.get_mut(best_slot) {
            *entry = Some(name.clone());
        }
    }
    approx.into_iter().collect()
}

/// Warning naming later steps that depend on an Unstitch whose saved order could not be verified.
fn unstitch_to_check(s: &Session, id: u64, who: &str) -> Option<String> {
    let f = s.doc.feature(id)?;
    let now = state_after(s, id)?;
    let mut piece_names: Vec<&str> = Vec::new();
    if let solidcraft_doc::FeatureKind::Unstitch { body, faces, edges } = &f.kind
        && faces.is_empty()
        && !edges.is_empty()
        && let Some(kept) = now.body(&body.0)
    {
        piece_names.push(kept.name.as_str());
    }
    piece_names.extend(now.bodies.iter().filter(|b| b.feature == id).map(|b| b.name.as_str()));
    if piece_names.len() < 2 {
        return None;
    }
    let names: BTreeSet<&str> = piece_names.iter().copied().collect();
    let later: Vec<String> = s
        .doc
        .features
        .iter()
        .skip_while(|feat| feat.id != id)
        .filter(|feat| feat.id != id && on_a_piece(s, feat, &names))
        .map(|feat| feat.name.clone())
        .collect();
    if later.is_empty() {
        return None;
    }
    Some(format!(
        "{} unstitches into {}. {who} {STEPS_TO_CHECK} {}",
        f.name,
        listed(&piece_names),
        match later.as_slice() {
            [one] => format!("{one}, made on one of them, is still on the piece you meant"),
            several =>
                format!("{}, made on them, are still on the pieces you meant", listed(&several.iter().map(String::as_str).collect::<Vec<_>>())),
        },
    ))
}
