//! Which piece of a Split Body was picked by its point, in a design that doesn't say it yet (#45358).
//!
//! A split by planes made now stores the piece at the point ([`solidcraft_doc::split_pick_unrecorded`]), and that
//! piece is the picked one from then on. A design an older build saved has the point alone. Its first edit can
//! move the point into another piece, so the piece is stored before it, by the design as it is.

use std::collections::BTreeSet;

use solidcraft_doc::{Feature, FeatureKind, PlaneRef};
use solidcraft_geom::prelude::*;

use crate::Session;

/// Store the picked pieces the design leaves open. It is no unsaved change and no undo step, and no body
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
            .filter(|(_, f)| !f.suppressed && solidcraft_doc::split_pick_unrecorded(f) && !s.split_picks_asked.contains(&f.id))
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
/// that was picked stays the picked one.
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
    let kept = |trim: &Option<solidcraft_doc::PlaneTrim>| trim.as_ref().and_then(|trim| trim.keep_piece.clone());
    let same_pick = was == now && kept(had) == kept(has);
    let by_point = now.is_some() || kept(has).is_some_and(|piece| piece.at.is_some());
    if !same_pick || (by_point && !keeps_sides(s, old, &new.kind)) {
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
/// that look the same way.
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

/// The planes a Split Body cuts by, taken out of `kind`.
fn take_planes(kind: &mut FeatureKind) -> Vec<PlaneRef> {
    let FeatureKind::Split { plane, plane_trim, .. } = kind else { return Vec::new() };
    let plane = std::mem::replace(plane, PlaneRef::Origin { name: "XY".into() });
    let trim = plane_trim.as_mut().map(|trim| std::mem::take(&mut trim.planes));
    std::iter::once(plane).chain(trim.into_iter().flatten()).collect()
}
