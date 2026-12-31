//! What a deletion does to the features that listed the bodies it takes ([`Document::drop_listed_bodies`]).
//!
//! A feature that does the same to each body it lists comes out for the others as it did, without one
//! of them: it keeps working on those left instead of failing and undoing itself on all of them. A
//! feature whose result is made of the deleted body (a Combine, a sketch on its face, a fillet of its
//! edge) still fails, and the deletion says so.

use std::collections::{BTreeMap, BTreeSet};

use cad_values::Vec3;

use crate::{BodyName, Document, Feature, FeatureKind, Model, Operation, Result, ScaleAbout};

/// What [`Document::drop_listed_bodies`] took out of the design.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DroppedBodies {
    /// The features deleted, as they listed only deleted bodies.
    pub features: Vec<u64>,
    /// The copies of deleted bodies that a Pattern, a Mirror or a copying Move no longer makes.
    pub copies: BTreeSet<String>,
}

/// What becomes of a feature that lists deleted bodies.
enum Listed {
    /// It keeps the bodies left, as this feature, which no longer makes these copies.
    Fewer(Box<Feature>, Vec<String>),
    /// It has nothing left to act on.
    Nothing,
}

impl Document {
    /// Take the deleted bodies `gone` off the lists of the features that do the same to each body
    /// they list, so that those still work on the others when one of them goes:
    ///
    /// - a Move, an Align, a Remove, and a Scale about a point that is not the bodies' centre. One
    ///   that listed only deleted bodies goes too;
    /// - a cut or an intersection of named bodies, and a Hole in them. One left with no named body
    ///   stays as it is and fails: without a name it would cut every body;
    /// - a Pattern or a Mirror of bodies and a Move that copies, unless they join what they make.
    ///   The copies of the deleted body go with it, off the lists of later features too. One that
    ///   copied only deleted bodies stays as it is and fails.
    ///
    /// `was` is the design before the removal and `model` its evaluated model: a Move that turns
    /// about its bodies' own centre keeps the point it turned about, though that centre is another
    /// one without the deleted body. Where that point can't be told (the Move is rolled back, or
    /// failed already), the Move is left as it is, and fails as any feature that lost its body.
    ///
    /// A name that a feature still in the design gives one of its bodies is not taken off a list:
    /// it may mean that body.
    pub fn drop_listed_bodies(&mut self, gone: &BTreeSet<String>, was: &Document, model: &Model) -> Result<DroppedBodies> {
        let mut dropped = DroppedBodies::default();
        let mut held = self.body_names_in_use();
        let mut gone: BTreeSet<String> = gone.iter().filter(|name| !held.contains_key(name.as_str())).cloned().collect();
        if gone.is_empty() {
            return Ok(dropped);
        }
        for f in &mut self.features {
            match without_listed(f, &gone, was, model) {
                Some(Listed::Fewer(left, copies)) => {
                    *f = *left;
                    for name in copies {
                        // Another feature may give one of its bodies the same name.
                        let holders = held.get_mut(&name).map_or(0, |n| {
                            *n = n.saturating_sub(1);
                            *n
                        });
                        if holders == 0 {
                            gone.insert(name.clone());
                            dropped.copies.insert(name);
                        }
                    }
                }
                Some(Listed::Nothing) => dropped.features.push(f.id),
                None => {}
            }
        }
        if !dropped.features.is_empty() {
            dropped.features = self.delete_features(&dropped.features)?;
        }
        Ok(dropped)
    }

    /// The names the design's features keep for the bodies they build, each with how many keep it,
    /// without those of the file bodies an Import skips: it keeps their names too, and builds
    /// nothing for them.
    fn body_names_in_use(&self) -> BTreeMap<String, usize> {
        let mut names = BTreeMap::new();
        for f in &self.features {
            let skipped: BTreeSet<u64> = match &f.kind {
                FeatureKind::Import { skip, .. } => skip.iter().copied().collect(),
                _ => BTreeSet::new(),
            };
            let built = f.body_names.iter().enumerate().filter(|(slot, _)| !skipped.contains(&(*slot as u64))).map(|(_, name)| name);
            for name in built.chain(&f.kept_names).filter(|name| !name.is_empty()) {
                *names.entry(name.clone()).or_default() += 1;
            }
        }
        names
    }
}

/// What [`Document::drop_listed_bodies`] makes of `f`: `None` when it lists none of `gone`, or is
/// left as it is.
fn without_listed(f: &Feature, gone: &BTreeSet<String>, was: &Document, model: &Model) -> Option<Listed> {
    match &f.kind {
        FeatureKind::Move { copy: false, .. } | FeatureKind::Remove { .. } | FeatureKind::Align { .. } | FeatureKind::Scale { .. } => {
            moved_without(f, gone, was, model)
        }
        FeatureKind::Move { copy: true, .. } | FeatureKind::Pattern { .. } | FeatureKind::Mirror { .. } => copied_without(f, gone, was, model),
        _ => cut_without(f, gone),
    }
}

/// `f`, which changes its bodies where they are, without those of `gone`.
fn moved_without(f: &Feature, gone: &BTreeSet<String>, was: &Document, model: &Model) -> Option<Listed> {
    let mut left = f.clone();
    let (bodies, only_listed) = match &mut left.kind {
        FeatureKind::Move { bodies, body_features, .. }
        | FeatureKind::Align { bodies, body_features, .. }
        | FeatureKind::Scale { bodies, body_features, about: None | Some(ScaleAbout::Pick { .. }), .. } => {
            let only_listed = body_features.is_empty();
            (bodies, only_listed)
        }
        FeatureKind::Remove { bodies, body_features, occurrences } => {
            let only_listed = body_features.is_empty() && occurrences.is_empty();
            (bodies, only_listed)
        }
        _ => return None,
    };
    if !drop_names(bodies, gone) {
        return None;
    }
    if bodies.is_empty() && only_listed {
        // A Move also carries constructions that are not built on its bodies: they would go back.
        let carries = matches!(&f.kind, FeatureKind::Move { carry, .. } if !carry.is_empty());
        return (!carries).then_some(Listed::Nothing);
    }
    keep_turn_point(f, &mut left, was, model)?;
    Some(Listed::Fewer(Box::new(left), Vec::new()))
}

/// `f`, which copies its bodies, without those of `gone` and without the copies it made of them.
/// What it keeps for each body (where it was picked, its frame, its copies' names) goes with it.
fn copied_without(f: &Feature, gone: &BTreeSet<String>, was: &Document, model: &Model) -> Option<Listed> {
    let mut left = f.clone();
    let (bodies, frames, placements) = match &mut left.kind {
        // Joined copies are named by the pieces they make, not by the bodies they are of.
        FeatureKind::Pattern { bodies, placements, features, faces, components, join: false, .. }
            if features.is_empty() && faces.is_empty() && components.is_empty() && !f.pattern_names_in_order =>
        {
            (bodies, None, Some(placements))
        }
        FeatureKind::Mirror { bodies, placements, features, combine: false, .. } if features.is_empty() => (bodies, None, Some(placements)),
        FeatureKind::Move { bodies, body_features, copy: true, copy_frames, .. } if body_features.is_empty() => (bodies, Some(copy_frames), None),
        _ => return None,
    };
    let count = bodies.len();
    let stay: Vec<usize> = bodies.iter().enumerate().filter(|(_, b)| !gone.contains(b.0.as_str())).map(|(i, _)| i).collect();
    if stay.len() == count || stay.is_empty() {
        return None;
    }
    if let Some(frames) = frames {
        *frames = kept_slots(frames, count, &stay)?;
    }
    if let Some(placements) = placements {
        *placements = kept_slots(placements, count, &stay)?;
    }
    *bodies = kept_slots(bodies, count, &stay)?;
    // The names are kept body by body, as many for each. The requests lack the empty ones at the end.
    let names = kept_slots(&f.body_names, count, &stay)?;
    if let FeatureKind::Pattern { body_name_template: Some(template), body_name_start, .. } = &mut left.kind {
        *body_name_start = Some(numbered_from(f, template, *body_name_start, count, &stay)?);
    }
    if f.requested_body_names.len() > f.body_names.len() {
        return None;
    }
    let mut requests = f.requested_body_names.clone();
    requests.resize(f.body_names.len(), String::new());
    left.requested_body_names = Feature::requests(&kept_slots(&requests, count, &stay)?);
    let kept: BTreeSet<&String> = names.iter().collect();
    let lost = f.body_names.iter().filter(|name| !name.is_empty() && !kept.contains(name)).cloned().collect();
    left.body_names = names;
    keep_turn_point(f, &mut left, was, model)?;
    Some(Listed::Fewer(Box::new(left), lost))
}

/// The number a Pattern that numbers its copies by `template` starts at, once only the bodies `stay`
/// of its `count` are left, for their copies to keep their names. `None` where no number does:
/// a body from the middle went, or the copies have other names than the template gives.
fn numbered_from(f: &Feature, template: &str, start: Option<u64>, count: usize, stay: &[usize]) -> Option<u64> {
    let (first, last) = (*stay.first()?, *stay.last()?);
    if last.checked_sub(first)?.checked_add(1)? != stay.len() || f.body_names.is_empty() || !f.body_names.len().is_multiple_of(count) {
        return None;
    }
    let start = start.unwrap_or(1);
    let numbered = |(slot, name): (usize, &String)| {
        let number = u64::try_from(slot).ok().and_then(|slot| start.checked_add(slot));
        number.is_some_and(|i| *name == crate::eval::numbered_copy_name(template, i))
    };
    if !f.body_names.iter().enumerate().all(numbered) {
        return None;
    }
    let before = first.checked_mul(f.body_names.len() / count)?;
    start.checked_add(u64::try_from(before).ok()?)
}

/// `f`, which takes material from the bodies it names, without those of `gone`. `None` for a
/// feature that joins, and for one that makes bodies of its own (pieces of a body it cuts apart,
/// material it keeps): it names them in the order it makes them, which a body less would shift.
fn cut_without(f: &Feature, gone: &BTreeSet<String>) -> Option<Listed> {
    let cuts = matches!(
        &f.kind,
        FeatureKind::Hole { .. }
            | FeatureKind::Extrude { operation: Operation::Cut | Operation::Intersect, .. }
            | FeatureKind::Revolve { operation: Operation::Cut | Operation::Intersect, .. }
            | FeatureKind::Loft { operation: Operation::Cut | Operation::Intersect, .. }
            | FeatureKind::Sweep { operation: Operation::Cut | Operation::Intersect, .. }
            | FeatureKind::Pipe { operation: Operation::Cut | Operation::Intersect, .. }
            | FeatureKind::SolidSweep { operation: Operation::Cut | Operation::Intersect, .. }
            | FeatureKind::Coil { operation: Operation::Cut | Operation::Intersect, .. }
            | FeatureKind::Box { operation: Operation::Cut | Operation::Intersect, .. }
            | FeatureKind::Cylinder { operation: Operation::Cut | Operation::Intersect, .. }
            | FeatureKind::Sphere { operation: Operation::Cut | Operation::Intersect, .. }
            | FeatureKind::Torus { operation: Operation::Cut | Operation::Intersect, .. }
            | FeatureKind::Cone { operation: Operation::Cut | Operation::Intersect, .. }
            | FeatureKind::Wedge { operation: Operation::Cut | Operation::Intersect, .. }
    );
    if !cuts || f.body_names.iter().chain(&f.kept_names).any(|name| !name.is_empty()) {
        return None;
    }
    let mut left = f.clone();
    let mut fewer = false;
    if let FeatureKind::Extrude { targets, target_features, .. }
    | FeatureKind::Revolve { targets, target_features, .. }
    | FeatureKind::Loft { targets, target_features, .. }
    | FeatureKind::Sweep { targets, target_features, .. }
    | FeatureKind::Pipe { targets, target_features, .. }
    | FeatureKind::SolidSweep { targets, target_features, .. }
    | FeatureKind::Coil { targets, target_features, .. } = &mut left.kind
        && drop_names(targets, gone)
    {
        // No name at all means every body.
        if targets.is_empty() && target_features.is_empty() {
            return None;
        }
        fewer = true;
    }
    let named = left.participants.len();
    left.participants.retain(|name| !gone.contains(name));
    if left.participants.len() < named {
        if left.participants.is_empty() && left.participant_features.is_empty() {
            return None;
        }
        fewer = true;
    }
    fewer.then(|| Listed::Fewer(Box::new(left), Vec::new()))
}

/// Take the names of `gone` off `bodies`. Whether there were any.
fn drop_names(bodies: &mut Vec<BodyName>, gone: &BTreeSet<String>) -> bool {
    let listed = bodies.len();
    bodies.retain(|b| !gone.contains(b.0.as_str()));
    bodies.len() < listed
}

/// Of `slots`, which holds as many entries for each of `count` bodies, one body after another,
/// those of the bodies `stay`. `None` when it can't be split so.
fn kept_slots<T: Clone>(slots: &[T], count: usize, stay: &[usize]) -> Option<Vec<T>> {
    if slots.is_empty() {
        return Some(Vec::new());
    }
    if count == 0 || !slots.len().is_multiple_of(count) {
        return None;
    }
    let per = slots.len() / count;
    let of = |i: &usize| i.checked_mul(per).and_then(|at| slots.get(at..at.checked_add(per)?));
    Some(stay.iter().filter_map(of).flatten().cloned().collect())
}

/// Give `left`, the Move `f` with fewer bodies, the offset from their centre that keeps the point
/// it turns about, when it turns about its bodies' own centre. `None` when that point can't be told.
fn keep_turn_point(f: &Feature, left: &mut Feature, was: &Document, model: &Model) -> Option<()> {
    if !matches!(&f.kind, FeatureKind::Move { follows_bodies: Some(_), .. }) {
        return Some(());
    }
    // A suppressed step changes nothing: the bodies before `f` are those after the last one that does.
    let earlier = was.features.get(..was.feature_index(f.id)?)?;
    let before = earlier.iter().rev().find(|x| !x.suppressed)?;
    // Rolled back, a feature keeps the bodies as they are at the history marker, not before `f`.
    let before = model.result(before.id).filter(|r| !r.skipped && !r.stale)?;
    let state = &before.state;
    let turned_about = |kind: &FeatureKind| crate::followed_turn_point(was, state, kind).ok().flatten().map(|(at, _)| at);
    let shift = turned_about(&f.kind)? - turned_about(&left.kind)?;
    if let FeatureKind::Move { follows_bodies: Some(offset), .. } = &mut left.kind {
        *offset = (Vec3::from(*offset) + shift).into();
    }
    Some(())
}
