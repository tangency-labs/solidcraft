//! Which piece of a Split Body keeps the name, in a design that doesn't say its side of the planes yet.
//!
//! A split by planes made now stores the side of the piece at its point (#45358), and where several planes cut at
//! once and no piece is picked, of the one that has the name (#45528) ([`solidcraft_doc::split_side_unrecorded`]).
//! A design an older build saved has the point alone, or the place of the piece. Its first edit can move the
//! point into another piece or put another piece in that place, so the side is stored before it, by the design
//! as it is.

use std::collections::BTreeSet;

use solidcraft_doc::{Feature, FeatureKind, PlaneRef};
use solidcraft_geom::prelude::*;

use crate::Session;

/// Store the sides the design leaves open. It is no unsaved change and no undo step, and no body
/// changes. The model a file keeps doesn't say which side of its tool a piece was on: for one from a file the
/// design is evaluated here, once, from the first such split to the last. A split that is suppressed, rolled back
/// or fails stays open.
pub(crate) fn settle(s: &mut Session) {
    // In a run of edits that is evaluated at its end, the model is the one from before the run: it has the
    // piece of a pick the run has edited since. What was open before the run is stored by now.
    if s.deferred_dirty {
        return;
    }
    let marker = s.doc.marker.unwrap_or(usize::MAX);
    let open = |s: &Session| -> Vec<(usize, u64)> {
        let features = s.doc.features.iter().enumerate().take(marker);
        features
            .filter(|(_, f)| !f.suppressed && solidcraft_doc::split_side_unrecorded(f) && !s.split_picks_asked.contains(&f.id))
            .map(|(at, f)| (at, f.id))
            .collect()
    };
    if open(s).is_empty() {
        return;
    }
    if s.model.is_stale() || s.model.results.is_empty() {
        s.refresh();
    }
    let mut found: Vec<(u64, Vec<(u64, String)>)> = Vec::new();
    let mut unread: Vec<(usize, u64)> = Vec::new();
    for (at, id) in open(s) {
        let Some(r) = s.model.result(id).filter(|r| !r.skipped && r.error.is_none()) else { continue };
        match r.state.name_kept_by(id) {
            Some(record) => found.push((id, record.to_vec())),
            None => unread.push((at, id)),
        }
    }
    if let (Some((first, _)), Some((last, _))) = (unread.first(), unread.last()) {
        let model = evaluated_between(s, *first, *last);
        if solidcraft_doc::progress::cancelled() {
            return;
        }
        for (_, id) in &unread {
            let record = model.result(*id).filter(|r| r.error.is_none()).and_then(|r| r.state.name_kept_by(*id).map(<[_]>::to_vec));
            found.extend(record.map(|record| (*id, record)));
        }
        // One nothing tells is not looked for again before every edit.
        s.split_picks_asked.extend(unread.iter().map(|(_, id)| *id));
    }
    // Nor is one whose evaluation adds nothing to the first entry.
    let known = |(id, record): &(u64, Vec<(u64, String)>)| s.doc.feature(*id).is_some_and(|f| f.name_kept_by.as_ref() == Some(record));
    let (known, found): (Vec<_>, Vec<_>) = found.into_iter().partition(known);
    s.split_picks_asked.extend(known.iter().map(|(id, _)| *id));
    if found.is_empty() {
        return;
    }
    let clean = !s.document_differs();
    let ids: Vec<u64> = found.iter().map(|(id, _)| *id).collect();
    let keep = s.model.pinned_prefix(&s.doc, &ids);
    let doc = s.doc_mut();
    for (id, record) in found {
        if let Some(f) = doc.feature_mut(id) {
            f.name_kept_by = Some(record);
        }
    }
    s.model.refingerprint_shared(&s.doc, keep);
    if clean {
        s.saved = s.doc.clone();
        s.forget_dirty_answer();
    }
}

/// The design evaluated up to its feature number `last`, from number `first` on anew. The features before that keep the
/// results the session has, unless its model only shows what another build made: nothing can be built on that.
pub(crate) fn evaluated_between(s: &Session, first: usize, last: usize) -> solidcraft_doc::Model {
    let mut doc = (*s.doc).clone();
    doc.marker = Some(last + 1);
    let mut model = if s.model.is_shown_only() { solidcraft_doc::Model::new() } else { s.model.clone() };
    model.results.truncate(first);
    model.set_background_checks(false);
    model.set_validation(s.validation());
    // A linked file that can't be read now keeps the shape it has.
    model.take_last_imports(&s.model);
    model.evaluate(&doc);
    model
}

/// The splits [`settle`] looked at and couldn't tell the piece of.
pub(crate) type SplitPicksAsked = BTreeSet<u64>;

/// Split Body `new` is `old` edited: where the pick is another one, or where the tool is no longer the one the
/// piece was recorded for, the point decides again. A plane that only moved keeps its sides, so the piece
/// that was picked stays the picked one. Without a point the first entry of the record decides again for
/// another tool, as before #45528, and the side is recorded anew from the piece it gives.
///
/// While a plane looks the other way than when the piece was picked, whatever turned it, the evaluation lets the
/// point decide and leaves the record for when the plane is turned back. A split that is itself put on a plane
/// that looks the other way is not turned back as a rule. With the old record the point would decide from then
/// on, and the next change of size could move the name. So the piece at the point is recorded anew.
pub(super) fn after_edit(s: &mut Session, old: &Feature, new: &mut Feature) {
    let (FeatureKind::Split { keep_name_at: was, plane_trim: had, .. }, FeatureKind::Split { keep_name_at: now, plane_trim: has, .. }) =
        (&old.kind, &new.kind)
    else {
        return;
    };
    // The first entry alone has no side.
    if new.name_kept_by.as_ref().is_none_or(|record| record.len() < 2) {
        return;
    }
    let kept = |trim: &Option<solidcraft_doc::PlaneTrim>| trim.as_ref().and_then(|trim| trim.keep_piece.clone());
    let same_pick = was == now && kept(had) == kept(has);
    if !keeps_sides(s, old, &new.kind) {
        solidcraft_doc::forget_split_sides(new);
    } else if !same_pick {
        solidcraft_doc::forget_split_pick(new);
    }
}

/// What the record of Split Body `old` is once it is edited to `kind` ([`after_edit`]), for the split that stands in
/// for it while the edit is tried. An edit sends the saved point again, and after a change of size that point can be
/// in no piece at all. `None` without a point or without a record.
pub(super) fn of_edited(s: &mut Session, old: &Feature, kind: &FeatureKind) -> Option<Vec<(u64, String)>> {
    let FeatureKind::Split { keep_name_at, plane_trim, .. } = kind else { return None };
    let by_point = keep_name_at.is_some() || plane_trim.as_ref().and_then(|trim| trim.keep_piece.as_ref()).is_some_and(|piece| piece.at.is_some());
    if !by_point || old.name_kept_by.is_none() {
        return None;
    }
    let mut new = old.clone();
    new.kind = kind.clone();
    after_edit(s, old, &mut new);
    new.name_kept_by
}

/// Whether the tool of `new` cuts as that of `old` does, each side still on its side: the same tool, or planes
/// that look the same way. Which piece is picked is not asked.
fn keeps_sides(s: &mut Session, old: &Feature, new: &FeatureKind) -> bool {
    let (mut was, mut now) = (old.kind.clone(), new.clone());
    let (before, after) = (take_planes(&mut was), take_planes(&mut now));
    if was != now || before.len() != after.len() {
        return false;
    }
    if before == after {
        return true;
    }
    // A plane can be one that an edit before this one, in the same run, turned over.
    s.flush_deferred_edits();
    let values = s.doc.evaluation_values();
    let state = s.model.state_before(old.id);
    let normal = |plane: &PlaneRef| s.doc.resolve_plane_in(&values, plane, 0, old.component, Some(&state)).ok().map(|plane| plane.normal());
    before
        .iter()
        .zip(&after)
        .all(|(was, now)| was == now || normal(was).zip(normal(now)).is_some_and(|(was, now)| !cad_geom::facing::opposed(was, now)))
}

/// The planes a Split Body cuts by, taken out of `kind`. What it picks is left out of it too.
fn take_planes(kind: &mut FeatureKind) -> Vec<PlaneRef> {
    let FeatureKind::Split { plane, plane_trim, keep_name_at, .. } = kind else { return Vec::new() };
    *keep_name_at = None;
    let plane = std::mem::replace(plane, PlaneRef::Origin { name: "XY".into() });
    let trim = plane_trim.as_mut().map(|trim| {
        trim.keep_piece = None;
        std::mem::take(&mut trim.planes)
    });
    std::iter::once(plane).chain(trim.into_iter().flatten()).collect()
}
