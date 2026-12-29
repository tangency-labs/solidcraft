//! The bodies of a Web that makes one for each group of walls that hang together, and their
//! names (#36672).
//!
//! Which walls hang together follows from the model: a dimension, a support or one more curve
//! joins two bodies or takes one apart. So `Feature::body_names` of such a Web has a place for each
//! of its curves, and a body has the name in the place of its first curve. The places of the
//! other curves keep the names stored for them while their walls share a body, and give them back
//! once they stand alone again. A Pattern or Mirror of the Web has the same places for each copy.
//!
//! A shorter list was given by the user, a name for each body in the order the Web makes them;
//! it is laid out by curve once the Web is built. When the curves change, the names move with
//! them ([`Document::follow_web_curves`]).

use std::collections::{BTreeMap, BTreeSet};

use crate::eval::{disambiguated_body_name, disambiguated_body_name_base, feature_op};
use crate::{Document, Feature, FeatureKind, ModelState, Operation, is_counted_body_name};

/// The walls of a Web that share a body with an earlier one: the curve's index, and that of the
/// first curve of the body.
pub type SharedWalls = Vec<(usize, usize)>;

impl FeatureKind {
    /// The curves of a Web that makes a body for each group of walls that hang together. `None`
    /// for any other feature.
    pub fn grouped_walls(&self) -> Option<&[String]> {
        match self {
            FeatureKind::Rib { new_body: true, web: true, body_per_group: true, curves, .. } => Some(curves),
            _ => None,
        }
    }

    /// How many places the names of the bodies of a separate rib or web take. `None` for any
    /// other feature.
    fn wall_places(&self) -> Option<usize> {
        match self {
            FeatureKind::Rib { new_body: true, .. } => Some(self.grouped_walls().map_or(1, <[String]>::len)),
            _ => None,
        }
    }
}

/// The first curves of the bodies of a Web of `walls` curves, of which `shared` share a body with
/// an earlier one.
fn first_walls(walls: usize, shared: &[(usize, usize)]) -> Vec<usize> {
    let shared: BTreeSet<usize> = shared.iter().map(|(wall, _)| *wall).collect();
    (0..walls).filter(|k| !shared.contains(k)).collect()
}

/// `names` with a place for each of `walls` curves, for bodies whose first curves are `firsts`.
/// Names past those of the bodies wait in the places left.
fn by_wall(names: &[String], firsts: &[usize], walls: usize) -> Vec<String> {
    if names.len() >= walls {
        return names.to_vec();
    }
    let taken: BTreeSet<usize> = firsts.iter().copied().collect();
    let left = (0..walls).filter(|k| !taken.contains(k));
    let places: BTreeMap<usize, &String> = firsts.iter().copied().chain(left).zip(names).collect();
    (0..walls).map(|k| places.get(&k).map(|n| (*n).clone()).unwrap_or_default()).collect()
}

/// The stored names of Web `f`, by curve, with a name for each body that has none: numbered
/// after the names the others have (`Divider (3)`), past every number they use, so that a wall
/// drawn later never takes a name that waits for another wall. A body whose first curve is new
/// keeps the name it has from another of its walls. A body is left to the counter where its name
/// was given empty, or where the others have counted names too.
pub(crate) fn names_for_groups(st: &ModelState, f: &Feature, shared: &[(usize, usize)]) -> Vec<String> {
    let Some(curves) = f.kind.grouped_walls() else { return f.body_names.clone() };
    let firsts = first_walls(curves.len(), shared);
    let mut names = by_wall(&f.body_names, &firsts, curves.len());
    for (wall, first) in shared {
        let waits = names.get(*wall).filter(|n| !n.trim().is_empty()).cloned();
        if let Some(name) = waits
            && let Some(place) = names.get_mut(*first).filter(|n| n.trim().is_empty())
        {
            *place = name;
        }
    }
    let given = if f.body_names.len() < curves.len() { f.body_names.len() } else { 0 };
    let stored = || names.iter().map(|n| n.trim()).filter(|n| !n.is_empty());
    let numbered = stored().find_map(disambiguated_body_name_base);
    let Some(base) = numbered.or_else(|| stored().next()).filter(|n| !is_counted_body_name(n)).map(str::to_owned) else {
        return names;
    };
    let number =
        |n: &str| (disambiguated_body_name_base(n)? == base).then(|| n.strip_suffix(')')?.rsplit_once(" (")?.1.parse::<usize>().ok()).flatten();
    let mut next = stored().filter_map(number).max().unwrap_or(1).saturating_add(1);
    for first in firsts.iter().skip(given) {
        if names.get(*first).is_none_or(|n| !n.trim().is_empty()) {
            continue;
        }
        let tries = st.bodies.len().saturating_add(st.reserved_body_names.len()).saturating_add(1);
        let free = (0..=tries).find_map(|k| {
            let number = next.checked_add(k)?;
            let name = disambiguated_body_name(&base, number);
            (st.body(&name).is_none() && !st.reserved_body_names.contains(&name)).then_some((number, name))
        });
        let Some((number, name)) = free else { continue };
        next = number.saturating_add(1);
        if let Some(place) = names.get_mut(*first) {
            *place = name;
        }
    }
    names
}

impl Feature {
    /// Store `made`, the names the bodies of a Web with a body for each group of walls have now,
    /// in the places `slots` of their first curves. The names of the other curves wait in theirs.
    /// `false` for any other feature.
    pub(crate) fn pin_wall_names(&mut self, slots: &[usize], made: &[String]) -> bool {
        let Some(walls) = self.kind.grouped_walls().map(<[String]>::len) else { return false };
        // The requests are indexed like the names.
        if self.body_names.len() < walls && !self.requested_body_names.is_empty() {
            self.requested_body_names = Feature::requests(&by_wall(&self.requested_body_names, slots, walls));
        }
        self.body_names = by_wall(&self.body_names, slots, walls);
        // A name that moved to the first wall of its body no longer waits at another.
        for stored in self.body_names.iter_mut().filter(|n| made.contains(n)) {
            stored.clear();
        }
        for (slot, name) in slots.iter().zip(made) {
            if let Some(stored) = self.body_names.get_mut(*slot) {
                stored.clone_from(name);
            }
        }
        true
    }

    /// Move the names of Web `self`, whose curves an edit changed, with the curves. `old` is what
    /// it was and `shared` the walls that shared a body then.
    pub fn follow_web_curves(&mut self, old: &FeatureKind, shared: &[(usize, usize)]) {
        let (FeatureKind::Rib { new_body: true, web: true, curves: was, .. }, FeatureKind::Rib { new_body: true, web: true, curves: now, .. }) =
            (old, &self.kind)
        else {
            return;
        };
        if was == now {
            return;
        }
        let one_body: SharedWalls;
        let shared = if old.grouped_walls().is_some() {
            shared
        } else {
            // One body of them all, whose name stays first.
            one_body = (1..was.len()).map(|k| (k, 0)).collect();
            &one_body
        };
        let mut moves = moved_walls(was, now, shared);
        if self.kind.grouped_walls().is_none() && !moves.is_empty() {
            // The name of one body of them all stays first, whichever curve is.
            let holder = moves.iter().position(|from| *from == Some(0)).unwrap_or(0);
            moves.swap(0, holder);
            if let Some(first) = moves.first_mut() {
                *first = Some(0);
            }
        }
        let firsts = first_walls(was.len(), shared);
        let moved = |names: &[String]| -> Vec<String> {
            let names = by_wall(names, &firsts, was.len());
            moves.iter().map(|from| from.and_then(|k| names.get(k)).cloned().unwrap_or_default()).collect()
        };
        let requested = (!self.requested_body_names.is_empty()).then(|| {
            // Shorter than the names as its last places are empty, unless both are given by body.
            let mut asked = self.requested_body_names.clone();
            if self.body_names.len() >= was.len() && asked.len() < was.len() {
                asked.resize(was.len(), String::new());
            }
            Feature::requests(&moved(&asked))
        });
        let names = moved(&self.body_names);
        if !self.body_names.is_empty() {
            self.body_names = names;
        }
        if let Some(requested) = requested {
            self.requested_body_names = requested;
        }
    }
}

/// For each curve of `now`, the index in `was` of the curve whose name it takes. A curve keeps
/// its own. A body whose first curve is gone or comes later keeps its name with the curve that is
/// first now. A curve put in the place of one that is gone takes its name.
fn moved_walls(was: &[String], now: &[String], shared: &[(usize, usize)]) -> Vec<Option<usize>> {
    let old: BTreeMap<&str, usize> = was.iter().enumerate().rev().map(|(k, c)| (c.as_str(), k)).collect();
    let mut from: Vec<Option<usize>> = Vec::with_capacity(now.len());
    let mut used = BTreeSet::new();
    for curve in now {
        from.push(old.get(curve.as_str()).copied().filter(|k| used.insert(*k)));
    }
    let first_of: BTreeMap<usize, usize> = shared.iter().copied().collect();
    // Where each body's walls are now, the first of them first.
    let mut bodies: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (place, wall) in from.iter().enumerate() {
        if let Some(wall) = wall {
            bodies.entry(first_of.get(wall).copied().unwrap_or(*wall)).or_default().push(place);
        }
    }
    for (first, places) in bodies {
        let Some(&leads) = places.first() else { continue };
        let holder = places.iter().copied().find(|place| from.get(*place) == Some(&Some(first)));
        if holder == Some(leads) {
            continue;
        }
        let waiting = from.get(leads).copied().flatten();
        if let Some(place) = holder.and_then(|holder| from.get_mut(holder)) {
            *place = waiting;
        }
        if let Some(place) = from.get_mut(leads) {
            *place = Some(first);
        }
    }
    let used: BTreeSet<usize> = from.iter().flatten().copied().collect();
    for (place, wall) in from.iter_mut().enumerate() {
        if wall.is_none() && place < was.len() && !used.contains(&place) && was.get(place).is_some_and(|c| !now.contains(c)) {
            *wall = Some(place);
        }
    }
    from
}

/// How many places in the names of a Pattern or Mirror one copy of `f` takes: the bodies it
/// makes, by its own stored names where only building it says how many.
fn copy_places(f: &Feature) -> usize {
    if f.suppressed || feature_op(f).0 != Operation::NewBody {
        return 0;
    }
    f.kind.wall_places().unwrap_or_else(|| f.body_names.len().max(1))
}

impl Document {
    /// The curves of Web `id`, which was `old`, changed, or whether it makes a body for each group
    /// of walls: the names of its copies in Patterns and Mirrors move with the curves, as its own
    /// do ([`Feature::follow_web_curves`]). `shared` are the walls that shared a body before.
    pub fn follow_web_copies(&mut self, id: u64, old: &FeatureKind, shared: &[(usize, usize)]) {
        let Some(web) = self.feature(id) else { return };
        let (Some(was), Some(now)) = (old.wall_places(), web.kind.wall_places()) else { return };
        let moves = match (old.grouped_walls(), web.kind.grouped_walls()) {
            (Some(a), Some(b)) if a == b => return,
            (Some(a), Some(b)) => moved_walls(a, b, shared),
            // One body on either side: the first place is the only one they have in common.
            (None, None) => return,
            _ => (0..now).map(|k| (k == 0).then_some(0)).collect(),
        };
        let mut changed = Vec::new();
        for f in &self.features {
            let (FeatureKind::Pattern { features, join: false, .. } | FeatureKind::Mirror { features, .. }) = &f.kind else { continue };
            if f.body_names.is_empty() || f.pattern_names_in_order || !features.iter().any(|source| source.0 == id) {
                continue;
            }
            // The copies are made in timeline order, source by source.
            let sources = self.features.iter().filter(|g| features.iter().any(|source| source.0 == g.id));
            let (mut before, mut all, mut met) = (0usize, 0usize, false);
            for g in sources {
                let places = if g.id == id { was } else { copy_places(g) };
                met |= g.id == id;
                if !met {
                    before = before.saturating_add(places);
                }
                all = all.saturating_add(places);
            }
            // Names that do not split into the copies are another layout's: they stay.
            let Some(copies) = f.body_names.len().checked_div(all).filter(|n| n.saturating_mul(all) == f.body_names.len()) else { continue };
            let start = before.saturating_mul(copies);
            let end = start.saturating_add(was.saturating_mul(copies));
            let moved = |names: &[String]| -> Vec<String> {
                let mut out: Vec<String> = (0..start).map(|k| names.get(k).cloned().unwrap_or_default()).collect();
                for copy in 0..copies {
                    let of = |k: usize| names.get(start.saturating_add(copy.saturating_mul(was)).saturating_add(k)).cloned();
                    out.extend(moves.iter().map(|from| from.and_then(of).unwrap_or_default()));
                }
                out.extend(names.iter().skip(end).cloned());
                out
            };
            let requested = if f.requested_body_names.is_empty() { Vec::new() } else { Feature::requests(&moved(&f.requested_body_names)) };
            changed.push((f.id, moved(&f.body_names), requested));
        }
        for (id, names, requested) in changed {
            if let Some(f) = self.feature_mut(id) {
                f.body_names = names;
                f.requested_body_names = requested;
            }
        }
    }

    /// Give Web `id` the kind `kind`, which lists other curves as a sketch edit changed them, and
    /// move the names of its bodies and of their copies along. Any other feature only takes the
    /// kind.
    pub(crate) fn set_kind_with_wall_names(&mut self, id: u64, kind: FeatureKind) {
        let Some(f) = self.feature_mut(id) else { return };
        let old = std::mem::replace(&mut f.kind, kind);
        let shared = old.grouped_walls().map(|walls| unnamed_walls(walls.len(), &f.body_names)).unwrap_or_default();
        f.follow_web_curves(&old, &shared);
        self.follow_web_copies(id, &old, &shared);
    }
}

/// The walls of a Web that have no name of their own among `names`, stored by curve, as walls that
/// share the body of the wall before them. A sketch edit has no model to ask, and lists the pieces
/// it cuts a line into one after another: where it then takes the first one away, the next has
/// the name.
fn unnamed_walls(walls: usize, names: &[String]) -> SharedWalls {
    if names.len() != walls {
        return SharedWalls::new();
    }
    let mut first = None;
    let mut shared = SharedWalls::new();
    for (wall, name) in names.iter().enumerate() {
        match first {
            Some(first) if name.trim().is_empty() => shared.push((wall, first)),
            _ => first = Some(wall),
        }
    }
    shared
}

/// The places in the stored names `names` of a Pattern that name its copies of a Web's bodies at
/// `slots`: the place of each body's first wall, or of another wall of it whose name it has while
/// the first has none.
pub(crate) fn name_places(names: &[String], slots: &[usize], shared: &[(usize, usize)]) -> Vec<usize> {
    let named = |slot: usize| names.get(slot).is_some_and(|n| !n.trim().is_empty());
    let mut other: BTreeMap<usize, usize> = BTreeMap::new();
    for (wall, first) in shared.iter().filter(|(wall, _)| named(*wall)) {
        other.entry(*first).or_insert(*wall);
    }
    slots.iter().map(|slot| if named(*slot) { *slot } else { other.get(slot).copied().unwrap_or(*slot) }).collect()
}

impl ModelState {
    /// The place among its stored names of body `k`, in the order Web `feature` made them.
    pub(crate) fn wall_place(&self, feature: u64, k: usize) -> usize {
        self.pattern_body_layout(feature).and_then(|layout| layout.made_slots.get(k)).copied().unwrap_or(k)
    }

    /// Which body of Web `feature`, in the order it made them, wall `wall` is part of.
    pub(crate) fn wall_body(&self, feature: u64, wall: usize) -> usize {
        let Some(layout) = self.pattern_body_layout(feature) else { return 0 };
        let first = layout.shared.iter().find(|(shared, _)| *shared == wall).map_or(wall, |(_, first)| *first);
        layout.made_slots.iter().position(|slot| *slot == first).unwrap_or_default()
    }

    /// The walls of Web `feature` that share a body with an earlier one, as it was built here
    /// ([`FeatureKind::grouped_walls`]).
    pub fn shared_walls(&self, feature: u64) -> &[(usize, usize)] {
        self.pattern_body_layout(feature).map_or(&[], |layout| layout.shared.as_slice())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn curves(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| id.to_string()).collect()
    }

    /// The names a Web of `was` curves with `names` stored has once a sketch edit left it `now`.
    fn after_sketch_edit(was: &[&str], names: &[&str], now: &[&str]) -> Vec<String> {
        let (was, names) = (curves(was), curves(names));
        let shared = unnamed_walls(was.len(), &names);
        moved_walls(&was, &curves(now), &shared).into_iter().map(|from| from.map(|k| names[k].clone()).unwrap_or_default()).collect()
    }

    #[test]
    fn a_line_cut_in_a_sketch_keeps_its_name_with_the_pieces_left() {
        assert_eq!(after_sketch_edit(&["a", "b"], &["Left", "Right"], &["a", "a1", "b"]), ["Left", "", "Right"]);
        assert_eq!(after_sketch_edit(&["a", "a1", "b"], &["Left", "", "Right"], &["a1", "b"]), ["Left", "Right"]);
        assert_eq!(after_sketch_edit(&["a", "b", "b1"], &["Left", "Right", ""], &["a", "b1"]), ["Left", "Right"]);
        // Another line in the place of one that is gone, and nothing left of one.
        assert_eq!(after_sketch_edit(&["a", "b"], &["Left", "Right"], &["a", "c"]), ["Left", "Right"]);
        assert_eq!(after_sketch_edit(&["a", "b"], &["Left", "Right"], &["b"]), ["Right"]);
    }

    #[test]
    fn names_by_body_wait_in_the_places_left() {
        let names = curves(&["Left", "Right", "Spare"]);
        assert_eq!(by_wall(&names, &[0, 2], 4), ["Left", "Spare", "Right", ""]);
        assert_eq!(by_wall(&names, &[0], 3), names);
    }
}
