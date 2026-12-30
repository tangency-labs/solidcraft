//! Picks of sketch profiles by their place in the sketch's list, followed when the order of that
//! list has changed since the design was saved (`format/pending/tied-profile-order.rs` and
//! `format/pending/tied-profiles-largest-first.rs`).
use crate::design_text::DesignText;
use crate::kernel::FailureLocation;
use crate::kernel::failure::location::Site;
use serde_json::Value;
use solidcraft_geom::prelude::*;
use solidcraft_sketch::{AreaSums, ListOrder, Rounding, Sketch};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Per feature, the regions it picks that may be another than the one saved: each by its sketch and
/// its place there now ([`crate::Document::regions_to_check`]).
pub type RegionsToCheck = BTreeMap<u64, BTreeSet<(u64, usize)>>;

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
        regions.iter().filter(|(sketch, place)| picked.get(sketch).is_some_and(|p| p.contains(place))).copied().collect()
    }

    /// `warning` of `feature` and its `location`, with what is to be said of the regions it picks
    /// that may be others than the ones saved: at a point inside each, in the sketches of `before`,
    /// the model the feature starts from.
    pub(crate) fn with_regions_to_check(
        &self,
        feature: &crate::Feature,
        before: &crate::ModelState,
        mut warning: Option<String>,
        location: Option<Arc<FailureLocation>>,
    ) -> (Option<String>, Option<Arc<FailureLocation>>) {
        let regions = self.regions_still_to_check(feature);
        if regions.is_empty() {
            return (warning, location);
        }
        crate::eval::append_warning(&mut warning, check_region_words(&feature.name));
        let inside = |&(sketch, place): &(u64, usize)| {
            let drawn = before.sketch(sketch)?;
            let at = drawn.profiles.get(place)?.region.interior_point();
            Some(Site::point(drawn.plane.to_world(at)).located())
        };
        let mut places = location.map(Arc::unwrap_or_clone).into_iter().chain(regions.iter().filter_map(inside));
        let location = places.next().map(|mut first| {
            first.more.extend(places);
            Arc::new(first)
        });
        (warning, location)
    }

    /// The same words for every feature they are said of, for a design opened inside another.
    pub fn regions_to_check_said(&self) -> impl Iterator<Item = String> {
        self.features.iter().filter(|f| !self.regions_still_to_check(f).is_empty()).map(|f| check_region_words(&f.name))
    }
}
