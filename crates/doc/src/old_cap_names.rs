//! Names of the caps of two-sided extrudes in designs from before format 52 (#37119).
//!
//! Those builds named both caps by the height they lie at, so where both ends lie on one side of
//! the sketch both were `F2:top` (or `F2:bottom`), told apart by a number, the lower one first, or
//! by the faces around them. Since then the lower cap is `bottom` and the upper `top`
//! (`format/v52/two-sided-cut-cap-names.rs`). A name alone does not say which way it is meant, so
//! each feature of such a design lists the names it still has from then
//! ([`crate::Feature::old_cap_names`]), and only those are read the old way. Once the design is
//! evaluated, [`renamed`] gives them their name of today, so that no later edit has to tell them.

use std::cell::RefCell;
use std::collections::BTreeSet;

use cad_values::Vec3;
use serde_json::Value;

use crate::name_lookup::{face_named_as_both_caps, split_top_level_bars};
use crate::persistent_name::written_now;
use crate::piece_names::strip_edge_number;
use crate::{Document, Feature, FeatureKind, Model, ModelState};

thread_local! {
    /// The old names of the feature being evaluated, as [`written_now`] writes them.
    static OLD: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Read `names` the old way while the returned guard lives: around a feature's evaluation.
pub(crate) fn reading(names: &[String]) -> Reading {
    let names = names.iter().map(|name| written_now(name).to_string()).collect();
    Reading(OLD.with(|old| old.replace(names)))
}

/// Restores what [`reading`] replaced when it is dropped.
pub(crate) struct Reading(Vec<String>);

impl Drop for Reading {
    fn drop(&mut self) {
        OLD.with(|old| old.replace(std::mem::take(&mut self.0)));
    }
}

/// Whether the feature being evaluated has `name` (a face's, as [`written_now`] writes it) from before.
pub(crate) fn is_old(name: &str) -> bool {
    OLD.with(|old| old.borrow().iter().any(|known| known == name))
}

/// Have each feature of `doc`, just read from a design from before format 52, list the names it has
/// of the caps of two-sided extrudes.
pub(crate) fn mark(doc: &mut Document) {
    let two_sided: BTreeSet<String> = doc
        .features
        .iter()
        .filter(|f| matches!(&f.kind, FeatureKind::Extrude { extent, .. } if extent.distance2.is_some()))
        .map(|f| format!("F{}", f.id))
        .collect();
    if two_sided.is_empty() {
        return;
    }
    let of_a_cap = |part: &str| {
        let root = part.split(['#', '@']).next().unwrap_or(part);
        root.split_once(':').is_some_and(|(feature, role)| matches!(role, "top" | "bottom") && two_sided.contains(feature))
    };
    for f in &mut doc.features {
        let Ok(mut v) = serde_json::to_value(&*f) else { continue };
        let mut found = BTreeSet::new();
        each_name(&mut v, None, &mut |name, _| {
            found.extend(split_top_level_bars(strip_edge_number(name)).into_iter().filter(|part| of_a_cap(part)).map(str::to_string));
        });
        f.old_cap_names = found.into_iter().collect();
    }
}

impl Document {
    /// Whether `self` has an active (unsuppressed and before any history marker) Unstitch without
    /// explicit face picks whose piece names have not yet been settled (#42831).
    pub fn has_active_unsettled_unstitch(&self) -> bool {
        !self.unstitch_names_unsettled.is_empty()
            && self.features.iter().enumerate().any(|(at, f)| {
                !f.suppressed
                    && self.marker.is_none_or(|m| at < m)
                    && matches!(&f.kind, crate::FeatureKind::Unstitch { faces, .. } if faces.is_empty())
                    && self.unstitch_names_unsettled.contains(&f.id)
            })
    }

    /// Whether an open has names an older build gave to settle: of the pieces joins split bodies
    /// into, of the caps of two-sided extrudes, of the faces of rounds, or of active unstitched
    /// pieces, or whether a converted mesh's parts can be united.
    pub fn has_names_to_settle(&self) -> bool {
        self.pieces_named_before
            || self.rounds_named_before
            || self.has_active_unsettled_unstitch()
            || self.features.iter().any(|f| !f.old_cap_names.is_empty() || crate::mesh_parts::is_unsettled(f))
    }
}

/// `doc` with the old names of its features given as today, each looked up in `model`, its
/// evaluation, on the bodies the feature was made on. So are those of a feature that is suppressed or
/// fails, so that an edit made before it builds has nothing to tell either. A name that does not say
/// its cap there, or of an extrude that did not build, stays as it is and listed. `None` when that
/// changes nothing.
pub fn renamed(doc: &Document, model: &Model) -> Option<Document> {
    if doc.features.iter().all(|f| f.old_cap_names.is_empty()) {
        return None;
    }
    let mut out = doc.clone();
    let mut changed = false;
    for f in out.features.iter_mut().filter(|f| !f.old_cap_names.is_empty()) {
        if let Some(new) = feature_renamed(f, model) {
            *f = new;
            changed = true;
        }
    }
    changed.then_some(out)
}

/// The bodies as they are after feature `id`, where it built.
fn built(model: &Model, id: u64) -> Option<&ModelState> {
    model.result(id).filter(|r| !r.skipped && r.error.is_none()).map(|r| &*r.state)
}

/// The faces around a piece of a cap that its name says (`[F2:side:l2,F3:+x]`), if any.
fn around(name: &str) -> &str {
    name.find('[').and_then(|at| name.get(at..)).unwrap_or_default()
}

fn feature_renamed(f: &Feature, model: &Model) -> Option<Feature> {
    let before = model.state_before(f.id);
    let builds = built(model, f.id).is_some();
    let _old = reading(&f.old_cap_names);
    let (mut kept, mut v) = (BTreeSet::new(), serde_json::to_value(f).ok()?);
    let faces = f.kind.face_points();
    let mut rename = |name: &mut String, pick: Option<Vec3>| {
        let known = strip_edge_number(name);
        let mut parts: Vec<String> = split_top_level_bars(known).into_iter().map(str::to_string).collect();
        let mut any = false;
        for part in &mut parts {
            if !f.old_cap_names.contains(part) {
                continue;
            }
            let shared = |state: &ModelState| state.bodies.iter().any(|b| crate::name_lookup::shares_cap_name(b, part));
            let extrude = part.split(':').next().and_then(|id| id.strip_prefix('F')?.parse().ok());
            let Some(made) = extrude.and_then(|id| built(model, id)) else {
                kept.insert(part.clone());
                continue;
            };
            // The caps of an extrude with its ends on both sides of the sketch never shared a name:
            // it means the same today.
            if !shared(made) {
                continue;
            }
            if !shared(&before) {
                if !builds {
                    kept.insert(part.clone());
                }
                continue;
            }
            match face_named_as_both_caps(before.bodies.iter(), part, pick) {
                // Before the feature builds, a cut between it and the extrude may be off too: the cap
                // is in other pieces than it was picked on, and the name of one is not the one meant.
                Some(now) if !builds && around(&now) != around(part) => {
                    kept.insert(part.clone());
                }
                Some(now) => {
                    any |= *part != now;
                    *part = now;
                }
                None => {
                    kept.insert(part.clone());
                }
            }
        }
        if any {
            let number = name.get(known.len()..).unwrap_or_default().to_string();
            if parts.len() > 1 {
                parts.sort_unstable();
            }
            *name = parts.join("|") + &number;
        }
    };
    if let Some(fields) = v.as_object_mut() {
        fields.remove("old_cap_names");
    }
    each_picked_name(&mut v, faces, &mut rename);
    let mut new: Feature = serde_json::from_value(v).ok()?;
    new.old_cap_names = kept.into_iter().collect();
    (new != *f).then_some(new)
}

/// [`each_name`] of the saved feature `v`, whose names in lists go with the points in its own order:
/// `faces`, where its faces were picked, and its edges' own.
pub(crate) fn each_picked_name(v: &mut Value, faces: Vec<Vec3>, rename: &mut impl FnMut(&mut String, Option<Vec3>)) {
    if let Some(fields) = v.as_object_mut() {
        let edges: Vec<Option<Vec3>> = fields.get("edges").and_then(Value::as_array).map(|e| e.iter().map(point).collect()).unwrap_or_default();
        for (key, at) in [("face_names", faces.into_iter().map(Some).collect()), ("edge_names", edges)] {
            let Some(Value::Array(names)) = fields.get_mut(key) else { continue };
            for (i, name) in names.iter_mut().enumerate() {
                if let Value::String(name) = name {
                    rename(name, at.get(i).copied().flatten());
                }
            }
        }
        fields.iter_mut().filter(|(key, _)| !matches!(key.as_str(), "face_names" | "edge_names")).for_each(|(_, v)| each_name(v, None, rename));
    }
}

/// Every string in `v`, with the point picked beside it: `at` or `point` of the same object, or of
/// its `source`.
pub(crate) fn each_name(v: &mut Value, pick: Option<Vec3>, name: &mut impl FnMut(&mut String, Option<Vec3>)) {
    match v {
        Value::String(s) => name(s, pick),
        Value::Array(list) => list.iter_mut().for_each(|v| each_name(v, pick, name)),
        Value::Object(fields) => {
            let own = |fields: &serde_json::Map<String, Value>| ["at", "point"].iter().find_map(|key| fields.get(*key).and_then(point));
            let here = own(fields).or_else(|| fields.get("source").and_then(Value::as_object).and_then(own));
            fields.values_mut().for_each(|v| each_name(v, here, name));
        }
        _ => {}
    }
}

fn point(v: &Value) -> Option<Vec3> {
    let [x, y, z] = v.as_array()?.as_slice() else { return None };
    Some(Vec3::new(x.as_f64()?, y.as_f64()?, z.as_f64()?))
}
