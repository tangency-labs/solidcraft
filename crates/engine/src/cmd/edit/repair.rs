//! The read and the edit share one enumeration of saved inputs. A point is only a target
//! when the caller picked it. In particular it never finds a substitute for a lost name.

use std::collections::BTreeSet;

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_doc::persistent_name::{Base, EdgeName, FaceName, Role, Suffix, same_edge, same_face};
use solidcraft_doc::{Document, Feature, FeatureKind, ModelBody, ModelState, PlaneRef, naming};

use super::{bad, feature_id, reply};
use crate::schema::edit::{
    FeatureRef, ReferenceChange, ReferencePick, ReferenceSource, ReferenceTarget, ReferenceUse, ReplaceReferenceParams, ReplaceReferenceResult,
};
use crate::{EngineError, Result, Session};

const CMD: &str = "timeline.replace_reference";

#[derive(Clone, Copy)]
struct Slot<'a> {
    input: &'static str,
    index: usize,
    point: Vec3,
    name: &'a str,
    body: Option<&'a str>,
}

impl Slot<'_> {
    fn edge(self) -> bool {
        self.input == "edges"
    }

    fn same(self, other: Slot<'_>) -> bool {
        if self.edge() != other.edge() || self.name.is_empty() || other.name.is_empty() {
            return false;
        }
        if let (Some(a), Some(b)) = (self.body, other.body)
            && a != b
        {
            return false;
        }
        if self.edge() { same_edge(self.name, other.name) } else { same_face(self.name, other.name) }
    }

    fn faces(self) -> Vec<FaceName> {
        let name = naming::legacy_name(self.name).unwrap_or(self.name);
        if self.edge() { EdgeName::parse(name).map(|edge| edge.faces).unwrap_or_default() } else { FaceName::parse(name).into_iter().collect() }
    }

    fn copies(self) -> BTreeSet<(u64, u32)> {
        let mut copies = BTreeSet::new();
        for face in self.faces() {
            for suffix in face.suffixes {
                if let Suffix::Copy { feature, instance } = suffix {
                    copies.insert((feature.0, instance));
                }
            }
        }
        copies
    }

    fn describe(self, doc: &Document, f: &Feature) -> ReferencePick {
        let kind = if self.edge() { "edge" } else { "face" };
        let labels: Vec<_> = self.faces().iter().filter_map(|face| origin(doc, face)).collect();
        let origin = if labels.is_empty() { format!("{} · {kind} {}", f.name, self.index + 1) } else { labels.join(" / ") };
        ReferencePick {
            input: self.input.to_owned(),
            index: self.index,
            kind: kind.to_owned(),
            point: [self.point.x, self.point.y, self.point.z],
            name: self.name.to_owned(),
            origin,
            body: self.body.map(str::to_owned),
            component: f.component,
        }
    }
}

fn origin(doc: &Document, face: &FaceName) -> Option<String> {
    let maker = doc.feature(face.feature()?.0)?;
    let Base::Made { role, .. } = &face.base else { return Some(maker.name.clone()) };
    let side = match role {
        Role::Side { curve, .. } => {
            let line = curve.strip_prefix('l').and_then(|id| id.parse::<u64>().ok());
            let curve = line.map_or_else(|| curve.to_owned(), |id| format!("line {id}"));
            if let FeatureKind::Extrude { sketch, .. } = &maker.kind
                && let Some(source) = doc.feature(sketch.0)
            {
                return Some(format!("side of {} · {} ({})", source.name, curve, maker.name));
            }
            return Some(format!("side of {} · {curve}", maker.name));
        }
        Role::Top => "top",
        Role::Bottom => "bottom",
        Role::Wall => "wall",
        Role::Base => "base",
        Role::Start => "start",
        Role::End => "end",
        Role::BoxFace { axis, high } => return Some(format!("{} · {}{axis:?}", maker.name, if *high { "+" } else { "−" })),
        _ => return Some(maker.name.clone()),
    };
    Some(format!("{side} of {}", maker.name))
}

fn slots(f: &Feature) -> Vec<Slot<'_>> {
    let mut out = Vec::new();
    if let FeatureKind::Fillet { edges, body, .. } | FeatureKind::Chamfer { edges, body, .. } = &f.kind {
        for (index, p) in edges.iter().enumerate() {
            let name = solidcraft_doc::trusted_edge_name(f, index, p.0).unwrap_or("");
            out.push(Slot { input: "edges", index, point: p.0, name, body: body.as_deref() });
        }
    }
    if let FeatureKind::Fillet { faces, body, .. } | FeatureKind::Shell { faces, body, .. } | FeatureKind::Draft { faces, body, .. } = &f.kind {
        for (index, p) in faces.iter().enumerate() {
            let name = f.face_names.get(index).map_or("", String::as_str);
            out.push(Slot { input: "faces", index, point: p.0, name, body: body.as_deref() });
        }
    }
    if let FeatureKind::ConstructionPlane { plane: PlaneRef::Offset { base, .. } } = &f.kind
        && let PlaneRef::Face { at, name, anchor, .. } = &**base
    {
        let body = anchor.as_ref().map(|a| a.target.body.as_str());
        out.push(Slot { input: "base", index: 0, point: *at, name: name.as_deref().unwrap_or(""), body });
    }
    out
}

pub(super) fn lost(s: &Session, f: &Feature) -> Option<Vec<ReferencePick>> {
    if !matches!(f.kind, FeatureKind::Fillet { .. } | FeatureKind::Chamfer { .. } | FeatureKind::Shell { .. } | FeatureKind::Draft { .. }) {
        return None;
    }
    let before = s.model.state_before(f.id);
    let inputs = slots(f);
    let edges = solidcraft_doc::lost_blend_picks(&s.doc, &before, f);
    let faces = solidcraft_doc::lost_face_picks(&s.doc, &before, f);
    let missing = inputs.into_iter().filter(|pick| {
        if !pick.edge() {
            return faces.binary_search(&pick.index).is_ok();
        }
        match &edges {
            Ok(indices) => indices.binary_search(&pick.index).is_ok(),
            // No target body at all. The regular resolver already distinguishes a suppressed one.
            Err(_) => pick.body.is_some_and(|b| before.body(b).is_none()) || before.bodies.is_empty(),
        }
    });
    Some(missing.map(|pick| pick.describe(&s.doc, f)).collect())
}

fn refused(f: &Feature, why: impl std::fmt::Display) -> EngineError {
    bad(CMD, format!("{}: {why}", f.name))
}

fn checked_feature(s: &Session, id: u64) -> Result<&Feature> {
    let f = s.doc.feature(id).ok_or_else(|| bad(CMD, "unknown feature"))?;
    if f.component != s.active_component || s.active_occurrence_path.as_ref().is_some_and(|path| !path.is_empty()) {
        return Err(refused(f, "edit the owning definition without a placed instance active"));
    }
    if let FeatureKind::ConstructionPlane { plane: PlaneRef::Offset { base, .. } } = &f.kind
        && let PlaneRef::Face { anchor: Some(a), .. } = &**base
        && (a.component != f.component || !a.path.is_empty() || !a.author_path.is_empty() || a.placement.is_some())
    {
        return Err(refused(f, "the base is attached to a different placement"));
    }
    if f.suppressed || s.model.result(id).is_none() {
        return Err(refused(f, "restore this feature and roll the history forward before repairing it"));
    }
    Ok(f)
}

fn uses<'a>(s: &'a Session, from: &ReferenceSource, features: Option<&[FeatureRef]>) -> Result<Vec<(&'a Feature, Slot<'a>, bool)>> {
    let id = feature_id(s, Some(&from.feature.0), CMD)?;
    let source = checked_feature(s, id)?;
    let saved = slots(source)
        .into_iter()
        .find(|p| p.input == from.input && p.index == from.index)
        .ok_or_else(|| refused(source, "no such reference input or index"))?;
    if from.name.as_ref().is_some_and(|n| n != saved.name) {
        return Err(refused(source, "the saved reference changed; inspect it again"));
    }
    let mut selected = BTreeSet::new();
    if let Some(keys) = features {
        if keys.is_empty() || keys.len() > s.doc.features.len() {
            return Err(bad(CMD, "give a nonempty list of features using the reference"));
        }
        for key in keys {
            if !selected.insert(feature_id(s, Some(&key.0), CMD)?) {
                return Err(bad(CMD, "a feature was selected twice"));
            }
        }
    }
    let mut found = Vec::new();
    let mut source_owner = None;
    for f in &s.doc.features {
        if f.component != source.component {
            continue;
        }
        for pick in slots(f) {
            let original = f.id == id && pick.input == saved.input && pick.index == saved.index;
            if original || saved.same(pick) {
                let chosen = features.is_none() || selected.contains(&f.id);
                if chosen {
                    checked_feature(s, f.id)?;
                    if !original {
                        // A shared name alone cannot join picks across a copy or a body transfer.
                        if source_owner.is_none() {
                            let st = s.model.state_before(source.id);
                            source_owner = Some(source_body(&st, source, saved)?.name.clone());
                        }
                        let st = s.model.state_before(f.id);
                        let owner = source_body(&st, f, pick)?;
                        if source_owner.as_ref() != Some(&owner.name) {
                            return Err(refused(f, "the same name refers to a different source body here"));
                        }
                    }
                }
                found.push((f, pick, chosen));
            }
        }
    }
    for id in selected {
        if !found.iter().any(|(f, _, _)| f.id == id) {
            return Err(refused(checked_feature(s, id)?, "does not use this reference in the same component"));
        }
    }
    Ok(found)
}

// Query the bounded edges and faces themselves. A nearest item, the index in a list or a
// coincident endpoint does not identify a replacement. A point on a shared boundary is ambiguous.
fn member(body: &ModelBody, point: Vec3, edge: bool) -> Result<usize> {
    let count = if edge { body.body.edge_count() } else { body.body.face_count() };
    let mut found = None;
    for i in 0..count {
        if i % 256 == 0 && (solidcraft_doc::progress::cancelled() || solidcraft_kernel::watch::cancelled()) {
            return Err(bad(CMD, "cancelled"));
        }
        let on = if edge {
            solidcraft_kernel::edge_distance(&body.body, i, point)?.is_some_and(|d| d <= 1e-6)
        } else {
            body.body.point_lies_on_face(i, point, 1e-6)?.is_some()
        };
        if on && found.replace(i).is_some() {
            return Err(bad(CMD, "ambiguous pick; choose a point inside one face or edge"));
        }
    }
    found.ok_or_else(|| bad(CMD, "no such face or edge at the picked point"))
}

// A lost name can still identify its maker. Never assign a lost pick to the last body left
// in the design just because it is the only one. An offset plane may change its support,
// but the original support still has to be identifiable in this feature's input model.
fn source_body<'a>(st: &'a ModelState, f: &Feature, old: Slot<'_>) -> Result<&'a ModelBody> {
    let unknown = || refused(f, "the source body cannot be established uniquely");
    let owner = if let Some(name) = old.body {
        st.body(name).ok_or_else(unknown)?
    } else {
        let name = naming::legacy_name(old.name).unwrap_or(old.name);
        let faces = old.faces();
        let mut owners = st.bodies.iter().filter(|b| {
            if b.body.is_mesh() || b.component != f.component || name.is_empty() {
                return false;
            }
            if faces.iter().any(|face| face.feature().is_some_and(|id| id.0 == b.feature)) {
                return true;
            }
            if old.edge() { naming::locate_edge(b, name, old.point).is_ok() } else { naming::face_on_body(b, name, old.point).is_some() }
        });
        let owner = owners.next().ok_or_else(unknown)?;
        if owners.next().is_some() {
            return Err(unknown());
        }
        owner
    };
    if owner.body.is_mesh() || owner.source_name.is_some() || owner.component != f.component {
        return Err(unknown());
    }
    if let FeatureKind::ConstructionPlane { plane: PlaneRef::Offset { base, .. } } = &f.kind
        && let PlaneRef::Face { anchor: Some(a), .. } = &**base
        && (a.target.origin_feature != owner.feature || !same_face(&a.target.name, old.name))
    {
        return Err(refused(f, "the original base has changed owner or identity"));
    }
    Ok(owner)
}

fn target(st: &ModelState, f: &Feature, old: Slot<'_>, to: &ReferenceTarget) -> Result<(Vec3, String, usize)> {
    let xyz = match (old.edge(), to.edge, to.face) {
        (true, Some(edge), None) => edge,
        (false, None, Some(face)) => face,
        _ => return Err(refused(f, "pick the same kind of geometry as the saved input")),
    };
    let p = Vec3::new(xyz[0], xyz[1], xyz[2]);
    let b = st.body(&to.body).ok_or_else(|| refused(f, "the replacement body does not exist before this feature"))?;
    if !p.is_finite() || b.body.is_mesh() || b.component != f.component || b.source_name.is_some() {
        return Err(refused(f, "pick real geometry in the same component definition, not an occurrence"));
    }
    let owner = source_body(st, f, old)?;
    if old.input != "base" && owner.name != b.name {
        return Err(refused(f, "the replacement is on a different body"));
    }
    let i = member(b, p, old.edge()).map_err(|why| refused(f, why))?;
    // On a side made from several sketch lines, the name of the line picked, as the features save it.
    let name = if old.edge() { b.picked_edge_name(i, p) } else { b.picked_face_name(i, p) };
    let name = name.filter(|n| !n.is_empty()).ok_or_else(|| refused(f, "this pick has no persistent name"))?;
    if to.name.as_ref().is_some_and(|n| n != &name) {
        return Err(refused(f, "the picked geometry has changed"));
    }
    let replacement = Slot { input: old.input, index: old.index, point: p, name: &name, body: Some(&b.name) };
    if old.copies() != replacement.copies() {
        return Err(refused(f, "the picked geometry belongs to a different pattern or mirror instance"));
    }
    Ok((p, name, i))
}

fn store_name(names: &mut Vec<String>, index: usize, name: &str) -> Result<()> {
    if names.len() <= index {
        names.resize(index + 1, String::new());
    }
    name.clone_into(names.get_mut(index).ok_or_else(|| bad(CMD, "missing reference slot"))?);
    Ok(())
}

fn install(s: &Session, next: &mut Feature, pick: Slot<'_>, to: &ReferenceTarget) -> Result<String> {
    let before = s.model.state_before(next.id);
    let (p, name, index) = target(&before, next, pick, to)?;
    let i = pick.index;
    let missing = || bad(CMD, "the input no longer exists");
    match &mut next.kind {
        FeatureKind::ConstructionPlane { plane: PlaneRef::Offset { base, .. } } => {
            use crate::cmd::sketch::face;
            let PlaneRef::Face { centred, .. } = &**base else { return Err(missing()) };
            let body = s.doc.world_body_name(&before, &to.body, next.component, &[]);
            let value = json!({"face": [p.x, p.y, p.z], "body": body, "index": index});
            let captured = face::capture_on_input(s, &before, &value, CMD, *centred).map_err(|why| bad(CMD, format!("{}: {why}", next.name)))?;
            let matches = match &captured {
                PlaneRef::Face { name: Some(n), anchor: Some(a), .. } => {
                    same_face(n, &name)
                        && a.target.body == to.body
                        && a.component == next.component
                        && a.path.is_empty()
                        && a.author_path.is_empty()
                        && a.placement.is_none()
                }
                _ => false,
            };
            if !matches {
                return Err(refused(next, "the offset plane needs an unambiguous planar face with the picked identity"));
            }
            **base = captured;
        }
        FeatureKind::Fillet { edges, body, .. } | FeatureKind::Chamfer { edges, body, .. } if pick.edge() => {
            // Capture only this slot. Recomputing the whole vector from positions could silently
            // repair another missing pick or change the radii associated with the other edges.
            let names = solidcraft_doc::edge_names_for(&before, body, &[p]);
            if !names.first().is_some_and(|n| same_edge(n, &name)) {
                return Err(refused(next, "the blend would use a different edge"));
            }
            let mut refs = solidcraft_doc::edge_refs(&before, body, &[p]);
            let reference = refs.pop().ok_or_else(|| bad(CMD, "cannot capture the edge bounds"))?;
            if let Some(slot) = next.edge_refs.get_mut(i) {
                *slot = reference;
            } else if next.edge_refs.len() == i {
                next.edge_refs.push(reference);
            }
            *edges.get_mut(i).ok_or_else(missing)? = p.into();
            store_name(&mut next.edge_names, i, &name)?;
        }
        FeatureKind::Fillet { faces, .. } | FeatureKind::Shell { faces, .. } | FeatureKind::Draft { faces, .. } => {
            *faces.get_mut(i).ok_or_else(missing)? = p.into();
            let names = solidcraft_doc::face_point_names(&s.doc, &before, &next.kind, next.component)?;
            if !names.get(i).is_some_and(|n| same_face(n, &name)) {
                return Err(refused(next, "the feature would use a different face"));
            }
            // A sheet of a Midsurface keeps the walls it is between, as when it is picked (#39192).
            let picked = solidcraft_doc::sheet_walls(&s.doc, &before, &next.kind, &names, next.component);
            store_name(&mut next.face_names, i, &name)?;
            let kept = std::mem::take(&mut next.sheet_walls);
            let picks = next.kind.face_points();
            let walls = picks.iter().zip(&next.face_names).enumerate().filter_map(|(slot, (at, face))| {
                let known = if slot == i { &picked } else { &kept };
                known.iter().find(|w| w.at == *at && w.face == *face).cloned()
            });
            next.sheet_walls = walls.collect();
        }
        _ => return Err(missing()),
    }
    Ok(name)
}

impl Session {
    /// Avoid looking up names each time a feature menu opens.
    pub fn has_reference_inputs(&self, id: u64) -> bool {
        self.doc.feature(id).is_some_and(|f| !f.suppressed && !slots(f).is_empty())
    }

    /// All slots covered by this input in document order. The editor offers one checkbox
    /// per feature, but two choices coincide only if they address the same slots.
    pub fn reference_uses(&self, id: u64, pick: &ReferencePick) -> Result<impl Iterator<Item = (u64, &str, &'static str, usize)>> {
        let from = ReferenceSource { feature: FeatureRef(json!(id)), input: pick.input.clone(), index: pick.index, name: Some(pick.name.clone()) };
        let found = uses(self, &from, Some(&[FeatureRef(json!(id))]))?;
        Ok(found.into_iter().map(|(f, slot, _)| (f.id, f.name.as_str(), slot.input, slot.index)))
    }

    /// The saved inputs that can be replaced from the feature menu, in definition order.
    pub fn reference_inputs(&self, id: u64) -> Vec<ReferencePick> {
        let Some(f) = self.doc.feature(id) else { return Vec::new() };
        slots(f).into_iter().map(|p| p.describe(&self.doc, f)).collect()
    }
}

pub(super) fn replace(s: &mut Session, params: &Value) -> Result<Value> {
    let request: ReplaceReferenceParams = serde_json::from_value(params.clone()).map_err(|why| bad(CMD, why.to_string()))?;
    let ReplaceReferenceParams { from, to, features, also, dry_run } = request;
    if s.active_sketch.is_some() || s.doc.marker.is_some() {
        return Err(bad(CMD, "finish the sketch and roll to the end of the history before replacing a reference"));
    }
    if also.len() >= 256 {
        return Err(bad(CMD, "replace at most 256 references together"));
    }
    let needs_pick = to.is_none();
    if needs_pick && (!dry_run || !also.is_empty()) {
        return Err(bad(CMD, "pick the replacement explicitly; only a preview can omit it"));
    }
    let mut trial = s.scratch();
    trial.set_background_checks(false);
    if !needs_pick {
        crate::cmd::old_sections::settle(&mut trial);
    }
    let mut rows = Vec::new();
    let mut touched = BTreeSet::new();
    let more = also.into_iter().map(|ReferenceChange { from, to, features }| (from, Some(to), features));
    for (from, to, features) in std::iter::once((from, to, features)).chain(more) {
        let mut identity: Option<String> = None;
        for (f, slot, selected) in uses(s, &from, features.as_deref())? {
            let mut replacement = None;
            if selected && let Some(target) = &to {
                if !touched.insert((f.id, slot.input, slot.index)) {
                    return Err(refused(f, "the same use was selected twice"));
                }
                let next = trial.doc_mut().feature_mut(f.id).ok_or_else(|| refused(f, "feature no longer present"))?;
                let name = install(s, next, slot, target)?;
                if identity.as_ref().is_some_and(|first| first != &name) {
                    return Err(refused(f, "the pick identifies different geometry here"));
                }
                identity = Some(name);
                replacement = slots(next).into_iter().find(|p| p.input == slot.input && p.index == slot.index).map(|p| {
                    let mut pick = p.describe(&s.doc, next);
                    pick.body = Some(target.body.clone());
                    pick
                });
            }
            rows.push(ReferenceUse { feature: f.id, name: f.name.clone(), from: slot.describe(&s.doc, f), to: replacement, selected });
        }
    }
    if !needs_pick {
        trial.refresh();
        for row in rows.iter().filter(|row| row.selected) {
            let f = checked_feature(&trial, row.feature)?;
            let built = trial.model.result(f.id).ok_or_else(|| refused(f, "the feature was not evaluated"))?;
            if let Some(why) = &built.error {
                return Err(refused(f, why));
            }
            if built.skipped {
                return Err(refused(f, "the feature was skipped"));
            }
            // An earlier change may have removed a later target or changed what the same point
            // denotes. Check the rebuilt input, not just the input before the whole transaction.
            let Some(to) = &row.to else { return Err(refused(f, "missing replacement")) };
            let input = trial.model.state_before(f.id);
            let point = Vec3::new(to.point[0], to.point[1], to.point[2]);
            let owner = input.body(to.body.as_deref().unwrap_or("")).ok_or_else(|| refused(f, "replacement body disappeared"))?;
            let original = s.model.state_before(f.id);
            let changed_owner = original.body(&owner.name).is_none_or(|b| b.feature != owner.feature);
            if owner.component != f.component || owner.source_name.is_some() || changed_owner {
                return Err(refused(f, "the replacement changed owner"));
            }
            let edge = to.kind == "edge";
            // A draft can move a face used by a later fillet. The point need not still lie
            // on it, but a nearby face, a split successor or a new rim is not the selected one.
            let name = if edge {
                naming::locate_edge(owner, &to.name, point).ok().and_then(|hit| owner.picked_edge_name(hit.edge, point))
            } else {
                naming::face_on_body(owner, &to.name, point).and_then(|(i, _)| owner.picked_face_name(i, point))
            };
            if name.as_ref() != Some(&to.name) {
                return Err(refused(f, "the replacement changed after rebuilding an earlier use"));
            }
        }
        if let Some((name, why)) = super::newly_broken_in_history(&s.doc, &s.model, &trial.doc, &trial.model).first() {
            return Err(bad(CMD, format!("{name}: {why}")));
        }
    }
    // Only the enclosing command writes to the live session and takes an undo step.
    let result = reply(CMD, ReplaceReferenceResult { uses: rows, needs_pick, applied: !dry_run })?;
    if !dry_run {
        s.model = trial.model;
        s.set_doc(std::sync::Arc::unwrap_or_clone(trial.doc));
        s.selection.clear();
        s.refresh();
    }
    Ok(result)
}
