//! The names of the pieces a join split a body into, in a design an older build saved (#37253).
//!
//! A join keeps pieces that touch only along a line or at a point apart as bodies of their own: one
//! keeps the body's name, the others get `Wheel (1)` and so on. Older builds could give the name to
//! another piece than this one does, and a later step on `Wheel` would then land on another piece.
//! As such a design opens, its pieces are compared with the bodies saved after the same step. Where
//! each saved body is one of the pieces, the join stores which piece keeps the name, as one made now
//! does ([`solidcraft_doc::Feature::name_kept_by`]): it holds from then on, whatever is undone or
//! edited. Where that cannot be told, the join stores the names as this build gives them, so no later
//! edit moves them, and the later steps to check are named.
//!
//! An older build could also miss that the pieces only touch, and keep them as one body. Where the
//! saved body is all the pieces together, the join stores that it makes one body of them
//! ([`Touching::OneBody`]), as its own option does, so the design goes on as it was saved.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use solidcraft_doc::{Document, ModelState, SavedModel, SplitBody, Touching};

use super::open_saved_model::difference;
use crate::Session;

/// Give the pieces the joins of `s`, just opened, split bodies into the names its saved model
/// `saved` has them under, or say which later steps to check. Nothing for a design this build
/// saved. The record is no unsaved change and no undo step.
pub(crate) fn settle(s: &mut Session, saved: Option<&SavedModel>) -> Vec<String> {
    if !s.doc.pieces_named_before {
        return Vec::new();
    }
    let clean = !s.document_differs();
    let ids: Vec<u64> = s.doc.features.iter().map(|f| f.id).collect();
    let splits = |s: &Session| ids.iter().any(|id| s.model.result(*id).is_some_and(|r| !r.state.split_off(*id).is_empty()));
    let mut unsure: Vec<(u64, SplitBody)> = Vec::new();
    // Each body kept as one, with the features that keep it so.
    let mut in_one: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    if splits(s) {
        // Without the checks a saved state a build marks unfinished needs, nothing is told from it.
        let states = saved.filter(|m| !m.is_unchecked()).and_then(|m| m.states_after().ok()).unwrap_or_default();
        let mut fresh = false;
        for (at, id) in ids.iter().enumerate() {
            let Some(after) = state_after(s, *id).filter(|state| !state.split_off(*id).is_empty()) else { continue };
            let mut bodies = after.bodies_split_by_join(*id);
            if bodies.is_empty() && !fresh {
                // Results taken from a saved model don't say what their faces came from.
                fresh = true;
                let mut model = solidcraft_doc::Model::new();
                model.set_validation(s.validation());
                model.evaluate_shared(&s.doc);
                s.model = model;
                s.refresh();
                bodies = state_after(s, *id).map(|state| state.bodies_split_by_join(*id)).unwrap_or_default();
            }
            if one_as_saved(s, *id, &bodies, states.get(at..).unwrap_or_default()) {
                unsure.retain(|(_, earlier)| !bodies.iter().any(|split| whole(split) == whole(earlier)));
                for split in &bodies {
                    in_one.entry(whole(split).to_string()).or_default().push(*id);
                }
                continue;
            }
            for split in bodies {
                let body = whole(&split).to_string();
                if !name_as_saved(s, *id, &split, states.get(at).and_then(Option::as_deref)) {
                    unsure.push((*id, split));
                } else {
                    // Its pieces are as they were saved here, so what was done to it before is too.
                    unsure.retain(|(_, earlier)| whole(earlier) != body);
                }
            }
        }
    }
    // The pieces that cannot be told keep the names they are shown with, right or to be checked. With
    // nothing stored, a change of a count alone could give the name to another piece.
    for (id, split) in &unsure {
        keep_as_named(s, *id, split);
    }
    s.doc_mut().pieces_named_before = false;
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
    let mut said: Vec<String> = in_one.iter().map(|(body, by)| kept_in_one(s, body, by)).collect();
    if unsure.is_empty() {
        return said;
    }
    if saved.filter(|m| !m.is_unchecked()).is_some_and(same) {
        // So the pieces have the names they were saved with too.
        return said;
    }
    // One line for each body, however many steps split it.
    let bodies: BTreeSet<&str> = unsure.iter().map(|(_, split)| whole(split)).collect();
    said.extend(bodies.iter().filter_map(|body| to_check(s, &unsure.iter().filter(|(_, split)| whole(split) == *body).collect::<Vec<_>>())));
    said
}

/// What to say of `body`, which the features `by` keep in one as it was saved.
fn kept_in_one(s: &Session, body: &str, by: &[u64]) -> String {
    let by: Vec<&str> = by.iter().filter_map(|id| s.doc.feature(*id)).map(|f| f.name.as_str()).collect();
    format!(
        "{body} stays one body, as it was saved, although some of its pieces only touch. To make them separate bodies, right-click {} in the timeline and choose Separate Touching Pieces",
        listed(&by)
    )
}

/// The name of the body that was split, which its first piece has.
fn whole(split: &SplitBody) -> &str {
    split.pieces.first().map_or("", |(name, _)| name)
}

/// The state just after feature `id`, where it ran.
fn state_after(s: &Session, id: u64) -> Option<Arc<ModelState>> {
    s.model.result(id).filter(|r| !r.skipped && r.error.is_none()).map(|r| r.state.clone())
}

/// Have the join of feature `id` keep each body of `splits`, which it split, in one, where the saved
/// state after it, the first of `states`, has none of the pieces apart and the body is then the one
/// saved. `false`, and nothing stored, where it isn't, or where a later step had them apart after
/// all: that step names them, and the body was in one only on the way there.
fn one_as_saved(s: &mut Session, id: u64, splits: &[SplitBody], states: &[Option<Arc<ModelState>>]) -> bool {
    let Some(was) = states.first().and_then(Option::as_deref).filter(|_| !splits.is_empty()) else { return false };
    let one = |split: &SplitBody| {
        was.body(whole(split)).is_some()
            && split.pieces.iter().skip(1).all(|(name, _)| states.iter().flatten().all(|state| state.body(name).is_none()))
    };
    if !splits.iter().all(one) {
        return false;
    }
    let before = (s.doc.clone(), s.model.clone());
    let mut doc = (*s.doc).clone();
    let Some(f) = doc.feature_mut(id) else { return false };
    f.touching = Touching::OneBody;
    s.set_doc(doc);
    s.refresh();
    let as_saved = state_after(s, id).is_some_and(|now| splits.iter().all(|split| difference_free(was, &now, whole(split))));
    if !as_saved {
        (s.doc, s.model) = before;
        s.refresh();
    }
    as_saved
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
/// named otherwise: the later steps made on one of them. `None` when there is none.
fn to_check(s: &Session, splits: &[&(u64, SplitBody)]) -> Option<String> {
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
        "{} {} {} into {}. The version of SolidCraft that saved this design may have named these pieces otherwise or kept them as one body, so check that {}",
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
/// the window, for the joins that have none of their own, and which joins keep them as one body.
pub(crate) fn take(doc: &mut Document, from: &Document) -> bool {
    let mut taken = false;
    // Only a design not settled yet: one the user has set apart since stays so.
    if doc.pieces_named_before {
        for f in from.features.iter().filter(|f| f.touching == Touching::OneBody) {
            if let Some(mine) = doc.feature_mut(f.id).filter(|mine| mine.touching != Touching::OneBody) {
                mine.touching = Touching::OneBody;
                taken = true;
            }
        }
        // Settled now: a later rebuild beside the window sets nothing back.
        doc.pieces_named_before &= !taken;
    }
    for f in &from.features {
        if f.name_kept_by.is_some()
            && !solidcraft_doc::names_pieces_by_size(f)
            && let Some(mine) = doc.feature_mut(f.id).filter(|mine| mine.name_kept_by.is_none() && !solidcraft_doc::names_pieces_by_size(mine))
        {
            mine.name_kept_by.clone_from(&f.name_kept_by);
            taken = true;
        }
    }
    taken
}
