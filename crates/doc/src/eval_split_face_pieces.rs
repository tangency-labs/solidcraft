//! The bodies an Extrude leaves out because a step before it split the face it was made on.
//!
//! An Extrude of a face, or of a sketch on one, stays on one body when a cut put in before it
//! parts that body: the other pieces of the face are on bodies of their own, and nothing is raised
//! or cut there (#44239). The result stays as it is; the step says which bodies were left out.

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};

use cad_values::Region2;
use solidcraft_geom::Region2Geom;
use solidcraft_kernel as kernel;
use solidcraft_sketch::{Link, Sketch};

use super::{ModelBody, ModelState, append_warning};
use crate::{Document, FaceAnchor, Feature, FeatureKind, Operation, ProfileSel, SolvedSketch, expr::Value};

/// Two regions that differ by no more than this area (mm²) are one.
const SAME_AREA: f64 = 1e-6;

/// The sketch an Extrude is made from, when it is on a body's face and holds that face's outline:
/// the attachment, the sketch as it is saved, and the link that outlines the face.
///
/// The saved sketch keeps the outline the face had when the sketch was last edited. Evaluation
/// brings its own copy up to date.
fn on_face<'a>(doc: &'a Document, f: &Feature) -> Option<(&'a FaceAnchor, &'a Sketch, &'a Link)> {
    let FeatureKind::Extrude { sketch, thin: None, .. } = &f.kind else { return None };
    let FeatureKind::Sketch { plane, sketch } = &doc.feature(sketch.0)?.kind else { return None };
    let link = sketch.links.iter().find(|link| link.auto_face && !link.lost && !link.frozen)?;
    Some((crate::face_anchor::plane_face_anchor(plane)?, sketch, link))
}

/// The bodies of `st` that were split off the body Extrude `f`'s face is on, by index: split off
/// it, or off a piece of it. A body is one by what the split recorded, never by its name. Nothing is
/// looked up in a model without a split body.
fn pieces(doc: &Document, f: &Feature, st: &ModelState) -> Vec<usize> {
    if st.bodies.iter().all(|b| b.split_from.is_none()) {
        return Vec::new();
    }
    let Some(own) = on_face(doc, f).and_then(|(anchor, ..)| doc.anchored_body(st, &anchor.target)) else { return Vec::new() };
    let from_own = |body: &ModelBody| {
        let mut from = body.split_from.as_deref();
        // As many steps as there are bodies: a damaged record can go round.
        for _ in &st.bodies {
            match from {
                Some(name) if name == own.name => return true,
                Some(name) => from = st.body(name).and_then(|b| b.split_from.as_deref()),
                None => return false,
            }
        }
        false
    };
    st.bodies.iter().enumerate().filter(|(_, b)| b.name != own.name && from_own(b)).map(|(i, _)| i).collect()
}

/// What [`note_left_out`] reads besides what an Extrude is built from: every body split off
/// another, by index, and a digest of the face's outline as the sketch was saved. Nothing in a model
/// without a split body, and nothing for an Extrude that is not on a face.
pub(super) fn also_read(doc: &Document, f: &Feature, st: &ModelState) -> (Vec<usize>, u64) {
    let split: Vec<usize> = st.bodies.iter().enumerate().filter(|(_, b)| b.split_from.is_some()).map(|(i, _)| i).collect();
    if split.is_empty() {
        return (split, 0);
    }
    let Some((_, saved, link)) = on_face(doc, f) else { return (Vec::new(), 0) };
    let mut h = std::collections::hash_map::DefaultHasher::new();
    "outline of a split face".hash(&mut h);
    let own = |owner: &Option<String>| owner.as_ref() == Some(&link.id);
    for point in saved.points.iter().filter(|p| own(&p.link)) {
        (&point.id, point.pos.x.to_bits(), point.pos.y.to_bits()).hash(&mut h);
    }
    for curve in saved.curves.iter().filter(|c| own(&c.link)) {
        (&curve.id, format!("{:?}", curve.kind)).hash(&mut h);
    }
    (split, h.finish())
}

/// The bodies Extrude `f` names to work on, as `st` has them. None when it names none, or takes
/// every body of a scope.
fn named_bodies<'a>(f: &'a Feature, st: &'a ModelState) -> Option<BTreeSet<&'a str>> {
    let FeatureKind::Extrude { targets, target_features, .. } = &f.kind else { return None };
    let (names, makers): (Vec<&str>, _) = if targets.is_empty() && target_features.is_empty() {
        (f.participants.iter().map(String::as_str).collect(), &f.participant_features)
    } else {
        (targets.iter().map(AsRef::as_ref).collect(), target_features)
    };
    if names.iter().any(|name| *name == "*" || name.starts_with(crate::PART_SCOPE)) {
        return None;
    }
    let mut named: BTreeSet<&str> = names.into_iter().collect();
    named.extend(makers.iter().flat_map(|id| st.feature_body_names(id.0)));
    (!named.is_empty()).then_some(named)
}

/// Whether `part` lies wholly inside `whole`.
fn inside(part: &[Region2], whole: &[Region2], tolerance: f64) -> bool {
    kernel::planar_regions_boolean(part, whole, kernel::BoolOp::Cut, tolerance)
        .is_ok_and(|rest| rest.iter().map(Region2::area).sum::<f64>() <= SAME_AREA)
}

/// The picked areas the face's own outline `link` bounds, such as the face round a circle drawn on
/// it, as they were before the face was split: in the `saved` sketch, with its dimensions at the
/// values the evaluated one (`ss`) has. Evaluation cuts these areas to the piece the sketch is on.
/// Areas picked by number are left out, as the numbers are those of the evaluated sketch.
fn areas_to_the_outline(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    ss: &SolvedSketch,
    saved: &Sketch,
    link: &Link,
    profiles: &ProfileSel,
) -> Option<Vec<Region2>> {
    if matches!(profiles, ProfileSel::All | ProfileSel::Indices { .. }) {
        return None;
    }
    let mut sketch = saved.clone();
    let stored = saved.driving_values();
    if stored != ss.sketch.driving_values() && !doc.solve_sketch(vals, &mut sketch, &stored, None).ok()?.keeps_orientation() {
        return None;
    }
    let own: BTreeSet<&str> = saved.curves.iter().filter(|c| c.link.as_ref() == Some(&link.id)).map(|c| c.id.as_str()).collect();
    let picked = SolvedSketch { profiles: solidcraft_sketch::find_profiles(&sketch), sketch, ..ss.clone() };
    let areas = super::selected_profiles(&picked, profiles).ok()?;
    Some(areas.iter().filter(|area| area.outer_curves.iter().any(|id| own.contains(id.as_str()))).map(|area| area.region.clone()).collect())
}

/// The bodies Extrude `f` leaves out of `st`, the model before it: the [`pieces`] that hold a part
/// of the face it was made on, in the sketch's plane and inside the face's outline as it was
/// picked, and that `f` does not work on. A face picked after the split has the outline of its own
/// piece alone, so the others are not left out. And whether `f` is made from that whole face, not
/// from what is drawn on it. `None` where that can't be told.
fn left_out<'a>(doc: &Document, vals: &BTreeMap<String, Value>, st: &'a ModelState, f: &Feature) -> Option<(Vec<&'a str>, bool)> {
    let found = pieces(doc, f, st);
    if found.is_empty() {
        return None;
    }
    let FeatureKind::Extrude { sketch, profiles, operation, .. } = &f.kind else { return None };
    let ss = st.sketch(sketch.0)?;
    let (anchor, saved, link) = on_face(doc, f)?;
    let regions = |sketch: &Sketch| -> Option<Vec<Region2>> {
        Some(crate::profile_refs::face_outline(sketch, &ss.name, &link.id).ok()?.into_iter().map(|profile| profile.region).collect())
    };
    let picked = regions(saved)?;
    let whole = match profiles {
        ProfileSel::LinkedFaces { links } => links.contains(&link.id),
        ProfileSel::All => solidcraft_sketch::find_drawn_profiles(&ss.sketch).is_empty(),
        _ => false,
    };
    // The whole face is short of every other piece of it, and an area the face's outline bounds of
    // the pieces it lay on. What is drawn on the face is short of the pieces it stands on that the
    // step does not name; a body of its own leaves none of it out.
    let drawn = if whole { Vec::new() } else { super::select_profiles(ss, profiles).ok()? };
    let to_outline = if whole { Vec::new() } else { areas_to_the_outline(doc, vals, ss, saved, link, profiles).unwrap_or_default() };
    let named = if *operation == Operation::NewBody { None } else { named_bodies(f, st) };
    if !whole && to_outline.is_empty() && named.is_none() {
        return None;
    }
    let names: Vec<&str> = found.iter().filter_map(|i| st.bodies.get(*i)).map(|b| b.name.as_str()).collect();
    let framed = crate::anchor_frame::state_for_face_anchor_bodies(doc, st, anchor, f.component, &names).ok()?;
    let is_left_out = |name: &str| -> Option<bool> {
        let body = framed.body(name)?;
        let mut target = anchor.target.clone();
        target.body = body.definition_name().to_string();
        let (faces, _) = doc.anchored_face_indices_in(&framed, body, &target, &ss.plane).ok()?;
        let tolerance = body.body.tolerance().max(1e-6);
        let here: Vec<Region2> = kernel::planar_faces_on(&body.body, &ss.plane, tolerance)
            .ok()?
            .into_iter()
            .filter(|on| faces.contains(&on.face))
            .flat_map(|on| on.regions)
            .collect();
        if here.is_empty() || !inside(&here, &picked, tolerance) {
            return Some(false);
        }
        if whole {
            return Some(true);
        }
        // The part of those areas on this body that the step no longer builds.
        let cut = |a: &[Region2], b: &[Region2], op| kernel::planar_regions_boolean(a, b, op, tolerance).ok();
        let short = !to_outline.is_empty()
            && cut(&here, &to_outline, kernel::BoolOp::Intersect)
                .and_then(|on| cut(&on, &drawn, kernel::BoolOp::Cut))
                .is_some_and(|rest| rest.iter().map(Region2::area).sum::<f64>() > SAME_AREA);
        let stands_on = |profile: &Region2| here.iter().any(|part| kernel::regions_overlap(profile, part, tolerance) == Some(true));
        Some(short || named.as_ref().is_some_and(|named| !named.contains(name) && drawn.iter().any(stands_on)))
    };
    Some((names.into_iter().filter(|name| is_left_out(name) == Some(true)).collect(), whole))
}

/// Says which bodies Extrude `f` leaves out of `before`, the model before it ([`left_out`]), and what
/// ends the warning where that is meant: to pick the whole face again, or to change the sketch, as
/// picking the face again would take the place of what is drawn on it.
pub(super) fn note_left_out(doc: &Document, vals: &BTreeMap<String, Value>, before: &ModelState, f: &Feature, warning: &mut Option<String>) {
    let Some((names, whole)) = left_out(doc, vals, before, f) else { return };
    let names: Vec<String> = names.into_iter().map(|name| format!("`{name}`")).collect();
    let Some((last, others)) = names.split_last() else { return };
    let note = if others.is_empty() {
        format!("{last} is left out: the face this was made on has been split, and part of it is on that body")
    } else {
        format!("{} and {last} are left out: the face this was made on has been split, and parts of it are on those bodies", others.join(", "))
    };
    let meant =
        if whole { "edit this step and pick the face again" } else { "change something in its sketch, which then takes the face as it is now" };
    append_warning(warning, format!("{note} (if that is meant, {meant})"));
}
