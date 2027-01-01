//! The rules between spots that a weld's builder cannot tell alone (#24180 W47): what the sheets are made of is
//! the design's, and the pitch between the spots of two welds goes over the welds whose beads the session holds:
//! imported spots are saved one a weld, and no weld's builder knows of another weld.

use super::{Built, WeldPreview, shape_of, untouched};
use crate::Session;
use solidcraft_doc::weld::WeldSettings;
use solidcraft_doc::weld_build::{Metal, SpotLaid, SpotsNear, WeldNotice, spots_laid, spots_told_by_metal, spots_too_near};
use solidcraft_doc::{DEFAULT_MATERIAL, Mat, ModelState, apply_point};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// The parts `settings` is picked on, and those its beads, as `built`, touch besides.
fn sheets<'a>(settings: &'a WeldSettings, built: Option<&'a Built>) -> BTreeSet<&'a str> {
    let picked = settings.picks.values().flatten().filter_map(|p| p.body.as_deref());
    picked.chain(built.into_iter().flat_map(|b| &b.touches).map(String::as_str)).collect()
}

/// The rules between spots among `notices`, in words.
pub(super) fn rules(notices: &[WeldNotice]) -> Vec<String> {
    notices.iter().filter(|n| matches!(n, WeldNotice::SpotRule(_))).filter_map(WeldNotice::text).collect()
}

/// What a builder told of beads now carried by `m`: where its spots lie goes with them.
pub(super) fn carried(notices: &Arc<[WeldNotice]>, m: &Mat) -> Arc<[WeldNotice]> {
    if !notices.iter().any(|n| matches!(n, WeldNotice::SpotLaid(_))) {
        return notices.clone();
    }
    let moved = |n: &WeldNotice| match n {
        WeldNotice::SpotLaid(laid) => WeldNotice::SpotLaid(Box::new(SpotLaid {
            at: apply_point(m, laid.at.into()).into(),
            layers: laid.layers.iter().map(|&p| apply_point(m, p.into()).into()).collect(),
            ..SpotLaid::clone(laid)
        })),
        other => other.clone(),
    };
    notices.iter().map(moved).collect()
}

impl Session {
    /// What each part of `world` is made of, for the rules between spots; `None` where no material is given to it.
    fn metals<'a>(&'a self, world: &'a ModelState) -> impl Fn(&str) -> Option<Metal> + 'a {
        // (asked for every spot of a design of a thousand)
        let known = RefCell::new(BTreeMap::<String, Option<Metal>>::new());
        move |part: &str| {
            if let Some(metal) = known.borrow().get(part) {
                return *metal;
            }
            let material = world.body(part).and_then(|body| self.doc.resolved_body_material(body.definition_name()));
            let metal = material.filter(|m| *m != DEFAULT_MATERIAL).map(Metal::named);
            known.borrow_mut().insert(part.to_owned(), metal);
            metal
        }
    }

    /// `notices` of a weld built on `world`, the rules between its spots told for what the sheets are made of; `None`
    /// where they stand as they are.
    pub(crate) fn spots_by_metal(&self, notices: &[WeldNotice], world: &ModelState) -> Option<Vec<WeldNotice>> {
        spots_told_by_metal(notices, self.metals(world))
    }

    /// The same in `notes`, the words of `notices`: `None` where they stand as they are.
    pub(crate) fn spot_notes_by_metal(&self, notes: &mut Vec<String>, notices: &[WeldNotice], world: &ModelState) -> Option<Vec<WeldNotice>> {
        let by_metal = self.spots_by_metal(notices, world)?;
        let for_steel = rules(notices);
        notes.retain(|note| !for_steel.contains(note));
        notes.extend(rules(&by_metal));
        Some(by_metal)
    }

    /// `preview`, built on `world`, as the Weld panel tells it: the rules between spots for what the sheets are made
    /// of.
    pub fn preview_by_metal(&self, mut preview: WeldPreview, world: &ModelState) -> WeldPreview {
        if let Some(notices) = self.spot_notes_by_metal(&mut preview.notes, &preview.notices, world) {
            preview.notices = notices.into();
        }
        preview
    }

    /// In words, the worst place where the spots of a weld lie too near those of another weld on a
    /// common sheet: `settings` as built on `world`, which told `notices`; `id` where it is placed.
    /// Welds suppressed, not built, or not built again since their parts changed are not compared.
    pub fn spots_beside_told(&self, id: Option<u64>, settings: &WeldSettings, notices: &[WeldNotice], world: &Arc<ModelState>) -> Option<String> {
        let made_of = self.metals(world);
        let own: Vec<SpotLaid> = spots_laid(notices).into_iter().map(|laid| laid.by_metal(&made_of)).collect();
        if own.is_empty() {
            return None;
        }
        let held = self.weld_beads.lock().ok()?;
        let on = sheets(settings, id.and_then(|id| held.built.get(&id)));
        let near = |weld: &solidcraft_doc::weld::WeldRecord| -> Option<(String, SpotsNear)> {
            let built = held.built.get(&weld.id).filter(|b| b.beads.is_ok() && b.failed.is_none())?;
            let near = spots_too_near(&own, &built.notices, &made_of)?;
            let same_sheet = !on.is_disjoint(&sheets(&weld.settings, Some(built)));
            (same_sheet && shape_of(&built.settings) == shape_of(&weld.settings) && untouched(built, world)).then(|| (weld.name(), near))
        };
        let others = self.doc.welds.iter().filter(|w| Some(w.id) != id && !w.suppressed);
        let (name, worst) = others.filter_map(near).min_by(|(_, a), (_, b)| a.share().total_cmp(&b.share()))?;
        Some(worst.text(&name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Beads carried 30 along x and 5 up: the spot is there too, and a notice of no place is as it was.
    #[test]
    fn a_carried_spot_is_told_where_it_went_w47() {
        let spot = |at| WeldNotice::SpotLaid(Box::new(SpotLaid { spot: 1, at, sheet: 1.0, pitch: Some(16.0), ..Default::default() }));
        let told: Arc<[WeldNotice]> = Arc::from([spot([1.0, 2.0, 3.0]), WeldNotice::AllAround]);
        let by: Mat = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [30.0, 0.0, 5.0, 1.0]];
        assert_eq!(carried(&told, &by)[..], [spot([31.0, 2.0, 8.0]), WeldNotice::AllAround]);
    }
}
