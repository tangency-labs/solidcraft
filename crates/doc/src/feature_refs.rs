//! References from a feature to the rest of the design: the sketches it is built from (by id),
//! the features it names (patterned and mirrored features and construction planes by id since
//! #1134, construction axes and points since #28953; frame corner members, still by name) and the bodies it
//! works on (by id, with saved compatibility aliases). The walk (`crate::walk`) is behind
//! `input_sketches`, `remap_refs` and `remap_bodies`.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::walk::Walk;
use crate::{
    BodyId, BodyName, Document, Feature, FeatureId, FeatureKind, FeatureName, Model, ModelBody, ModelState, PathEntry, PatternKind, SketchId,
    SweepRail,
};

/// A saved reference to a definition, or to the definition in a specific placement.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct FeatureBodyReference {
    pub id: BodyId,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub occurrence: Vec<u64>,
}

impl Document {
    /// Alternate producer outputs explicitly assigned to this configured body role.
    /// A shared spelling alone does not establish a role, and each variant keeps its BodyId.
    pub(crate) fn configuration_body_variant_ids(&self, id: BodyId) -> Vec<BodyId> {
        let Some(source) = self.feature(id.feature).filter(|source| source.suppressed && self.configs.active.is_some()) else {
            return Vec::new();
        };
        fn roles(feature: &Feature) -> &[String] {
            if feature.requested_body_names.is_empty() { &feature.body_names } else { &feature.requested_body_names }
        }
        let Some(role) = roles(source)
            .iter()
            .enumerate()
            .find_map(|(slot, name)| (self.body_id_for_output(source.id, slot) == id && !name.is_empty()).then_some(name))
        else {
            return Vec::new();
        };
        self.features
            .iter()
            .filter(|candidate| candidate.id != source.id && !candidate.suppressed && candidate.component == source.component)
            .filter_map(|candidate| {
                let mut slots = roles(candidate).iter().enumerate().filter(|(_, name)| *name == role);
                let (slot, _) = slots.next()?;
                (slots.next().is_none() && self.configuration_variant_producers(source.id, candidate.id))
                    .then(|| self.body_id_for_output(candidate.id, slot))
            })
            .collect()
    }

    fn configured_reference_body<'a>(&self, state: &'a ModelState, id: BodyId) -> Option<&'a ModelBody> {
        let candidates = self.configuration_body_variant_ids(id);
        let mut available = candidates.into_iter().filter_map(|candidate| state.body_by_id(candidate));
        let body = available.next()?;
        available.next().is_none().then_some(body)
    }
}

impl Feature {
    fn body_reference_names(&self) -> BTreeSet<String> {
        self.kind.input_bodies().into_iter().chain(self.participants.iter().cloned()).filter(|name| !name.is_empty()).collect()
    }

    /// Resolve saved operands against the geometry preceding this feature. Compatibility aliases
    /// are carried to evaluators that still accept names, after their identity is checked.
    pub(crate) fn resolve_body_references<'a>(&'a self, doc: &Document, state: &ModelState) -> crate::Result<Cow<'a, Self>> {
        let Some(saved) = doc.feature_body_ids.get(&self.id).filter(|refs| !refs.is_empty()) else { return Ok(Cow::Borrowed(self)) };
        let authored = self.body_reference_names();
        let mut frames = None;
        let mut remap = BTreeMap::new();
        for (alias, reference) in saved {
            if !authored.contains(alias) {
                continue;
            }
            let body = state.body_by_id(reference.id).or_else(|| {
                // Combine's explicitly bound target and tools require their own exact IDs.
                (!doc.combine_body_ids.contains_key(&self.id)).then(|| doc.configured_reference_body(state, reference.id)).flatten()
            });
            let current = if reference.occurrence.is_empty() {
                body.map(|body| body.name.as_str())
            } else {
                let frames = frames.get_or_insert_with(|| doc.body_frames_with_source(state));
                body.and_then(|body| {
                    frames.iter().find(|frame| frame.1 == body.name && frame.3 == reference.occurrence).map(|frame| frame.0.as_str())
                })
            };
            let missing = current.is_none();
            if let Some(name) = current.filter(|name| *name != alias) {
                remap.insert(alias.clone(), name.to_owned());
            }
            if missing && (state.body(alias).is_some() || frames.as_ref().is_some_and(|frames| frames.iter().any(|frame| frame.0 == *alias))) {
                return Err(crate::DocError::Invalid(format!(
                    "the body picked as `{alias}` (B{}.{}) is missing; reselect it",
                    reference.id.feature, reference.id.output
                )));
            }
        }
        if remap.is_empty() {
            return Ok(Cow::Borrowed(self));
        }
        let mut feature = self.clone();
        feature.kind.remap_bodies(&remap);
        for alias in &mut feature.participants {
            if let Some(name) = remap.get(alias) {
                alias.clone_from(name);
            }
        }
        Ok(Cow::Owned(feature))
    }
}

impl Model {
    /// Capture references in their own timeline state, never from the final list of bodies.
    pub fn pin_feature_body_references(&self, doc: &mut Arc<Document>) {
        let mut changes = Vec::new();
        for feature in &doc.features {
            if self.result(feature.id).is_none_or(|result| result.skipped || result.stale || result.is_unkept() || result.error.is_some()) {
                continue;
            }
            let names = feature.body_reference_names();
            let old = doc.feature_body_ids.get(&feature.id);
            if names.is_empty() && old.is_none() {
                continue;
            }
            if old.is_some_and(|old| names.len() == old.len() && names.iter().all(|name| old.contains_key(name))) {
                continue;
            }
            let before = self.state_before(feature.id);
            let mut frames = None;
            let refs: BTreeMap<String, FeatureBodyReference> = names
                .into_iter()
                .filter_map(|name| {
                    let reference = old.and_then(|old| old.get(&name)).cloned().or_else(|| {
                        if let Some(body) = before.body(&name).filter(|body| body.id.feature != 0) {
                            return Some(FeatureBodyReference { id: body.id, occurrence: Vec::new() });
                        }
                        let frames = frames.get_or_insert_with(|| doc.body_frames_with_source(&before));
                        let (_, source, _, path, _) = frames.iter().find(|frame| frame.0 == name)?;
                        let id = before.body(source)?.id;
                        (id.feature != 0).then(|| FeatureBodyReference { id, occurrence: path.clone() })
                    })?;
                    Some((name, reference))
                })
                .collect();
            if (old.is_some() || !refs.is_empty()) && old != Some(&refs) {
                changes.push((feature.id, refs));
            }
        }
        if !doc.feature_body_ids.is_empty() {
            let feature_ids: BTreeSet<_> = doc.features.iter().map(|feature| feature.id).collect();
            if doc.feature_body_ids.keys().any(|id| !feature_ids.contains(id)) {
                Arc::make_mut(doc).feature_body_ids.retain(|id, _| feature_ids.contains(id));
            }
        }
        for (id, refs) in changes {
            let current = &mut Arc::make_mut(doc).feature_body_ids;
            if refs.is_empty() {
                current.remove(&id);
            } else {
                current.insert(id, refs);
            }
        }
    }
}

/// A reference a feature holds: `S` is `&SketchId` or `&mut SketchId`, and so on. `Feature`
/// carries a feature id (pattern and mirror seeds, construction planes, axes and points);
/// `FeatureName` carries a feature name, for the references that are still keyed by name (frame
/// corner members).
pub(crate) enum Ref<S, F, N, B> {
    Sketch(S),
    Feature(F),
    FeatureName(N),
    Body(B),
}

impl Document {
    /// A Break or Trim cut curve `curve` of sketch `sketch` into `pieces`: every feature that
    /// lists the curve now lists all of them.
    pub fn follow_split_curve(&mut self, sketch: u64, curve: &str, pieces: &[String]) {
        let changed: Vec<(u64, FeatureKind)> = self
            .features
            .iter()
            .filter_map(|f| {
                let mut kind = f.kind.clone();
                kind.follow_split_curve(sketch, curve, pieces);
                (kind != f.kind).then_some((f.id, kind))
            })
            .collect();
        for (id, kind) in changed {
            if let Some(f) = self.feature_mut(id) {
                f.kind = kind;
            }
        }
    }
}

impl FeatureKind {
    /// A Break or Trim cut curve `curve` of sketch `sketch` into `pieces` (in order along it):
    /// every list of curves that names it names all the pieces instead, so a path, a wall or a
    /// sheet drawn along it keeps its whole run.
    fn follow_split_curve(&mut self, sketch: u64, curve: &str, pieces: &[String]) {
        let ids = |of: u64, list: &mut Vec<String>| {
            if of == sketch
                && let Some(i) = list.iter().position(|c| c == curve)
            {
                list.splice(i..=i, pieces.iter().cloned());
            }
        };
        let entries = |path_sketch: SketchId, list: &mut Vec<PathEntry>| {
            let found = list.iter().position(|e| {
                let (of, c) = e.split(path_sketch);
                of.0 == sketch && c == curve
            });
            if let Some(i) = found {
                let new: Vec<PathEntry> = match list.get(i) {
                    Some(PathEntry::OfSketch { sketch: of, .. }) => {
                        pieces.iter().map(|c| PathEntry::OfSketch { sketch: *of, curve: c.clone() }).collect()
                    }
                    _ => pieces.iter().map(|c| PathEntry::OfPathSketch(c.clone())).collect(),
                };
                list.splice(i..=i, new);
            }
        };
        let rails = |rails: &mut Vec<SweepRail>| {
            for r in rails {
                entries(r.sketch, &mut r.curves);
            }
        };
        match self {
            FeatureKind::Extrude { sketch: s, thin: Some(thin), .. } => ids(s.0, &mut thin.curves),
            FeatureKind::Loft { rails: r, centerline, .. } => {
                rails(r);
                if let Some(line) = centerline {
                    entries(line.sketch, &mut line.curves);
                }
            }
            FeatureKind::Sweep { path_sketch, path, rails: r, .. } => {
                entries(*path_sketch, path);
                rails(r);
            }
            FeatureKind::SurfaceSweep { sketch: s, curves, path_sketch, path, rails: r, .. } => {
                ids(s.0, curves);
                ids(path_sketch.0, path);
                rails(r);
            }
            FeatureKind::Pipe { path_sketch, path, .. } | FeatureKind::Pattern { pattern: PatternKind::Path { path_sketch, path, .. }, .. } => {
                ids(path_sketch.0, path)
            }
            FeatureKind::SolidSweep { path_sketch: Some(path_sketch), path, .. } => ids(path_sketch.0, path),
            FeatureKind::Split { sketch: Some(s), line, curves, .. } => {
                if s.0 == sketch && line.as_deref() == Some(curve) {
                    // `line` stays one of the pieces; the others join its chain.
                    let mut rest = pieces.to_vec();
                    if let Some(i) = rest.iter().position(|p| p == curve) {
                        rest.remove(i);
                    } else if !rest.is_empty() {
                        *line = Some(rest.remove(0));
                    } else if !curves.is_empty() {
                        *line = Some(curves.remove(0));
                    }
                    curves.extend(rest);
                } else {
                    ids(s.0, curves);
                }
            }
            FeatureKind::Rib { sketch: s, curves, .. }
            | FeatureKind::SheetContour { sketch: s, curves, .. }
            | FeatureKind::SheetPath { sketch: s, curves, .. }
            | FeatureKind::SheetBead { sketch: s, curves, .. }
            | FeatureKind::SurfaceExtrude { sketch: s, curves, .. }
            | FeatureKind::SurfaceRevolve { sketch: s, curves, .. } => ids(s.0, curves),
            // A loop of three or four sides. A bridge between two curves can't take a side in
            // pieces, so it is left as it is.
            FeatureKind::SurfaceBoundary { sketch: s, curves, orders, .. } if curves.len() >= 3 => {
                if s.0 == sketch
                    && orders.len() == curves.len()
                    && let Some(i) = curves.iter().position(|c| c == curve)
                    && let Some(order) = orders.get(i).copied()
                {
                    orders.splice(i..=i, pieces.iter().map(|_| order));
                }
                ids(s.0, curves);
            }
            FeatureKind::SurfaceNetwork { u, v, .. } => {
                for c in u.iter_mut().chain(v) {
                    if let Some(s) = c.sketch {
                        ids(s.0, &mut c.curves);
                    }
                }
            }
            FeatureKind::SurfaceLoft { sections, rails: r, .. } => {
                for section in sections {
                    ids(section.sketch.0, &mut section.curves);
                }
                rails(r);
            }
            FeatureKind::SurfaceTrim { curves: Some(t), .. } => ids(t.sketch.0, &mut t.curves),
            // Separate members would become more members; only a continuous chain stays one.
            FeatureKind::FrameMember { path_sketch: Some(s), lines, continuous: true, .. } => ids(s.0, lines),
            _ => {}
        }
    }

    /// Sketches the feature is built from (profiles, paths, points): deleting one of them
    /// deletes the feature.
    pub fn input_sketches(&self) -> Vec<u64> {
        let mut v = Vec::new();
        self.walk_refs(&mut |r| {
            if let Ref::Sketch(id) = r {
                v.push(id.0);
            }
        });
        v
    }

    /// Whether the feature refers to the feature `id` (by id: a patterned or mirrored feature,
    /// the construction plane a plane is built on) or names it (`name`: a construction axis or
    /// point it is built from). Used to refuse a feature built on itself (#3567).
    pub fn names_feature(&self, id: u64, name: &str) -> bool {
        let mut found = matches!(self, Self::Split { body_id: Some(body), .. } if body.feature == id);
        self.walk_refs(&mut |r| match r {
            Ref::Feature(x) => found |= x.0 == id,
            Ref::FeatureName(n) => found |= n.as_ref() == name,
            _ => {}
        });
        found
    }

    /// Bodies the feature works on (by name).
    pub fn input_bodies(&self) -> Vec<String> {
        let mut v = Vec::new();
        self.walk_refs(&mut |r| {
            if let Ref::Body(name) = r {
                v.push(name.as_ref().to_string());
            }
        });
        v
    }

    /// Sketches and features referenced by ID (`SketchId` / `FeatureId`).
    pub fn referenced_features(&self) -> Vec<u64> {
        let mut v = Vec::new();
        self.walk_refs(&mut |r| match r {
            Ref::Sketch(id) => v.push(id.0),
            Ref::Feature(id) => v.push(id.0),
            _ => {}
        });
        v
    }

    /// Feature names referenced by name (`FeatureName`).
    pub fn referenced_feature_names(&self) -> Vec<String> {
        let mut v = Vec::new();
        self.walk_refs(&mut |r| {
            if let Ref::FeatureName(name) = r {
                v.push(name.as_ref().to_string());
            }
        });
        v
    }

    /// Point references to sketches and features (both by id) at their copies, and references
    /// that are still keyed by name at a feature's new name (`timeline.rename`).
    pub fn remap_refs(&mut self, ids: &BTreeMap<u64, u64>, names: &BTreeMap<String, String>) {
        if let Self::Split { body_id: Some(body), .. } = self
            && let Some(&feature) = ids.get(&body.feature)
        {
            body.feature = feature;
        }
        self.walk_refs_mut(&mut |r| match r {
            Ref::Sketch(id) => {
                if let Some(n) = ids.get(&id.0) {
                    *id = SketchId(*n);
                }
            }
            Ref::Feature(id) => {
                if let Some(n) = ids.get(&id.0) {
                    *id = FeatureId(*n);
                }
            }
            Ref::FeatureName(name) => {
                if let Some(n) = names.get(name.as_ref()) {
                    *name = FeatureName(n.clone());
                }
            }
            Ref::Body(_) => {}
        });
    }

    /// Point references to bodies (by name) at their copies.
    pub fn remap_bodies(&mut self, bodies: &BTreeMap<String, String>) {
        self.walk_refs_mut(&mut |r| {
            if let Ref::Body(name) = r
                && let Some(n) = bodies.get(name.as_ref())
            {
                *name = BodyName(n.clone());
            }
        });
    }
}
