//! Picks of sketch profiles by their place in the sketch's list, followed when the order of that
//! list has changed since the design was saved (`format/pending/tied-profile-order.rs` and
//! `format/pending/tied-profiles-largest-first.rs`).
use crate::design_text::DesignText;
use crate::kernel::FailureLocation;
use crate::kernel::failure::location::Site;
use serde_json::Value;
use solidcraft_geom::prelude::*;
use solidcraft_sketch::{AreaSums, ListOrder, Rounding, Sketch};
use solidcraft_values::{Region2, Vec2};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// What is to be checked, per feature ([`crate::Document::regions_to_check`]).
pub type RegionsToCheck = BTreeMap<u64, ToCheck>;

/// What a feature may take or make otherwise than when it was saved.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToCheck {
    /// The regions it picks that may be others than the ones saved: each by its sketch and its
    /// place there now.
    pub(crate) regions: BTreeSet<(u64, usize)>,
    /// Its bodies of one size may have changed names ([`keep_body_names`]).
    pub(crate) bodies: bool,
    /// Its stored body names are in the order it makes its bodies in now, and the model saved with
    /// the design has them in another ([`crate::Document::stored_names_stand`]).
    pub(crate) names: bool,
}

/// The order a design's picks by place were saved in.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Former {
    /// One known order.
    Known(ListOrder),
    /// By areas summed so, their last digits from the C library of the system the design was saved
    /// on, which the design does not name (SolidCraft until 0.63.0). Correct rounding is the
    /// nearest to those libraries, so its order is followed. A region that main's rounding puts at
    /// another place is one the libraries may disagree on: its feature says to check it.
    OfSomeSystem(AreaSums),
}

/// `text`, a design whose format `is_one` picks, with each pick by place in the order `former`
/// rewritten to the place its profile has now; `None` when none moves.
pub(crate) fn follow(text: &str, former: Former, is_one: impl Fn(u32) -> bool) -> crate::Result<Option<String>> {
    let Some(mut design) = DesignText::read(text) else { return Ok(None) };
    let version = match design.field("format").as_ref().and_then(Value::as_str) {
        Some(format) => crate::format::version_of(format),
        None => Some(1),
    };
    if !version.is_some_and(is_one) {
        return Ok(None);
    }
    fn holds_indices(v: &Value) -> bool {
        match v {
            Value::Object(o) => o.get("type").and_then(Value::as_str) == Some("indices") || o.values().any(holds_indices),
            Value::Array(a) => a.iter().any(holds_indices),
            _ => false,
        }
    }
    let mut any = false;
    for part in design.features.iter().filter(|part| part.contains("indices") || part.contains("\\u")) {
        any |= holds_indices(&DesignText::value(part)?);
    }
    if !any {
        return Ok(None);
    }
    // Deserialize directly: calling the public reader here would reenter upgrades.
    let Ok(mut doc) = crate::format::typed(text) else {
        return Ok(None);
    };
    // For each sketch a pick by place names, the profiles now at the former places, when any moved.
    let mut moved: BTreeMap<u64, Option<Places>> = BTreeMap::new();
    for feature in &doc.features {
        for (sketch, sel) in feature.kind.profile_sels() {
            if !by_place(sel) || moved.contains_key(&sketch) {
                continue;
            }
            let drawn = doc.features.iter().find(|f| f.id == sketch).and_then(|f| match &f.kind {
                crate::FeatureKind::Sketch { sketch, .. } => Some(sketch),
                _ => None,
            });
            moved.insert(sketch, drawn.and_then(|sk| Places::of(sk, former)));
        }
    }
    if moved.values().all(Option::is_none) {
        return Ok(None);
    }
    for (index, feature) in doc.features.iter_mut().enumerate() {
        let mut changed = false;
        for (sketch, sel) in feature.kind.profile_sels_mut() {
            if let Some(Some(places)) = moved.get(&sketch) {
                let mut unsure = BTreeSet::new();
                places.unsure(sel, &mut unsure);
                if !unsure.is_empty() {
                    crate::former_names::check_regions(feature.id, sketch, unsure);
                }
                changed |= renumber(sel, &places.now);
            }
        }
        if changed {
            let now = serde_json::to_value(&*feature).map_err(|e| crate::DocError::Invalid(format!("design file: {e}")))?;
            design.edit(index, |saved| *saved = now)?;
        }
    }
    if design.changed { design.text("").map(Some) } else { Ok(None) }
}

/// Whether a selection picks profiles by their place in the list, alone or in a mixed pick.
fn by_place(sel: &crate::ProfileSel) -> bool {
    match sel {
        crate::ProfileSel::Indices { indices } => !indices.is_empty(),
        crate::ProfileSel::Mixed { picks } => picks.iter().any(by_place),
        _ => false,
    }
}

/// Each place in `sel` rewritten to the place now of the profile that was there (`now[former]`);
/// a place past the list stays, for the design's checks to refuse. Whether any changed.
fn renumber(sel: &mut crate::ProfileSel, now: &[usize]) -> bool {
    match sel {
        crate::ProfileSel::Indices { indices } => {
            let mut changed = false;
            for i in indices {
                if let Some(&n) = now.get(*i).filter(|&&n| n != *i) {
                    *i = n;
                    changed = true;
                }
            }
            changed
        }
        crate::ProfileSel::Mixed { picks } => picks.iter_mut().fold(false, |changed, pick| renumber(pick, now) | changed),
        _ => false,
    }
}

/// Where the profiles of a sketch are now that a former list had.
struct Places {
    /// For each place in the former list, the place of its profile now.
    now: Vec<usize>,
    /// The same as another library's rounding has it, where that is not known to be wrong.
    or: Option<Vec<usize>>,
}

impl Places {
    /// `None` when every profile is at its former place for certain.
    fn of(sk: &Sketch, former: Former) -> Option<Self> {
        let profiles = solidcraft_sketch::find_profiles(sk);
        let listed = |order| solidcraft_sketch::listed(sk, &profiles, order);
        let (now, or) = match former {
            Former::Known(order) => (listed(order), None),
            Former::OfSomeSystem(sums) => {
                let by = |rounding| listed(ListOrder::Areas { sums, rounding });
                let (now, or) = (by(Rounding::Correct), by(Rounding::Main));
                let or = (or != now).then_some(or);
                (now, or)
            }
        };
        (or.is_some() || now.iter().enumerate().any(|(former, now)| former != *now)).then_some(Self { now, or })
    }

    /// Adds to `unsure` the places now of the regions `sel` (as saved) picks by one library's
    /// rounding and not by the other's. Two regions that change places and are both picked are the
    /// same pick.
    fn unsure(&self, sel: &crate::ProfileSel, unsure: &mut BTreeSet<usize>) {
        match sel {
            crate::ProfileSel::Indices { indices } => {
                let Some(or) = &self.or else { return };
                let at = |places: &[usize]| -> BTreeSet<usize> { indices.iter().filter_map(|i| places.get(*i).copied()).collect() };
                unsure.extend(at(&self.now).difference(&at(or)));
            }
            crate::ProfileSel::Mixed { picks } => picks.iter().for_each(|pick| self.unsure(pick, unsure)),
            _ => {}
        }
    }
}

/// What is said of a feature with a region to check ([`crate::Document::regions_to_check`]).
fn check_region_words(feature: &str) -> String {
    format!("{feature} picks a region by its number, and several regions here have the same size. Check that it's the right one.")
}

/// What is said of a feature whose bodies may have changed names ([`ToCheck::bodies`]).
fn check_bodies_words(feature: &str) -> String {
    format!("Some bodies of {feature} are the same size and may have swapped names since this design was saved. Check the steps after this one.")
}

/// The sketch whose every region `feature` takes, without a number to rewrite, and the pick. A thin
/// wall along the outlines of the regions takes them too.
fn takes_every_region(feature: &crate::Feature) -> Option<(u64, crate::ProfileSel)> {
    let every = |sel: &crate::ProfileSel| *sel == crate::ProfileSel::All || sel.is_drawn_material();
    if let crate::FeatureKind::Extrude { sketch, profiles, thin: Some(thin), .. } = &feature.kind {
        return (thin.outline && every(profiles)).then(|| (sketch.0, profiles.clone()));
    }
    match feature.kind.profile_sels().as_slice() {
        [(sketch, sel)] if every(sel) => Some((*sketch, (*sel).clone())),
        _ => None,
    }
}

/// For each body made of the regions `sel` picks, by its place now, the place it had while the
/// regions were listed in the order `former`; `None` where every body has its place still. The
/// inner `None`: the places differ, and which body was which can't be told.
fn former_places(drawn: &crate::SolvedSketch, sel: &crate::ProfileSel, former: ListOrder) -> Option<Option<Vec<usize>>> {
    let picked: Vec<solidcraft_sketch::Profile> =
        crate::eval::selected_profiles(drawn, sel).ok()?.into_iter().map(std::borrow::Cow::into_owned).collect();
    let order = solidcraft_sketch::listed(&drawn.sketch, &picked, former);
    if order.iter().enumerate().all(|(now, then)| now == *then) {
        return None;
    }
    // Regions that share a boundary make one body, at the place of the first of them.
    let bodies = |places: &mut dyn Iterator<Item = usize>| {
        let regions: Vec<Region2> = places.filter_map(|i| picked.get(i)).map(|p| p.region.clone()).collect();
        solidcraft_sketch::merge_regions(&regions)
    };
    let now = bodies(&mut (0..picked.len()));
    let then: Vec<Vec2> = bodies(&mut order.into_iter()).iter().map(Region2::interior_point).collect();
    let places: Option<Vec<usize>> = now.iter().map(|body| then.iter().position(|inside| body.contains(*inside))).collect();
    let once = |places: &Vec<usize>| then.len() == now.len() && places.iter().collect::<BTreeSet<_>>().len() == now.len();
    let places = places.filter(once);
    if places.as_ref().is_some_and(|places| places.iter().enumerate().all(|(now, then)| now == *then)) {
        return None;
    }
    Some(places)
}

/// `text`, a design whose format `is_one` picks, saved while the regions of a sketch were listed in
/// the order `former`, with the names of the bodies of each feature that takes every region put in
/// today's order, so that each body keeps its name; `None` when none moves. Such a feature names
/// its bodies in the order of the list and holds no number of a region to rewrite ([`follow`]).
/// Where a body's own name can't be told, the feature says to check them ([`ToCheck::bodies`]): a
/// wall along the outlines, and a pattern or mirror that copies such a feature into bodies.
pub(crate) fn keep_body_names(text: &str, former: ListOrder, is_one: impl Fn(u32) -> bool) -> crate::Result<Option<String>> {
    let Some(mut design) = DesignText::read(text) else { return Ok(None) };
    let version = design.field("format").as_ref().and_then(Value::as_str).and_then(crate::format::version_of);
    if !version.is_some_and(is_one) {
        return Ok(None);
    }
    // Deserialize directly: calling the public reader here would reenter upgrades.
    let Ok(mut doc) = crate::format::typed(text) else {
        return Ok(None);
    };
    let mut drawn: BTreeMap<u64, Option<crate::SolvedSketch>> = BTreeMap::new();
    // The features whose bodies come in another order now.
    let mut moved: BTreeSet<u64> = BTreeSet::new();
    let mut named: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (index, feature) in doc.features.iter().enumerate() {
        let several = feature.body_names.len() > 1;
        if let crate::FeatureKind::Pattern { features, .. } | crate::FeatureKind::Mirror { features, .. } = &feature.kind {
            if features.iter().any(|copied| moved.contains(&copied.0)) {
                moved.insert(feature.id);
                if several {
                    crate::former_names::check_bodies(feature.id, true);
                }
            }
            continue;
        }
        let Some((sketch, sel)) = takes_every_region(feature).filter(|_| several) else { continue };
        let solved = drawn.entry(sketch).or_insert_with(|| {
            let feature = doc.features.iter().find(|f| f.id == sketch)?;
            let crate::FeatureKind::Sketch { sketch, .. } = &feature.kind else { return None };
            Some(as_saved(feature, sketch))
        });
        let Some(places) = solved.as_ref().and_then(|drawn| former_places(drawn, &sel, former)) else { continue };
        moved.insert(feature.id);
        crate::former_names::check_bodies(feature.id, false);
        // One body of each region, named by its place; a patch goes on with its other loops.
        let one_each = match &feature.kind {
            crate::FeatureKind::Extrude { thin, .. } => thin.is_none(),
            crate::FeatureKind::Revolve { .. } | crate::FeatureKind::Sweep { .. } | crate::FeatureKind::SheetBase { .. } => true,
            _ => false,
        };
        let patch = matches!(feature.kind, crate::FeatureKind::Patch { .. });
        let names = feature.body_names.len();
        match places.filter(|places| (one_each && names == places.len()) || (patch && names >= places.len())) {
            Some(places) => {
                named.insert(index, places);
            }
            None => crate::former_names::check_bodies(feature.id, true),
        }
    }
    for (index, places) in named {
        let Some(feature) = doc.features.get_mut(index) else { continue };
        let in_order_now = |names: &[String]| -> Vec<String> {
            let first = places.iter().map(|then| names.get(*then).cloned().unwrap_or_default());
            first.chain(names.iter().skip(places.len()).cloned()).collect()
        };
        feature.body_names = in_order_now(&feature.body_names);
        feature.requested_body_names = crate::Feature::requests(&in_order_now(&feature.requested_body_names));
        let now = serde_json::to_value(&*feature).map_err(|e| crate::DocError::Invalid(format!("design file: {e}")))?;
        design.edit(index, |saved| *saved = now)?;
    }
    if design.changed { design.text("").map(Some) } else { Ok(None) }
}

/// `sketch` of `feature` with its points where the design saved them, to find its regions in. The
/// solver's report is of no account here.
fn as_saved(feature: &crate::Feature, sketch: &Sketch) -> crate::SolvedSketch {
    crate::SolvedSketch {
        feature: feature.id,
        name: feature.name.clone(),
        plane: solidcraft_values::Plane::XY,
        sketch: sketch.clone(),
        report: solidcraft_sketch::solve(&mut sketch.clone()),
        profiles: solidcraft_sketch::find_profiles(sketch),
        profiles_3d: Vec::new(),
        ends: Default::default(),
        guessed_side_names: feature.guessed_side_names,
    }
}

/// Adds to `places` the places `sel` picks profiles at.
fn places_picked(sel: &crate::ProfileSel, places: &mut BTreeSet<usize>) {
    match sel {
        crate::ProfileSel::Indices { indices } => places.extend(indices),
        crate::ProfileSel::Mixed { picks } => picks.iter().for_each(|pick| places_picked(pick, places)),
        _ => {}
    }
}

impl crate::Document {
    /// The regions of [`crate::Document::regions_to_check`] that `feature` still picks by place.
    fn regions_still_to_check(&self, feature: &crate::Feature) -> Vec<(u64, usize)> {
        let Some(regions) = self.regions_to_check.get(&feature.id) else { return Vec::new() };
        let mut picked: BTreeMap<u64, BTreeSet<usize>> = BTreeMap::new();
        for (sketch, sel) in feature.kind.profile_sels() {
            places_picked(sel, picked.entry(sketch).or_default());
        }
        regions.regions.iter().filter(|(sketch, place)| picked.get(sketch).is_some_and(|p| p.contains(place))).copied().collect()
    }

    /// Whether the stored body names of the feature `id` stand against those in `result`, which holds
    /// its bodies in the order another build made them in: pinned from there, they would name other
    /// bodies once this build makes the feature again.
    pub fn stored_names_stand(&self, id: u64, result: &crate::FeatureResult) -> bool {
        result.results.is_none() && self.regions_to_check.get(&id).is_some_and(|check| check.names)
    }

    /// Whether the bodies of `feature` may have changed names ([`ToCheck::bodies`]).
    fn bodies_to_check(&self, feature: &crate::Feature) -> bool {
        !feature.suppressed && self.regions_to_check.get(&feature.id).is_some_and(|check| check.bodies)
    }

    /// `warning` of `feature` and its `location`, with what is to be said of the regions it picks
    /// that may be others than the ones saved: at a point inside each, in the sketches of `before`,
    /// the model the feature starts from.
    /// Where its bodies may have changed names, that too, at the bodies in `after`, the model it
    /// makes.
    pub(crate) fn with_regions_to_check(
        &self,
        feature: &crate::Feature,
        before: &crate::ModelState,
        after: &crate::ModelState,
        mut warning: Option<String>,
        location: Option<Arc<FailureLocation>>,
    ) -> (Option<String>, Option<Arc<FailureLocation>>) {
        let regions = self.regions_still_to_check(feature);
        let bodies: Vec<&crate::ModelBody> =
            if self.bodies_to_check(feature) { after.bodies.iter().filter(|b| b.feature == feature.id).collect() } else { Vec::new() };
        if regions.is_empty() && bodies.is_empty() {
            return (warning, location);
        }
        if !regions.is_empty() {
            crate::eval::append_warning(&mut warning, check_region_words(&feature.name));
        }
        if !bodies.is_empty() {
            crate::eval::append_warning(&mut warning, check_bodies_words(&feature.name));
        }
        let inside = |&(sketch, place): &(u64, usize)| {
            let drawn = before.sketch(sketch)?;
            let at = drawn.profiles.get(place)?.region.interior_point();
            Some(Site::point(drawn.plane.to_world(at)).located())
        };
        let of_body = |b: &&crate::ModelBody| Site { face: Some(0), body: Some(b.body.clone()), ..Site::default() }.located();
        let mut places = location.map(Arc::unwrap_or_clone).into_iter().chain(regions.iter().filter_map(inside)).chain(bodies.iter().map(of_body));
        let location = places.next().map(|mut first| {
            first.more.extend(places);
            Arc::new(first)
        });
        (warning, location)
    }

    /// The same words for every feature they are said of, for a design opened inside another.
    pub fn regions_to_check_said(&self) -> impl Iterator<Item = String> {
        self.features.iter().flat_map(|f| {
            let regions = (!self.regions_still_to_check(f).is_empty()).then(|| check_region_words(&f.name));
            regions.into_iter().chain(self.bodies_to_check(f).then(|| check_bodies_words(&f.name)))
        })
    }
}
