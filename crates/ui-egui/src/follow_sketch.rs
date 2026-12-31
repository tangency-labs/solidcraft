//! Follow Sketch (Extrude and Revolve, #8200): the feature takes what is drawn in its sketch, worked
//! out again on every rebuild, in place of the profiles picked in the window. A profile drawn later
//! is then part of it. Ticking it takes every profile the sketch has now, as a click on the sketch in
//! the Browser does; picking or clearing one afterwards goes back to a list.

use serde_json::{Value, json};
use solidcraft_engine::doc::{FeatureKind, ProfileSel};
use solidcraft_engine::{Sel, Session};

use crate::dialogs::{Dialog, Kind};

/// Its key in the dialog's `extra`: the sketch and the picks it was ticked with, or false once
/// unticked. Absent while untouched.
pub(crate) const KEY: &str = "follow_sketch";

/// The one sketch all the picked profiles lie in, and which they are, sorted.
fn picked(d: &Dialog) -> Option<(u64, Vec<usize>)> {
    let items = &d.inputs.first()?.items;
    let mut at = None;
    let mut picks = Vec::new();
    for item in items {
        let Sel::Profile { sketch, index } = item else { return None };
        if at.is_some_and(|k| k != *sketch) {
            return None;
        }
        at = Some(*sketch);
        picks.push(*index);
    }
    picks.sort_unstable();
    at.map(|sketch| (sketch, picks))
}

/// Whether the window offers it: a solid Extrude or a Revolve of the profiles of one sketch. A thin
/// wall names the sides of the curves it has now, so it takes picked profiles.
pub(crate) fn offered(d: &Dialog) -> bool {
    matches!(d.kind, Kind::Extrude { thin: false, .. } | Kind::Revolve { .. }) && picked(d).is_some()
}

/// Whether the feature being edited follows its sketch already.
fn saved(s: &Session, d: &Dialog, sketch: u64) -> bool {
    let feature = d.editing.as_ref().and_then(|(id, _)| s.doc.feature(*id));
    matches!(feature.map(|f| &f.kind), Some(FeatureKind::Extrude { sketch: at, profiles, .. } | FeatureKind::Revolve { sketch: at, profiles, .. })
        if at.0 == sketch && (*profiles == ProfileSel::All || profiles.is_drawn_material()))
}

/// Whether it is on: ticked, with the picks as they were then, or kept from the edited feature.
pub(crate) fn on(s: &Session, d: &Dialog) -> bool {
    let Some((sketch, picks)) = picked(d) else { return false };
    match d.extra.get(KEY) {
        Some(kept) => *kept == json!({"sketch": sketch, "picks": picks}),
        None => !d.profile_selection_changed && !d.profiles_picked_in.contains(&sketch) && saved(s, d, sketch),
    }
}

/// Tick or untick it.
pub(crate) fn set(s: &Session, d: &mut Dialog, on: bool) {
    let Some((sketch, _)) = picked(d) else { return };
    if on {
        let all = crate::dialogs::sketch_profiles(s, sketch);
        if let Some(input) = d.inputs.first_mut().filter(|_| !all.is_empty()) {
            input.items = all;
        }
    }
    let kept = if on { picked(d).map(|(sketch, picks)| json!({"sketch": sketch, "picks": picks})) } else { None };
    d.extra.insert(KEY.into(), kept.unwrap_or(json!(false)));
}

/// Whether it was unticked in this window: an edited feature then saves the profiles it has now.
pub(crate) fn unticked(d: &Dialog) -> bool {
    d.extra.get(KEY) == Some(&Value::Bool(false))
}

/// What it asks for, in the window's commands.
pub(crate) fn apply(d: &Dialog, commands: &mut [(String, Value)]) {
    let ticked =
        offered(d) && d.extra.get(KEY).is_some_and(|kept| picked(d).is_some_and(|(at, picks)| *kept == json!({"sketch": at, "picks": picks})));
    for (_, params) in commands {
        let Some(params) = params.as_object_mut() else { continue };
        params.remove(KEY);
        if ticked && params.contains_key("profiles") {
            params.insert("profiles".into(), json!(ProfileSel::DrawnMaterialFilled));
        }
    }
}
