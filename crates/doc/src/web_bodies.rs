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
use crate::{Document, Feature, FeatureId, FeatureKind, Model, ModelState, Operation, is_counted_body_name};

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

    /// Whether this is a Web with bodies of its own whose names go by its curves, now or once it is
    /// `now`, and an edit to `now` changes the places they are stored in.
    pub fn names_walls_by_curve(&self, now: &FeatureKind) -> bool {
        self.wall_places().is_some() && now.wall_places().is_some() && self.grouped_walls() != now.grouped_walls()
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

/// The features a Pattern or Mirror copies. `None` for any other feature.
fn copied(f: &Feature) -> Option<&[FeatureId]> {
    match &f.kind {
        FeatureKind::Pattern { features, .. } | FeatureKind::Mirror { features, .. } if !features.is_empty() => Some(features),
        _ => None,
    }
}

/// The curves of Webs that changed, as they were: the names of their bodies follow them.
struct ChangedWebs<'a> {
    doc: &'a Document,
    was: &'a [(u64, FeatureKind)],
    model: &'a Model,
}

impl ChangedWebs<'_> {
    fn was(&self, id: u64) -> Option<&FeatureKind> {
        self.was.iter().find(|(web, _)| *web == id).map(|(_, kind)| kind)
    }

    /// The kind of `f` as the names were stored for it.
    fn kind<'a>(&'a self, f: &'a Feature) -> &'a FeatureKind {
        self.was(f.id).unwrap_or(&f.kind)
    }

    /// How many places in the names of a Pattern or Mirror one copy of `f`, which copies nothing
    /// itself, takes: the bodies it makes, by its own stored names where only building it says how
    /// many.
    fn places(&self, f: &Feature) -> usize {
        if f.suppressed || feature_op(f).0 != Operation::NewBody {
            return 0;
        }
        self.kind(f).wall_places().unwrap_or_else(|| f.body_names.len().max(1))
    }

    /// How many places the names of copier `f` take now. Names past them wait for copies it had.
    /// `None` for more than any copier has.
    fn total(&self, f: &Feature) -> Option<usize> {
        let built = self.model.result(f.id).filter(|r| r.error.is_none() && !r.skipped && !f.suppressed);
        let total = built.map_or(f.body_names.len(), |r| match r.state.pattern_body_layout(f.id) {
            Some(layout) => layout.copies_per_source,
            None => r.state.bodies.iter().filter(|b| b.feature == f.id && !b.kept_removed).count(),
        });
        Some(total).filter(|total| *total <= f.body_names.len().saturating_add(crate::MAX_PATTERN_INSTANCES))
    }

    /// The features each copy of `f` is made from, in the order it makes them, and how many times
    /// it makes each: a Pattern or Mirror it copies stands for what that one copies. `None` for more
    /// of them, or deeper, than any copier makes.
    fn sources(&self, f: &Feature, depth: usize) -> Option<Vec<(&Feature, usize)>> {
        let features = copied(f).filter(|_| depth <= crate::eval::MAX_NESTING)?;
        let mut out = Vec::new();
        // The copies are made in timeline order, source by source.
        for g in self.doc.features.iter().filter(|g| !g.suppressed && features.iter().any(|source| source.0 == g.id)) {
            if copied(g).is_none() {
                out.push((g, 1));
                continue;
            }
            let inner = self.sources(g, depth.saturating_add(1))?;
            let copies = self.copies(self.total(g)?, &inner)?;
            out.extend(inner.into_iter().map(|(of, times)| (of, times.saturating_mul(copies))));
            if out.len() > crate::MAX_PATTERN_INSTANCES {
                return None;
            }
        }
        Some(out)
    }

    /// How many copies of all `sources` take `total` places. `None` where they do not split evenly:
    /// the names are another layout's.
    fn copies(&self, total: usize, sources: &[(&Feature, usize)]) -> Option<usize> {
        let all = sources.iter().fold(0usize, |all, (g, times)| all.saturating_add(self.places(g).saturating_mul(*times)));
        total.checked_div(all).filter(|copies| copies.saturating_mul(all) == total)
    }

    /// The Web and the place of the first wall of each copy `f` makes of the Webs, in the order of
    /// the places: as it was built, or else counted.
    fn starts(&self, f: &Feature, total: usize) -> Vec<(u64, usize)> {
        let layout = self.model.result(f.id).and_then(|r| r.state.pattern_body_layout(f.id));
        let mut starts: Vec<(u64, usize)> =
            layout.iter().flat_map(|layout| &layout.webs).copied().filter(|(web, _)| self.was(*web).is_some()).collect();
        if starts.is_empty() {
            let Some(sources) = self.sources(f, 0) else { return starts };
            let Some(copies) = self.copies(total, &sources) else { return starts };
            let mut at = 0usize;
            for (g, times) in sources {
                let (places, copies) = (self.places(g), copies.saturating_mul(times));
                if self.was(g.id).is_some() {
                    starts.extend((0..copies).map(|copy| (g.id, at.saturating_add(copy.saturating_mul(places)))));
                }
                at = at.saturating_add(copies.saturating_mul(places));
            }
        }
        starts.sort_unstable_by_key(|(_, at)| *at);
        starts
    }

    /// The names of copier `f`, and those asked for, with those of its copies of the Webs moved
    /// with the curves. `None` where none of them moves.
    fn moved_names(&self, f: &Feature) -> Option<(Vec<String>, Vec<String>)> {
        // A Join names the pieces it leaves, not copies.
        if f.body_names.is_empty() || f.pattern_names_in_order || matches!(f.kind, FeatureKind::Pattern { join: true, .. }) {
            return None;
        }
        let total = self.total(f)?;
        let layout = self.model.result(f.id).and_then(|r| r.state.pattern_body_layout(f.id));
        // From where each place of the names now takes its name.
        let mut from: Vec<Option<usize>> = Vec::new();
        let mut next = 0usize;
        // The one Web all places are of, where there is no other source.
        let starts = self.starts(f, total);
        let mut alone = starts.first().map(|(id, _)| *id).filter(|_| total > 0);
        for (id, start) in starts {
            let (old, now) = (self.was(id)?, self.doc.feature(id)?);
            let was = old.wall_places()?;
            alone = alone.filter(|web| *web == id && start == next);
            let end = start.saturating_add(was);
            if start < next || end > total {
                return None;
            }
            // A copy that was built says which of its walls hang together: other bodies than the
            // Web's may join them there.
            let built = layout.filter(|layout| layout.made_slots.iter().any(|slot| (start..end).contains(slot)));
            let shared = match built {
                Some(layout) => {
                    let within = |slot: usize| slot.checked_sub(start).filter(|wall| *wall < was);
                    layout.shared.iter().filter_map(|(wall, first)| within(*wall).zip(within(*first))).collect()
                }
                None => unnamed_walls(was, f.body_names.get(start..end).unwrap_or_default()),
            };
            from.extend((next..start).map(Some));
            from.extend(moved_places(old, &now.kind, &shared)?.into_iter().map(|wall| wall.map(|k| start.saturating_add(k))));
            next = end;
        }
        if next == 0 {
            return None;
        }
        from.extend((next..total).map(Some));
        // The names of copies there are no more, of a larger count, wait past the others: those of
        // one source copy by copy, those of several as they were stored for all of them.
        let mut waits = total;
        if let Some(id) = alone.filter(|_| next == total) {
            let (old, now) = (self.was(id)?, self.doc.feature(id)?);
            let was = old.wall_places()?;
            while let Some(names) = f.body_names.get(waits..waits.saturating_add(was)).filter(|names| !names.is_empty()) {
                let places = moved_places(old, &now.kind, &unnamed_walls(was, names))?;
                from.extend(places.into_iter().map(|wall| wall.map(|k| waits.saturating_add(k))));
                waits = waits.saturating_add(was);
            }
        }
        from.extend((waits..f.body_names.len()).map(Some));
        let moved = |names: &[String]| -> Vec<String> { from.iter().map(|k| k.and_then(|k| names.get(k)).cloned().unwrap_or_default()).collect() };
        let requested = if f.requested_body_names.is_empty() { Vec::new() } else { Feature::requests(&moved(&f.requested_body_names)) };
        Some((moved(&f.body_names), requested))
    }
}

/// For each place in the names of the bodies of a Web that is `now`, the place it takes its name
/// from among those it had as `was` ([`moved_walls`]). `None` where it makes no bodies of its own.
fn moved_places(was: &FeatureKind, now: &FeatureKind, shared: &[(usize, usize)]) -> Option<Vec<Option<usize>>> {
    Some(match (was.grouped_walls(), now.grouped_walls()) {
        (Some(a), Some(b)) => moved_walls(a, b, shared),
        // One body on either side: the first place is the only one they have in common.
        _ => (0..now.wall_places()?).map(|k| (k == 0).then_some(0)).collect(),
    })
}

impl Document {
    /// The curves of the Webs `was`, each given as it was, changed, or whether they make a body
    /// for each group of walls: the names of their copies in Patterns and Mirrors, and in those
    /// of such copies, move with the curves, as their own do ([`Feature::follow_web_curves`]).
    /// `model` is the design built as it was before.
    pub fn follow_web_copies(&mut self, was: &[(u64, FeatureKind)], model: &Model) {
        let was: Vec<_> = was.iter().filter(|(id, old)| self.feature(*id).is_some_and(|web| old.names_walls_by_curve(&web.kind))).cloned().collect();
        if was.is_empty() {
            return;
        }
        let webs = ChangedWebs { doc: self, was: &was, model };
        let copiers = self.copiers_of(&was.iter().map(|(id, _)| *id).collect::<Vec<_>>());
        let changed: Vec<_> = copiers.into_iter().filter_map(|at| self.features.get(at)).filter_map(|f| Some((f.id, webs.moved_names(f)?))).collect();
        for (id, (names, requested)) in changed {
            if let Some(f) = self.feature_mut(id) {
                f.body_names = names;
                f.requested_body_names = requested;
            }
        }
    }

    /// Where in the timeline the Patterns and Mirrors are that copy one of `webs`, or a copy of one.
    fn copiers_of(&self, webs: &[u64]) -> Vec<usize> {
        let mut ids: BTreeSet<u64> = webs.iter().copied().collect();
        let mut found = Vec::new();
        // A copy comes after what it copies.
        for (at, f) in self.features.iter().enumerate() {
            if copied(f).is_some_and(|features| features.iter().any(|source| ids.contains(&source.0))) {
                ids.insert(f.id);
                found.push(at);
            }
        }
        found
    }

    /// How many features there are up to the last of the Webs `webs` and of the Patterns and Mirrors
    /// that copy them.
    pub fn end_of_webs(&self, webs: &[u64]) -> usize {
        let own = webs.iter().filter_map(|id| self.feature_index(*id));
        own.chain(self.copiers_of(webs)).max().map_or(0, |at| at.saturating_add(1))
    }

    /// An edit of a sketch made some Webs of `before` list other curves: the names of their bodies
    /// and of their copies move along. `model` builds `before` as far as the Webs it is given and
    /// their copies ([`Document::end_of_webs`]); it is asked only where a Web changed.
    pub fn follow_edited_webs(&mut self, before: &Document, model: impl FnOnce(&[u64]) -> Model) {
        let was: Vec<(u64, FeatureKind)> = self
            .features
            .iter()
            .filter(|f| f.kind.grouped_walls().is_some())
            .filter_map(|f| before.feature(f.id).filter(|old| old.kind.names_walls_by_curve(&f.kind)).map(|old| (f.id, old.kind.clone())))
            .collect();
        if was.is_empty() {
            return;
        }
        let model = model(&was.iter().map(|(id, _)| *id).collect::<Vec<_>>());
        for (id, old) in &was {
            if let Some(f) = self.feature_mut(*id) {
                let shared = model.walls_of_one_body(f, old);
                f.follow_web_curves(old, &shared);
            }
        }
        self.follow_web_copies(&was, &model);
    }
}

impl Model {
    /// The walls of Web `web` that shared a body with an earlier one when it was `old`, as it was
    /// built here. Where it was not, its stored names say it.
    pub fn walls_of_one_body(&self, web: &Feature, old: &FeatureKind) -> SharedWalls {
        let built = self.result(web.id).filter(|r| r.error.is_none() && !r.skipped);
        match (old.grouped_walls(), built) {
            (None, _) => SharedWalls::new(),
            (Some(_), Some(built)) => built.state.shared_walls(web.id).to_vec(),
            (Some(walls), None) => unnamed_walls(walls.len(), &web.body_names),
        }
    }
}

/// The walls of a Web that have no name of their own among `names`, stored by curve, as walls that
/// share the body of the wall before them, for a Web or a copy of one that was not built.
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
