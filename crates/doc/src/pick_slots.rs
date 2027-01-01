//! Which pick of a feature each of its bodies comes from (#42077).
//!
//! An Extrude, a Patch and an Extract Faces make a body for each profile or face picked. Named by
//! counting the bodies that come out, the later ones move up a name when an edit makes one drop
//! out, and a feature that names one of them acts on another body. With
//! `Feature::names_by_pick` each body keeps the name slot of its pick, and the slot of a pick that
//! makes no body stays empty (`ModelState::pattern_left_out`).

use crate::{Feature, FeatureKind, ModelState, Operation, ProfileSel, Result, SolvedSketch, Touching};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::Body;

/// The name slot of each body a feature makes, in the order it makes them, and the slots of the
/// picks that make none.
pub(crate) struct PickSlots {
    slots: Vec<usize>,
    left_out: Vec<usize>,
}

impl PickSlots {
    /// `slots` for the bodies of a feature with `picks` picks.
    fn new(slots: Vec<usize>, picks: usize) -> Self {
        let used: std::collections::HashSet<usize> = slots.iter().copied().collect();
        let left_out = (0..picks).filter(|k| !used.contains(k)).collect();
        Self { slots, left_out }
    }

    /// `bodies` put in the order of their slots, with the slots: the names are stored in that order.
    pub(crate) fn sorted<T>(&self, bodies: Vec<T>) -> (Vec<T>, Vec<usize>) {
        let mut both: Vec<(usize, T)> = self.slots.iter().copied().zip(bodies).collect();
        both.sort_by_key(|(slot, _)| *slot);
        let (slots, bodies) = both.into_iter().unzip();
        (bodies, slots)
    }

    /// Keep the empty slots of feature `f` with the state, so its names are stored past them.
    pub(crate) fn note(self, f: &Feature, st: &mut ModelState) {
        st.pattern_left_out.remove(&f.id);
        if !self.left_out.is_empty() {
            st.pattern_left_out.insert(f.id, self.left_out);
        }
    }
}

/// The sketch profiles feature `f` makes a body of each, and how many bodies it makes besides, one
/// for each other pick. `None` for a feature that takes no such picks.
fn profile_picks(f: &Feature) -> Option<(u64, &ProfileSel, usize)> {
    match &f.kind {
        // A thin wall runs along curves, and a cut makes no bodies of its own.
        FeatureKind::Extrude { sketch, profiles, operation: Operation::NewBody | Operation::Join, thin: None, .. }
            if f.touching != Touching::OneBody =>
        {
            Some((sketch.0, profiles, 0))
        }
        FeatureKind::Patch { sketch: Some(sketch), profiles, profiles_3d, spatial_loops, edges, .. } => {
            Some((sketch.0, profiles, profiles_3d.len() + spatial_loops.len() + usize::from(!edges.is_empty())))
        }
        _ => None,
    }
}

/// The faces an Extract Faces takes out, each picked by a point.
fn face_picks(f: &Feature) -> Option<&[crate::Position]> {
    match &f.kind {
        FeatureKind::Unstitch { faces, edges, .. } if edges.is_empty() => Some(faces),
        _ => None,
    }
}

/// How many bodies feature `f` makes when each of its picks makes its own; `None` where its bodies
/// are not picked one by one (all profiles, a whole text).
fn picks(f: &Feature) -> Option<usize> {
    match profile_picks(f) {
        Some((_, profiles, others)) => Some(profiles.pick_count()? + others),
        None => face_picks(f).map(<[_]>::len),
    }
}

/// Whether each pick of `f`, which made as many bodies as it has picks ([`Feature::makes_a_body_per_pick`]),
/// has a body of its own in the state `st` it left. Counted or by pick, its bodies then have the same
/// name slots.
pub fn each_pick_makes_a_body(st: &ModelState, f: &Feature) -> bool {
    let Some((sketch, profiles, _)) = profile_picks(f) else { return true };
    let Some(Ok(found)) = st.sketch(sketch).and_then(|ss| crate::profile_refs::profiles_by_pick(ss, profiles)) else { return false };
    found.iter().all(|pick| pick.len() == 1)
}

/// The slots of the `made` bodies `f` makes of its picked profiles and its other picks. `None` when
/// they cannot be told: the bodies are then counted, as without `Feature::names_by_pick`.
pub(crate) fn of_profiles(st: &ModelState, f: &Feature, made: usize) -> Option<PickSlots> {
    let (sketch, profiles, others) = profile_picks(f).filter(|_| f.names_by_pick)?;
    let ss = st.sketch(sketch)?;
    let found = crate::profile_refs::profiles_by_pick(ss, profiles)?.ok()?;
    let count = found.len() + others;
    if made == count && found.iter().all(|pick| pick.len() == 1) {
        return Some(PickSlots::new((0..count).collect(), count));
    }
    let mut slots = region_slots(ss, profiles, &found, count).ok()??;
    slots.extend(found.len()..count);
    (slots.len() == made).then(|| PickSlots::new(slots, count))
}

/// For each region the picked profiles merge into, the first pick with a profile in it. Another
/// region of the same pick (a line now cuts it in two) comes after all `count` picks.
fn region_slots(ss: &SolvedSketch, profiles: &ProfileSel, found: &[Vec<usize>], count: usize) -> Result<Option<Vec<usize>>> {
    let regions = solidcraft_sketch::merge_regions(&crate::select_profiles(ss, profiles)?);
    let mut first: Vec<Option<usize>> = vec![None; regions.len()];
    for (pick, indices) in found.iter().enumerate() {
        for profile in indices.iter().filter_map(|i| ss.profiles.get(*i)) {
            let at = profile.region.interior_point();
            if let Some(slot) = regions.iter().position(|r| r.contains(at)).and_then(|r| first.get_mut(r)) {
                slot.get_or_insert(pick);
            }
        }
    }
    let mut used = std::collections::HashSet::new();
    let mut extra = count..;
    Ok(first.into_iter().map(|pick| pick.and_then(|pick| if used.insert(pick) { Some(pick) } else { extra.next() })).collect())
}

/// The slots of the `made` faces an Extract Faces took out of `body`: each has that of the first
/// pick on it, as the kernel lists them.
pub(crate) fn of_faces(body: &Body, f: &Feature, made: usize) -> Option<PickSlots> {
    let faces = face_picks(f).filter(|_| f.names_by_pick)?;
    if made == faces.len() {
        return Some(PickSlots::new((0..made).collect(), made));
    }
    let mut seen = std::collections::HashSet::new();
    let mut slots = Vec::with_capacity(made);
    for (pick, at) in faces.iter().enumerate() {
        if seen.insert(body.nearest_face(at.0)?.1) {
            slots.push(pick);
        }
    }
    (slots.len() == made).then(|| PickSlots::new(slots, faces.len()))
}

impl Feature {
    /// Whether this feature has several picks and counts its bodies (no `names_by_pick`).
    pub fn counts_bodies_of_picks(&self) -> bool {
        !self.names_by_pick && picks(self).is_some_and(|picks| picks > 1)
    }

    /// Whether this feature is not marked `names_by_pick` and made as many bodies as it has picks,
    /// several.
    pub fn makes_a_body_per_pick(&self, made: usize) -> bool {
        self.counts_bodies_of_picks() && picks(self) == Some(made)
    }

    /// Whether the picks of `old`, this feature before an edit, are still the first ones, in their places.
    pub fn keeps_places_of_picks(&self, old: &Feature) -> bool {
        match (profile_picks(old), profile_picks(self)) {
            (Some((was_in, was, others)), Some((is_in, is, now))) => {
                was_in == is_in && others == now && (was == is || others == 0 && is.starts_with(was))
            }
            _ => face_picks(old).zip(face_picks(self)).is_some_and(|(was, is)| is.starts_with(was)),
        }
    }

    /// Before an edit gives this feature other picks: while a pick of `old`, the feature before the
    /// edit, makes no body, the names of those it made (`made`, past the empty slots `left_out`)
    /// are stored one after another, with what was asked for them, so a body whose place in the list
    /// moves keeps its name. Picks only added at the end move none.
    ///
    /// Names `given` with the edit are those of its picks, unless all after the first are still the old
    /// ones, an empty slot's among them: the edit window sends the names of the old picks along with a
    /// changed first one, and those of the empty slots go.
    pub fn close_empty_pick_slots(&mut self, old: &Feature, made: &[String], left_out: &[usize], given: bool) {
        if !self.names_by_pick || left_out.is_empty() || made.is_empty() || self.keeps_places_of_picks(old) {
            return;
        }
        if given {
            let was = |(slot, name): (usize, &String)| {
                name.is_empty() || [&old.body_names, &old.requested_body_names].iter().any(|names| names.get(slot) == Some(name))
            };
            let lost = left_out.iter().any(|slot| self.body_names.get(*slot).is_some_and(|name| !name.is_empty()));
            if lost && self.body_names.iter().enumerate().skip(1).all(was) {
                for names in [&mut self.body_names, &mut self.requested_body_names] {
                    let first = names.first().cloned();
                    let filled = std::mem::take(names).into_iter().enumerate().filter(|(slot, _)| !left_out.contains(slot));
                    *names = filled.map(|(_, name)| name).collect();
                    // The changed name is for the first body there is.
                    if let Some(first) = first {
                        names.splice(..names.len().min(1), [first]);
                    }
                }
                self.names_by_pick = false;
            }
        } else {
            let asked = |slot: usize| old.requested_body_names.get(slot).cloned().unwrap_or_default();
            let asked: Vec<String> = old.body_name_slots_left_out(made.len(), left_out).into_iter().map(asked).collect();
            self.requested_body_names = Self::requests(&asked);
            self.body_names = made.to_vec();
            self.names_by_pick = false;
        }
    }
}
