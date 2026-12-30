//! A Pattern of components that takes its places from a pattern of features (#39271): the screws of a
//! row of holes. What the holes are is read from their pattern at every rebuild: the count, spacing,
//! direction and left out copies are its own, and nothing of them is kept here.

use super::{
    BTreeMap, Document, Feature, FeatureKind, HoleSpot, ModelState, PatternSlot, Result, Value, carried_once, component_in, copied_scope,
    fixed_pattern, frame_in_own, hole_spots_before_moves, motion_after, moved_in, moves_since, new_body_frame, own_copies, pattern_hole_direction,
    pattern_hole_side, pattern_members, pattern_slots, pattern_tool_positions, skipped_members,
};
use cad_values::Vec3;
use std::collections::BTreeSet;

use crate::{
    DocError, FeatureId, Mat, PatternAddress, PatternKind, PatternMember, PatternMemberIdentity, PatternMemberKey, PatternStep, StoodInHole,
};

/// The most openings looked through for the one a component sits in.
const MAX_OPENINGS: usize = 1_000_000;

/// How much farther from the axis of its hole than from another a component may be and still sit in
/// it (mm): openings on one axis are told apart by their place along it.
const SAME_AXIS: f64 = 1e-6;

fn refused(why: String) -> DocError {
    DocError::Invalid(why)
}

/// The original's address in its pattern.
fn original() -> PatternAddress {
    PatternAddress::Steps(vec![PatternStep(FeatureId::DANGLING, 0, 0)])
}

/// Whether components can take their places from `f`, a feature of `doc`; the reason when they can't.
pub fn can_follow_pattern(doc: &Document, f: &Feature) -> Result<()> {
    let name = &f.name;
    let linked = |c: u64| doc.links.keys().any(|link| *link != 0 && doc.component_within(c, *link));
    if linked(f.component) {
        return Err(refused(format!(
            "`{name}` is part of a linked design: components can only follow a pattern made in this design. Insert the design without a link to follow its patterns"
        )));
    }
    let FeatureKind::Pattern { features, pattern, faces, bodies, components, .. } = &f.kind else {
        return Err(refused(format!("`{name}` is not a pattern: pick the Rectangular or Circular Pattern that made the holes")));
    };
    let kind = match pattern {
        PatternKind::Rectangular { .. } | PatternKind::Circular { .. } => None,
        PatternKind::Path { .. } => Some("a Pattern on Path"),
        PatternKind::Follow { .. } => Some("a pattern of components"),
    };
    let kind = kind.or(if !components.is_empty() || doc.is_component_pattern(f.id) {
        Some("a pattern of components")
    } else if !bodies.is_empty() {
        Some("a pattern of bodies")
    } else if !faces.is_empty() {
        Some("a pattern of faces")
    } else {
        None
    });
    if let Some(kind) = kind {
        return Err(refused(format!("`{name}` is {kind}: components can follow a Rectangular or Circular Pattern of features")));
    }
    let nested = |id: &FeatureId| doc.feature(id.0).filter(|g| matches!(g.kind, FeatureKind::Pattern { .. } | FeatureKind::Mirror { .. }));
    if let Some(inner) = features.iter().find_map(nested) {
        return Err(refused(format!("`{name}` copies `{}`, which makes copies itself: components can't follow such a pattern yet", inner.name)));
    }
    Ok(())
}

/// The feature `id` that opening `seat` is one of, if the design still has that opening.
fn seat_source<'a>(doc: &'a Document, seat: &PatternMember) -> Result<&'a Feature> {
    let src = doc
        .feature(seat.1.0)
        .ok_or_else(|| refused("the hole these components sit in is deleted: edit this pattern and pick a pattern to follow".into()))?;
    if src.suppressed {
        return Err(refused(format!("`{}`, the hole these components sit in, is suppressed: its pattern gives them no places", src.name)));
    }
    if let (FeatureKind::Hole { points, .. }, PatternMemberKey::Stable(PatternMemberIdentity::SketchPoint { sketch, point })) = (&src.kind, &seat.2) {
        let drilled = points.as_ref().is_some_and(|p| p.sketch == *sketch && p.ids.contains(point));
        // design-only: whether the sketch still has the point the hole is drilled at.
        if !drilled || !doc.sketch(sketch.0).is_ok_and(|s| s.points.iter().any(|p| p.id == *point)) {
            return Err(refused(format!(
                "`{}` no longer has the hole these components sit in: edit this pattern and pick the pattern to follow again",
                src.name
            )));
        }
    }
    Ok(src)
}

/// The pattern that gives the components of `f` their places, and the feature their hole is made
/// by; `None` when `f` follows no pattern. An error says why it gives none now: deleted, suppressed
/// or no longer before `f`.
fn followed<'a>(doc: &'a Document, f: &Feature) -> Option<Result<(&'a Feature, &'a Feature)>> {
    let FeatureKind::Pattern { pattern: PatternKind::Follow { pattern, seat, .. }, .. } = &f.kind else { return None };
    Some(followed_by(doc, doc.feature_index(f.id), *pattern, seat))
}

fn followed_by<'a>(doc: &'a Document, at: Option<usize>, pattern: FeatureId, seat: &PatternMember) -> Result<(&'a Feature, &'a Feature)> {
    let holes = doc.feature(pattern.0).ok_or_else(|| {
        refused("the pattern these components follow is deleted: edit this pattern and pick another one, or delete it with its copies".into())
    })?;
    can_follow_pattern(doc, holes)?;
    if holes.suppressed {
        return Err(refused(format!(
            "`{}`, the pattern these components follow, is suppressed: the copies are hidden until it is unsuppressed",
            holes.name
        )));
    }
    let from = doc.feature_index(holes.id);
    if from.zip(at).is_some_and(|(from, at)| from >= at) || from.zip(doc.marker).is_some_and(|(from, marker)| from >= marker) {
        return Err(refused(format!(
            "`{}`, the pattern these components follow, comes later in the timeline: move this pattern after it",
            holes.name
        )));
    }
    let src = seat_source(doc, seat)?;
    if !matches!(&holes.kind, FeatureKind::Pattern { features, .. } if features.contains(&seat.1)) {
        return Err(refused(format!(
            "`{}` no longer copies `{}`, the hole these components sit in: edit this pattern and pick the pattern to follow again",
            holes.name, src.name
        )));
    }
    Ok((holes, src))
}

impl Document {
    /// Why the pattern the components of `f` follow gives them no places now. `None` when it does, and
    /// for a feature that follows none.
    pub fn followed_pattern_problem(&self, f: &Feature) -> Option<String> {
        followed(self, f)?.err().map(|why| why.to_string())
    }

    /// The placements Pattern `f` copies from that wait for their hole (#39271): the pattern they follow
    /// leaves out the hole they sit in, so they are not shown, and the other holes have copies.
    pub(crate) fn waiting_pattern_seeds(&self, f: &Feature) -> Vec<u64> {
        let FeatureKind::Pattern { pattern: PatternKind::Follow { waiting: true, .. }, components, seeds, occurrences, .. } = &f.kind else {
            return Vec::new();
        };
        (0..components.len())
            .filter_map(|listing| self.pattern_seed_at(components, seeds, listing))
            .map(|o| o.id)
            // One of its own copies stands in for a placement that is gone.
            .filter(|id| !occurrences.contains(id))
            .collect()
    }
}

/// The openings of source `src` made by opening `key` that pattern `holes` has now: each one's address
/// and the transform that takes the original there, in the frame of the pattern's component.
fn instances(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &ModelState,
    holes: &Feature,
    src: FeatureId,
    key: &PatternMemberKey,
) -> Result<Vec<(PatternAddress, Mat)>> {
    let FeatureKind::Pattern { pattern, .. } = &holes.kind else { return Ok(Vec::new()) };
    let slots = pattern_slots(vals, &own_copies(doc, vals, st, holes)?, Some(pattern), FeatureId::DANGLING, false)?;
    let left_out: BTreeSet<&PatternAddress> = skipped_members(pattern).iter().filter(|m| m.1 == src && m.2 == *key).map(|m| &m.0).collect();
    let copies = slots.iter().filter_map(|slot: &PatternSlot| Some((slot.address(0), slot.transform?)));
    Ok(std::iter::once((original(), crate::IDENTITY)).chain(copies).filter(|(address, _)| !left_out.contains(address)).collect())
}

/// Where a followed pattern is, in the frame of the component of the pattern that follows it.
struct Frame {
    /// The frame its copies' transforms are in: that of its component, and what the Moves and body transfers
    /// after it did to the body.
    copies: Mat,
    /// What those Moves did where the copies are found on the moved body already, so `copies` leaves it out.
    body: Mat,
}

impl Frame {
    /// The transform that takes the original as the pattern found it to the hole that `address` puts it in.
    fn hole(&self, address: &Mat) -> Mat {
        crate::mat_mul(&self.copies, &crate::mat_mul(address, &self.body))
    }
}

/// The [`Frame`] of pattern `holes` in component `own`'s frame, with its component at `placement` (its
/// first when empty).
fn frame(doc: &Document, st: &ModelState, holes: &Feature, placement: &[u64], own: u64) -> Result<Frame> {
    let FeatureKind::Pattern { pattern, .. } = &holes.kind else {
        return Ok(Frame { copies: crate::IDENTITY, body: crate::IDENTITY });
    };
    let from = doc.feature_index(holes.id).unwrap_or(0);
    let until = doc.marker.unwrap_or(doc.features.len());
    let bodies = copied_scope(doc, st, holes, 0);
    let on = |name: &str| bodies.is_empty() || bodies.iter().any(|b| b == "*" || b == name);
    let later = || doc.features.iter().take(until).skip(from.saturating_add(1)).filter(|g| !g.suppressed);
    let mut carried: Option<(Mat, u64)> = None;
    for step in later() {
        if let FeatureKind::BodyTransfer { bodies: moved, to, transform, .. } = &step.kind
            && moved.iter().any(|b| on(b.as_ref()))
        {
            carried = Some((carried.map_or(*transform, |(m, _)| crate::mat_mul(transform, &m)), *to));
        }
    }
    let placed = |component: u64| -> Result<Option<Mat>> {
        if placement.is_empty() || component != holes.component {
            return Ok(component_in(doc, own, component));
        }
        let leads_there = doc.stored_path_placement(placement).is_some_and(|(c, _)| c == component);
        let at = leads_there.then(|| frame_in_own(doc, own, placement)).flatten();
        at.map(Some).ok_or_else(|| {
            refused(format!(
                "the placement of `{}` these components sit in is gone: edit this pattern and pick the pattern to follow again",
                holes.name
            ))
        })
    };
    let (motion, component) = match carried {
        Some((transform, to)) => {
            if later().any(|g| st.moved.get(&g.id).is_some_and(|r| r.bodies.iter().any(|b| on(b)))) {
                return Err(refused(format!(
                    "the body of `{}` was moved after its pattern and also put into another component: components can't follow it there yet",
                    holes.name
                )));
            }
            (Some(transform), to)
        }
        None => (motion_after(doc, st, holes, holes.component, from, None), holes.component),
    };
    // A pattern along or about model geometry is found where the Moves took that geometry.
    let (motion, body) = if carried.is_none() && !fixed_pattern(pattern) { (None, motion) } else { (motion, None) };
    let copies = match (placed(component)?, motion) {
        (Some(at), Some(motion)) => crate::mat_mul(&at, &motion),
        (at, motion) => at.or(motion).unwrap_or(crate::IDENTITY),
    };
    Ok(Frame { copies, body: body.unwrap_or(crate::IDENTITY) })
}

/// `m` of the frame `at` as it acts in the frame `at` is in.
fn out_of(m: &Mat, at: &Mat) -> Result<Mat> {
    if *at == crate::IDENTITY {
        return Ok(*m);
    }
    moved_in(m, &inverse(at)?)
}

fn inverse(m: &Mat) -> Result<Mat> {
    crate::mat_inverse(m).ok_or_else(|| refused("a placement the copies are made through is singular".into()))
}

/// What a pattern of components that follows another places now.
pub(super) struct Follow {
    /// The kind the feature keeps: the holes that have a copy, in the order of the pattern followed, and
    /// where the components and their own hole are now.
    pub(super) kind: PatternKind,
    /// The copies' transforms from the placement copied, once `moved` has moved it, in the frame of the
    /// feature's component.
    pub(super) mats: Vec<Mat>,
    /// How the hole the components sit in moved since the last rebuild, in the same frame, and the placements
    /// that go with it.
    pub(super) moved: Option<(Mat, BTreeSet<u64>)>,
}

/// The components a [`PatternKind::Follow`] places: its feature's `components` and `seeds`.
#[derive(Clone, Copy, Default)]
pub(super) struct Parts<'a> {
    pub(super) components: &'a [u64],
    pub(super) seeds: &'a [u64],
}

impl<'a> Parts<'a> {
    pub(super) fn of(f: Option<&'a Feature>) -> Self {
        match f.map(|f| &f.kind) {
            Some(FeatureKind::Pattern { components, seeds, .. }) => Self { components, seeds },
            _ => Self::default(),
        }
    }

    /// The placement copied for each listed component, with where it is in component `own`'s frame.
    fn placed(self, doc: &'a Document, own: u64) -> Vec<Option<(&'a crate::Occurrence, Mat)>> {
        (0..self.components.len())
            .map(|listing| {
                let seed = doc.pattern_seed_at(self.components, self.seeds, listing)?;
                Some((seed, component_in(doc, own, seed.parent).map_or(seed.transform, |m| crate::mat_mul(&m, &seed.transform))))
            })
            .collect()
    }
}

/// The placements joined to `seed` by a chain of joints, itself included.
fn joined_to(doc: &Document, seed: u64) -> BTreeSet<u64> {
    let mut chain = BTreeSet::from([seed]);
    // Each pass adds the next links of the chain: it ends after as many as there are joints.
    loop {
        let before = chain.len();
        for joint in doc.assembly.joints.iter().filter(|j| !j.suppressed) {
            let ends = [joint.a.occurrence, joint.b.occurrence];
            if ends.iter().any(|end| *end != 0 && chain.contains(end)) {
                chain.extend(ends);
            }
        }
        if chain.len() == before {
            return chain;
        }
    }
}

/// The placements that go with `seed` when the hole it sits in moves: itself, and the ones only joined to it.
/// One joined to the part with the holes, by whatever chain, goes alone: the joints take the others along. Empty
/// for one inside an assembly that a joint places, which goes with that.
fn goes_along(doc: &Document, seed: u64, holder: &[u64]) -> BTreeSet<u64> {
    let path = doc.occurrence_path(seed).unwrap_or_default();
    let above: BTreeSet<u64> = path.iter().copied().filter(|id| *id != seed).collect();
    if doc.assembly.joints.iter().any(|j| !j.suppressed && (above.contains(&j.a.occurrence) || above.contains(&j.b.occurrence))) {
        return BTreeSet::new();
    }
    let chain = joined_to(doc, seed);
    if chain.contains(&0) || holder.iter().any(|id| chain.contains(id)) { BTreeSet::from([seed]) } else { chain }
}

/// The occurrences that place the holes of pattern `holes`, with its component at `placement`.
fn holder(doc: &Document, holes: &Feature, placement: &[u64]) -> Vec<u64> {
    if placement.is_empty() { doc.first_path(holes.component) } else { placement.to_vec() }
}

/// The grounded placement that keeps `along`, the ones that go with a hole, where they are. Joined to the part
/// with the holes, the joints decide.
fn grounded<'a>(doc: &'a Document, along: &BTreeSet<u64>, holder: &[u64]) -> Option<&'a crate::Occurrence> {
    let held = doc.occurrences.iter().find(|o| o.grounded && along.contains(&o.id))?;
    let chain = joined_to(doc, held.id);
    (!chain.contains(&0) && !holder.iter().any(|id| chain.contains(id))).then_some(held)
}

/// What the fingerprint of `f` holds in place of where its components stood in their hole: nothing, so a part
/// that is moved does not build the features after `f` again, but for a grounded one, which can't go along.
pub(super) fn fingerprinted(doc: &Document, f: &Feature) -> Option<(Feature, Option<String>)> {
    // Asked of every feature at every evaluation: only such a pattern is copied, never an import or a mesh.
    let FeatureKind::Pattern { pattern: PatternKind::Follow { pattern, placement, stood, .. }, .. } = &f.kind else { return None };
    let mut light = f.clone();
    if let FeatureKind::Pattern { pattern: PatternKind::Follow { stood, .. }, .. } = &mut light.kind {
        *stood = None;
    }
    let holes = doc.feature(pattern.0);
    let holder = holes.map(|holes| holder(doc, holes, placement)).unwrap_or_default();
    let parts = Parts::of(Some(f)).placed(doc, f.component);
    let held = parts.iter().flatten().any(|(seed, _)| grounded(doc, &goes_along(doc, seed.id, &holder), &holder).is_some());
    let places = held.then(|| {
        let at = holes.and_then(|holes| match placement.as_slice() {
            [] => component_in(doc, f.component, holes.component),
            path => frame_in_own(doc, f.component, path),
        });
        let parts: Vec<&Mat> = parts.iter().flatten().map(|(_, at)| at).collect();
        format!("{at:?} {parts:?} {stood:?}")
    });
    Some((light, places))
}

/// The places pattern kind `kind`, a [`PatternKind::Follow`] of component `own`, gives its components `parts`.
pub(super) fn follow(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &ModelState,
    own: u64,
    kind: &PatternKind,
    parts: Parts<'_>,
) -> Result<Follow> {
    let PatternKind::Follow { pattern, seat, placement, at, stood, .. } = kind else {
        return Err(refused("this pattern follows no other".into()));
    };
    let (holes, src) = followed_by(doc, None, *pattern, seat)?;
    if !openings(doc, vals, st, holes, Some(seat.1))?.iter().any(|opening| opening.key == seat.2) {
        return Err(refused(format!(
            "`{}` no longer has the hole these components sit in: edit this pattern and pick the pattern to follow again",
            src.name
        )));
    }
    let here = instances(doc, vals, st, holes, seat.1, &seat.2)?;
    let frame = frame(doc, st, holes, placement, own)?;
    let same = |a: &Mat, b: &Mat| a.iter().flatten().zip(b.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-12);
    let now = here.iter().find(|(address, _)| *address == seat.0).map(|(_, m)| *m);
    // The hole as it was when the components were last placed in it, as it is now.
    let sits = now.unwrap_or(*at);
    let hole = frame.hole(&sits);
    let placed = parts.placed(doc, own);
    let was = stood.as_ref().filter(|was| !same(&hole, &was.hole));
    let moved = was.map(|was| Ok::<_, DocError>((crate::mat_mul(&hole, &inverse(&was.hole)?), was))).transpose()?;
    let moved = moved.map(|(by, was)| {
        let holder = holder(doc, holes, placement);
        let mut along = BTreeSet::new();
        for (listing, (seed, at)) in placed.iter().enumerate().filter_map(|(listing, part)| Some((listing, part.as_ref()?))) {
            // One that is elsewhere already was taken along: by its joints, by another pattern that copies it, or
            // in the same move as the part with the holes.
            let stayed = was.parts.get(listing).copied().flatten().is_some_and(|was| !crate::joints::placement_moved(&was, at));
            if stayed {
                along.extend(goes_along(doc, seed.id, &holder));
            }
        }
        match grounded(doc, &along, &holder) {
            Some(held) => Err(refused(format!(
                "`{}` is grounded, so it can't go with the hole of `{}` it sits in: unground it, or move it there",
                held.name, holes.name
            ))),
            None => Ok((by, along)),
        }
    });
    let moved = moved.transpose()?;
    let stood = StoodInHole {
        hole: if let (None, Some(was)) = (&moved, stood) { was.hole } else { hole },
        parts: placed
            .iter()
            .enumerate()
            .map(|(listing, part)| {
                let (seed, at) = part.as_ref()?;
                let was = stood.as_ref().and_then(|was| was.parts.get(listing).copied().flatten());
                match &moved {
                    Some((by, along)) if along.contains(&seed.id) => Some(crate::mat_mul(by, at)),
                    _ => Some(was.filter(|was| !crate::joints::placement_moved(was, at)).unwrap_or(*at)),
                }
            })
            .collect(),
    };
    let from_seat = inverse(&sits)?;
    let mut holes_left = Vec::with_capacity(here.len());
    let mut mats = Vec::with_capacity(here.len());
    for (address, m) in here.into_iter().filter(|(address, _)| *address != seat.0) {
        let step = if from_seat == crate::IDENTITY { m } else { crate::mat_mul(&m, &from_seat) };
        mats.push(out_of(&step, &frame.copies)?);
        holes_left.push(address);
    }
    if mats.iter().chain(moved.as_ref().map(|(by, _)| by)).any(|m| m.iter().flatten().any(|x| !x.is_finite())) {
        return Err(refused("a placement of the pattern these components follow is not finite".into()));
    }
    Ok(Follow {
        kind: PatternKind::Follow {
            pattern: *pattern,
            seat: seat.clone(),
            placement: placement.clone(),
            at: if same(&sits, at) { *at } else { sits },
            holes: holes_left,
            waiting: now.is_none(),
            stood: Some(Box::new(stood)),
        },
        mats,
        moved,
    })
}

/// An opening of a followed pattern's source: which one it is, a point of it and its axis, in the frame
/// of the pattern's component, where the pattern copies it from.
struct Opening {
    source: FeatureId,
    key: PatternMemberKey,
    at: Vec3,
    axis: Vec3,
}

/// The openings of the features `holes` copies, or of the one feature `of`.
fn openings(doc: &Document, vals: &BTreeMap<String, Value>, st: &ModelState, holes: &Feature, of: Option<FeatureId>) -> Result<Vec<Opening>> {
    let FeatureKind::Pattern { features, .. } = &holes.kind else { return Ok(Vec::new()) };
    let own = holes.component;
    let top = doc.feature_index(holes.id);
    let mut out = Vec::new();
    let wanted = features.iter().filter(|id| of.is_none_or(|of| of == **id));
    for src in wanted.filter_map(|id| doc.feature(id.0)).filter(|g| !g.suppressed && !matches!(g.kind, FeatureKind::Sketch { .. })) {
        let source = FeatureId(src.id);
        let carry = carried_once(vals, st, src, moves_since(doc, st, src, own, top)).unwrap_or(crate::IDENTITY);
        let mut add = |index: usize, key: Option<PatternMemberKey>, at: Vec3, axis: Vec3| {
            let key = key.unwrap_or(PatternMemberKey::Index(index));
            out.push(Opening { source, key, at: crate::apply_point(&carry, at), axis: crate::apply_vector(&carry, axis) });
        };
        if matches!(src.kind, FeatureKind::Hole { .. }) {
            let keys = pattern_members::hole_keys(st, src);
            let (spots, dir): (Vec<HoleSpot<'_>>, Vec3) = hole_spots_before_moves(doc, vals, st, src, own, top)?;
            let axis = pattern_hole_direction(st, src, &crate::IDENTITY, &spots, dir, pattern_hole_side(st, src))?;
            for (index, spot) in spots.iter().enumerate() {
                add(index, keys.get(index).cloned().flatten(), spot.at, axis);
            }
        } else {
            let frame = new_body_frame(doc, own, src).unwrap_or(crate::IDENTITY);
            for (index, (key, ends)) in pattern_tool_positions(doc, vals, st, own, src, None, top)?.into_iter().enumerate() {
                let [a, b] = ends.map(|p| crate::apply_point(&frame, p));
                add(index, key, (a + b) * 0.5, b - a);
            }
        }
    }
    Ok(out)
}

/// The middle of component `component`'s own bodies in its frame, by their exact bounds; its origin
/// when it has none that can be measured.
fn middle(doc: &Document, st: &ModelState, component: u64) -> Vec3 {
    let mut bounds = solidcraft_geom::Aabb3::EMPTY;
    for body in st.bodies.iter().filter(|b| !b.envelope && doc.model_body_component(b) == component) {
        if let Ok(own) = body.body.exact_bounds() {
            let at = doc.model_body_offset(body).copied().unwrap_or(crate::IDENTITY);
            bounds = bounds.union(&own.image_bounds(|p| crate::apply_point(&at, p)));
        }
    }
    if bounds.is_empty() || !bounds.center().is_finite() { Vec3::ZERO } else { bounds.center() }
}

/// The [`PatternKind::Follow`] that places `components`, copied from the placements `seeds` name
/// ([`Document::pattern_seed_at`]), as pattern `id` places its holes: the components sit in the hole
/// whose axis is nearest. `own`: the component the new pattern belongs to. Refused with the reason when
/// the pattern can't be followed, or when the components sit in different holes.
pub fn follow_pattern(doc: &Document, st: &ModelState, own: u64, id: FeatureId, components: &[u64], seeds: &[u64]) -> Result<PatternKind> {
    let vals = doc.evaluation_values();
    let holes = doc.feature(id.0).ok_or_else(|| DocError::Unknown(format!("pattern {id}")))?;
    can_follow_pattern(doc, holes)?;
    if holes.suppressed || doc.feature_index(holes.id).zip(doc.marker).is_some_and(|(at, marker)| at >= marker) {
        return Err(refused(format!("`{}` is suppressed or rolled back: it has no holes to place components in", holes.name)));
    }
    let openings = openings(doc, &vals, st, holes, None)?;
    let first = Vec::new();
    let mut placements: Vec<Vec<u64>> = match holes.component {
        0 => vec![first],
        c => doc.component_placement_paths(c).filter(|paths| !paths.is_empty()).unwrap_or_else(|| vec![first]),
    };
    // The first placement stands for the component itself, and needs no path to be found again.
    let front = doc.first_path(holes.component);
    if let Some(path) = placements.iter_mut().find(|path| **path == front) {
        path.clear();
    }
    let mut frames = Vec::with_capacity(placements.len());
    for path in placements {
        let at = frame(doc, st, holes, &path, own)?.copies;
        frames.push((path, at));
    }
    let mut places = Vec::new();
    for (k, opening) in openings.iter().enumerate() {
        for (address, m) in instances(doc, &vals, st, holes, opening.source, &opening.key)? {
            if places.len().saturating_mul(frames.len()) >= MAX_OPENINGS {
                return Err(refused(format!("`{}` has too many holes to follow", holes.name)));
            }
            places.push((k, address, m));
        }
    }
    // How far `p`, a component's middle, is from the axis of each hole, and the hole's point.
    let near = |p: Vec3| {
        let mut out = Vec::with_capacity(places.len().saturating_mul(frames.len()));
        for (at, (_, frame)) in frames.iter().enumerate() {
            for (k, (index, _, m)) in places.iter().enumerate() {
                let Some(opening) = openings.get(*index) else { continue };
                let m = crate::mat_mul(frame, m);
                let spot = crate::apply_point(&m, opening.at);
                let off = cad_geom::vec_geom::line_point_distance(spot, crate::apply_vector(&m, opening.axis), p);
                out.push(((at, k), off, spot));
            }
        }
        out
    };
    let mut seat: Option<(usize, usize)> = None;
    for listing in 0..components.len() {
        let Some(seed) = doc.pattern_seed_at(components, seeds, listing) else {
            return Err(refused("a component to place in the holes has no placement".into()));
        };
        let at = component_in(doc, own, seed.parent).map_or(seed.transform, |m| crate::mat_mul(&m, &seed.transform));
        let p = crate::apply_point(&at, middle(doc, st, seed.component));
        let distances = near(p);
        let nearest = distances.iter().map(|(_, off, _)| *off).filter(|off| off.is_finite()).min_by(f64::total_cmp);
        let Some(nearest) = nearest else {
            return Err(refused(format!("`{}` has no hole that components can be placed in", holes.name)));
        };
        let on_axis = |off: f64| off <= nearest + SAME_AXIS;
        match seat {
            None => {
                let on_it = distances.iter().filter(|(_, off, _)| on_axis(*off)).map(|(place, _, spot)| (*place, *spot));
                seat = cad_geom::vec_geom::nearest_point(on_it, p);
            }
            Some(seat) if distances.iter().any(|(place, off, _)| *place == seat && on_axis(*off)) => {}
            Some(_) => {
                return Err(refused(
                    "the components sit in different holes: pick the ones in one hole, and make a pattern of their own for the others".into(),
                ));
            }
        }
    }
    let found = seat.and_then(|(at, k)| {
        let (index, address, m) = places.get(k)?;
        Some((frames.get(at)?.0.clone(), openings.get(*index)?, address.clone(), *m))
    });
    let Some((placement, opening, address, at)) = found else {
        return Err(refused("pick the components to place in the holes".into()));
    };
    Ok(PatternKind::Follow {
        pattern: id,
        seat: Box::new(PatternMember(address, opening.source, opening.key.clone())),
        placement,
        at,
        holes: Vec::new(),
        waiting: false,
        stood: None,
    })
}
