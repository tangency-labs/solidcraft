//! A Pattern of components that takes its places from a pattern of features (#39271): the screws of a
//! row of holes. What the holes are is read from their pattern at every rebuild: the count, spacing,
//! direction and left out copies are its own, and nothing of them is kept here. The pattern may be one of a
//! linked design (`eval_linked_patterns.rs`, #44337): then it is as the link last read it.

use super::linked_patterns::{LinkedHole, LinkedPattern, component_here, link_of, linked_pattern, place};
use super::{
    BTreeMap, Document, Feature, FeatureKind, HoleSpot, ModelState, PatternSlot, Result, Value, carried_once, component_in, copied_scope,
    fixed_pattern, frame_in_own, hole_spots_before_moves, looped_copies, motion_after, moved_in, moves_since, new_body_frame, pattern_hole_direction,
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

/// Where a Pattern of features laid out along or about model geometry placed its copies, in the frame
/// of its component, when it was made: a path along an edge a later fillet takes away is not found
/// again, and one of a body moved since is elsewhere (#44337).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PatternPlaces {
    /// Every copy's transform, also those of the copies left out.
    mats: Vec<Mat>,
    /// The copies left out: excluded, or back on the original of a closed path.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    left_out: Vec<PatternAddress>,
}

impl PatternPlaces {
    pub(super) fn new(mats: &[Mat], pattern: &PatternKind) -> Self {
        PatternPlaces { mats: mats.to_vec(), left_out: pattern.skips().to_vec() }
    }
}

pub(super) fn refused(why: String) -> DocError {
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
            "`{name}` is part of a linked design: pick one of its patterns by the hole it made, or by its name and the linked part"
        )));
    }
    let FeatureKind::Pattern { features, pattern, faces, bodies, components, .. } = &f.kind else {
        return Err(refused(format!("`{name}` is not a pattern: pick the pattern that made the holes")));
    };
    let kind = match pattern {
        PatternKind::Rectangular { .. } | PatternKind::Circular { .. } | PatternKind::Path { .. } => None,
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
        return Err(refused(format!("`{name}` is {kind}: components can follow a pattern of features")));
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

/// The pattern that gives components their places: one of this design, or one of a design it links (#44337).
enum Followed<'a> {
    Here(&'a Feature),
    Linked {
        /// The component of the link, its record, and the feature that holds the bodies.
        top: u64,
        link: &'a crate::DesignLink,
        import: &'a Feature,
        pattern: &'a LinkedPattern,
    },
}

impl Followed<'_> {
    fn name(&self) -> &str {
        match self {
            Followed::Here(holes) => &holes.name,
            Followed::Linked { pattern, .. } => &pattern.name,
        }
    }

    /// The component of this design its openings were made in.
    fn component(&self) -> u64 {
        match self {
            Followed::Here(holes) => holes.component,
            Followed::Linked { top, link, import, pattern } => component_here(*top, link, pattern).unwrap_or(import.component),
        }
    }

    /// The component of this design its openings are in, and what puts them there.
    fn place(&self, doc: &Document, st: &ModelState) -> Result<Carried> {
        match self {
            Followed::Here(holes) => carried(doc, st, holes),
            Followed::Linked { top, link, import, pattern } => {
                let (component, frame) = place(doc, st, *top, link, import, pattern)?;
                Ok(Carried { places: Some(frame), body: None, component })
            }
        }
    }

    /// Its openings; for one of this design only those of feature `of`, when given.
    fn openings(&self, doc: &Document, vals: &BTreeMap<String, Value>, st: &ModelState, of: Option<u64>) -> Result<Vec<Opening>> {
        match self {
            Followed::Here(holes) => openings(doc, vals, st, holes, of),
            Followed::Linked { pattern, .. } => Ok(pattern.openings()),
        }
    }

    /// [`instances`] of opening `key` of feature `source`.
    fn instances(
        &self,
        doc: &Document,
        vals: &BTreeMap<String, Value>,
        st: &ModelState,
        source: u64,
        key: &PatternMemberKey,
    ) -> Result<Vec<(PatternAddress, Mat)>> {
        match self {
            Followed::Here(holes) => instances(doc, vals, st, holes, FeatureId(source), key),
            Followed::Linked { pattern, .. } => Ok(pattern.instances(source, key)),
        }
    }

    /// The [`Frame`] of its openings in component `own`'s frame, at `placement` of their component (its first
    /// when empty).
    fn frame(&self, doc: &Document, st: &ModelState, placement: &[u64], own: u64) -> Result<Frame> {
        let Carried { places: motion, body, component } = self.place(doc, st)?;
        let placed = match self {
            // A body put into another component since is in that one's first placement.
            Followed::Here(holes) if component != holes.component => component_in(doc, own, component),
            _ if placement.is_empty() => component_in(doc, own, component),
            _ => {
                let leads_there = doc.stored_path_placement(placement).is_some_and(|(c, _)| c == component);
                let at = leads_there.then(|| frame_in_own(doc, own, placement)).flatten();
                Some(at.ok_or_else(|| {
                    refused(format!(
                        "the placement of `{}` these components sit in is gone: edit this pattern and pick the pattern to follow again",
                        self.name()
                    ))
                })?)
            }
        };
        let copies = match (placed, motion) {
            (Some(at), Some(motion)) => crate::mat_mul(&at, &motion),
            (at, motion) => at.or(motion).unwrap_or(crate::IDENTITY),
        };
        Ok(Frame { copies, body: body.unwrap_or(crate::IDENTITY) })
    }
}

/// The pattern that gives the components of `f` their places; `None` when `f` follows no pattern. An error says
/// why it gives none now: deleted, suppressed or no longer before `f`.
fn followed<'a>(doc: &'a Document, f: &Feature) -> Option<Result<Followed<'a>>> {
    let FeatureKind::Pattern { pattern: PatternKind::Follow { pattern, seat, linked, .. }, .. } = &f.kind else { return None };
    Some(followed_by(doc, doc.feature_index(f.id), *pattern, seat, linked.as_deref()))
}

/// `pattern` is the pattern itself, or for one of a linked design (`linked`) the feature that holds its bodies.
fn followed_by<'a>(
    doc: &'a Document,
    at: Option<usize>,
    pattern: FeatureId,
    seat: &PatternMember,
    linked: Option<&LinkedHole>,
) -> Result<Followed<'a>> {
    let holes = doc.feature(pattern.0).ok_or_else(|| {
        refused(match linked {
            Some(hole) => format!(
                "the linked part with `{}`, the pattern these components follow, is deleted or its link is broken: edit this pattern and pick another one, or delete it with its copies",
                hole.name
            ),
            None => "the pattern these components follow is deleted: edit this pattern and pick another one, or delete it with its copies".into(),
        })
    })?;
    if linked.is_none() {
        can_follow_pattern(doc, holes)?;
    }
    if holes.suppressed {
        let what = if linked.is_some() { "with the holes these components sit in" } else { "the pattern these components follow" };
        return Err(refused(format!("`{}`, {what}, is suppressed: the copies are hidden until it is unsuppressed", holes.name)));
    }
    if let Some(hole) = linked {
        let pattern = linked_pattern(doc, holes.id, hole)?;
        let (top, link) = link_of(doc, holes.id).ok_or_else(|| refused(format!("`{}` holds no linked design", holes.name)))?;
        return Ok(Followed::Linked { top, link, import: holes, pattern });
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
    Ok(Followed::Here(holes))
}

impl Document {
    /// Why the pattern the components of `f` follow gives them no places now. `None` when it does, and
    /// for a feature that follows none.
    pub fn followed_pattern_problem(&self, f: &Feature) -> Option<String> {
        followed(self, f)?.err().map(|why| why.to_string())
    }

    /// The pattern that made the face named `name` of a body of component `component`, for components to follow
    /// (#44337): the wall of a hole it copied, or of the hole that it and no other pattern copies. `at`: a point
    /// of the face in that component's frame ([`Self::pattern_of_linked_face`]).
    pub fn pattern_of_hole(&self, name: &str, component: u64, at: Vec3) -> Option<HolePattern> {
        if let Some(linked) = self.pattern_of_linked_face(name, component, at) {
            return Some(linked.hole_pattern());
        }
        let made_by = FeatureId(crate::persistent_name::FaceName::parse(name).ok()?.feature()?.0);
        let gives_places = |f: &&Feature| !f.suppressed && can_follow_pattern(self, f).is_ok();
        if self.feature(made_by.0).as_ref().is_some_and(gives_places) {
            return Some(HolePattern::Here(made_by));
        }
        let copies = |f: &&Feature| matches!(&f.kind, FeatureKind::Pattern { features, .. } if features.contains(&made_by));
        let mut patterns = self.features.iter().filter(copies).filter(gives_places);
        match (patterns.next(), patterns.next()) {
            (Some(only), None) => Some(HolePattern::Here(FeatureId(only.id))),
            _ => None,
        }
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
pub(super) fn instances(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &ModelState,
    holes: &Feature,
    src: FeatureId,
    key: &PatternMemberKey,
) -> Result<Vec<(PatternAddress, Mat)>> {
    let FeatureKind::Pattern { pattern, .. } = &holes.kind else { return Ok(Vec::new()) };
    let worked_out;
    let places = match st.pattern_places.get(&holes.id) {
        Some(places) => places.as_ref(),
        None => {
            let (mats, looped) = looped_copies(doc, vals, st, holes)?;
            worked_out = PatternPlaces::new(&mats, looped.as_ref().map_or(pattern, |(kept, _)| kept));
            &worked_out
        }
    };
    let slots = pattern_slots(vals, &places.mats, Some(pattern), FeatureId::DANGLING, true)?;
    let members = skipped_members(pattern).iter().filter(|m| m.1 == src && m.2 == *key).map(|m| &m.0);
    let left_out: BTreeSet<&PatternAddress> = places.left_out.iter().chain(members).collect();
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

/// What the Moves and body transfers after a pattern did to the body with its openings.
pub(super) struct Carried {
    /// What they did to the places the pattern gives.
    pub(super) places: Option<Mat>,
    /// What Moves did where those places are found on the moved body already.
    body: Option<Mat>,
    /// The component that body is in now.
    pub(super) component: u64,
}

pub(super) fn carried(doc: &Document, st: &ModelState, holes: &Feature) -> Result<Carried> {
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
    // Without a record of its places, a pattern along or about model geometry is found where the Moves
    // took that geometry.
    let at_its_place = st.pattern_places.contains_key(&holes.id)
        || matches!(&holes.kind, FeatureKind::Pattern { pattern, .. } if fixed_pattern(pattern) || matches!(pattern, PatternKind::Path { path_body: None, .. }));
    let moves = || motion_after(doc, st, holes, holes.component, from, None);
    Ok(match carried {
        Some((transform, to)) => {
            if later().any(|g| st.moved.get(&g.id).is_some_and(|r| r.bodies.iter().any(|b| on(b)))) {
                return Err(refused(format!(
                    "the body of `{}` was moved after its pattern and also put into another component: components can't follow it there yet",
                    holes.name
                )));
            }
            Carried { places: Some(transform), body: None, component: to }
        }
        None if at_its_place => Carried { places: moves(), body: None, component: holes.component },
        None => Carried { places: None, body: moves(), component: holes.component },
    })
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
fn holder(doc: &Document, holes: &Followed<'_>, placement: &[u64]) -> Vec<u64> {
    if placement.is_empty() { doc.first_path(holes.component()) } else { placement.to_vec() }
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
    let mut light = f.clone();
    let FeatureKind::Pattern { pattern: PatternKind::Follow { pattern, seat, linked, placement, stood, .. }, .. } = &mut light.kind else {
        return None;
    };
    let stood = stood.take();
    let holes = followed_by(doc, None, *pattern, seat, linked.as_deref()).ok();
    let holder = holes.as_ref().map(|holes| holder(doc, holes, placement)).unwrap_or_default();
    let parts = Parts::of(Some(f)).placed(doc, f.component);
    let held = parts.iter().flatten().any(|(seed, _)| grounded(doc, &goes_along(doc, seed.id, &holder), &holder).is_some());
    let places = held.then(|| {
        let at = holes.as_ref().and_then(|holes| match placement.as_slice() {
            [] => component_in(doc, f.component, holes.component()),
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
    let PatternKind::Follow { pattern, seat, linked, placement, at, stood, .. } = kind else {
        return Err(refused("this pattern follows no other".into()));
    };
    let holes = followed_by(doc, None, *pattern, seat, linked.as_deref())?;
    let (source, key) = linked.as_ref().map_or((seat.1.0, &seat.2), |hole| (hole.source, &hole.key));
    if !holes.openings(doc, vals, st, Some(source))?.iter().any(|opening| opening.source == source && opening.key == *key) {
        return Err(refused(format!(
            "`{}` no longer has the hole these components sit in: edit this pattern and pick the pattern to follow again",
            doc.feature(source).filter(|_| linked.is_none()).map_or(holes.name(), |src| &src.name)
        )));
    }
    let here = holes.instances(doc, vals, st, source, key)?;
    let frame = holes.frame(doc, st, placement, own)?;
    let same = |a: &Mat, b: &Mat| a.iter().flatten().zip(b.iter().flatten()).all(|(a, b)| (a - b).abs() < 1e-12);
    let now = here.iter().find(|(address, _)| *address == seat.0).map(|(_, m)| *m);
    // The hole as it was when the components were last placed in it, as it is now.
    let sits = now.unwrap_or(*at);
    let hole = frame.hole(&sits);
    let placed = parts.placed(doc, own);
    let was = stood.as_ref().filter(|was| !same(&hole, &was.hole));
    let moved = was.map(|was| Ok::<_, DocError>((crate::mat_mul(&hole, &inverse(&was.hole)?), was))).transpose()?;
    let moved = moved.map(|(by, was)| {
        let holder = holder(doc, &holes, placement);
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
                held.name,
                holes.name()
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
            // Under the name it has now, for the message once it is gone.
            linked: linked.clone().map(|hole| Box::new(LinkedHole { name: holes.name().to_string(), ..*hole })),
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
pub(super) struct Opening {
    /// The feature that makes it.
    pub(super) source: u64,
    pub(super) key: PatternMemberKey,
    pub(super) at: Vec3,
    pub(super) axis: Vec3,
}

/// The openings of the features `holes` copies, or of the one feature `of`.
pub(super) fn openings(doc: &Document, vals: &BTreeMap<String, Value>, st: &ModelState, holes: &Feature, of: Option<u64>) -> Result<Vec<Opening>> {
    let FeatureKind::Pattern { features, .. } = &holes.kind else { return Ok(Vec::new()) };
    let own = holes.component;
    let top = doc.feature_index(holes.id);
    let mut out = Vec::new();
    let wanted = features.iter().filter(|id| of.is_none_or(|of| of == id.0));
    for src in wanted.filter_map(|id| doc.feature(id.0)).filter(|g| !g.suppressed && !matches!(g.kind, FeatureKind::Sketch { .. })) {
        let source = src.id;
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

/// A pattern for components to follow: one of this design, or one of a design it links (#44337).
#[derive(Clone, Debug, PartialEq)]
pub enum HolePattern {
    Here(FeatureId),
    Linked {
        /// The feature that holds the linked design's bodies.
        import: FeatureId,
        /// [`LinkedPattern::id`].
        id: Vec<u64>,
    },
}

/// The [`PatternKind::Follow`] that places `components`, copied from the placements `seeds` name
/// ([`Document::pattern_seed_at`]), as pattern `source` places its holes: the components sit in the hole
/// whose axis is nearest. `own`: the component the new pattern belongs to. Refused with the reason when
/// the pattern can't be followed, or when the components sit in different holes.
pub fn follow_pattern(doc: &Document, st: &ModelState, own: u64, source: &HolePattern, components: &[u64], seeds: &[u64]) -> Result<PatternKind> {
    let vals = doc.evaluation_values();
    let (HolePattern::Here(id) | HolePattern::Linked { import: id, .. }) = source;
    let feature = doc.feature(id.0).ok_or_else(|| DocError::Unknown(format!("pattern {id}")))?;
    let off = feature.suppressed || doc.feature_index(feature.id).zip(doc.marker).is_some_and(|(at, marker)| at >= marker);
    let holes = match source {
        HolePattern::Here(_) => {
            can_follow_pattern(doc, feature)?;
            Followed::Here(feature)
        }
        HolePattern::Linked { id, .. } => {
            let (top, link) = link_of(doc, feature.id).ok_or_else(|| refused(format!("`{}` holds no linked design", feature.name)))?;
            let pattern = link.patterns.iter().flatten().find(|p| p.id == *id);
            let pattern = pattern.ok_or_else(|| refused("the linked part does not have that pattern: update its link".into()))?;
            if let Some(why) = pattern.problem() {
                return Err(refused(why.to_string()));
            }
            Followed::Linked { top, link, import: feature, pattern }
        }
    };
    if off {
        return Err(refused(format!("`{}` is suppressed or rolled back: it has no holes to place components in", feature.name)));
    }
    let openings = holes.openings(doc, &vals, st, None)?;
    let component = holes.place(doc, st)?.component;
    let first = Vec::new();
    let mut placements: Vec<Vec<u64>> = match component {
        0 => vec![first],
        c => doc.component_placement_paths(c).filter(|paths| !paths.is_empty()).unwrap_or_else(|| vec![first]),
    };
    // The first placement stands for the component itself, and needs no path to be found again.
    let front = doc.first_path(component);
    if let Some(path) = placements.iter_mut().find(|path| **path == front) {
        path.clear();
    }
    let mut frames = Vec::with_capacity(placements.len());
    for path in placements {
        let at = holes.frame(doc, st, &path, own)?.copies;
        frames.push((path, at));
    }
    let mut places = Vec::new();
    for (k, opening) in openings.iter().enumerate() {
        for (address, m) in holes.instances(doc, &vals, st, opening.source, &opening.key)? {
            if places.len().saturating_mul(frames.len()) >= MAX_OPENINGS {
                return Err(refused(format!("`{}` has too many holes to follow", holes.name())));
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
            return Err(refused(format!("`{}` has no hole that components can be placed in", holes.name())));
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
    let (seat, linked) = match &holes {
        Followed::Here(_) => (PatternMember(address, FeatureId(opening.source), opening.key.clone()), None),
        Followed::Linked { pattern, .. } => {
            let hole = LinkedHole { pattern: pattern.id.clone(), name: pattern.name.clone(), source: opening.source, key: opening.key.clone() };
            (PatternMember(address, *id, PatternMemberKey::Stable(PatternMemberIdentity::Single)), Some(Box::new(hole)))
        }
    };
    Ok(PatternKind::Follow { pattern: *id, seat: Box::new(seat), linked, placement, at, holes: Vec::new(), waiting: false, stood: None })
}
