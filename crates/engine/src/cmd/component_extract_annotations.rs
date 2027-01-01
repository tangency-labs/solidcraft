//! The annotations, notes and named selections a component takes along into the design Extract to File makes of it
//! (#42842). The new design starts as a copy of the whole one: here the component's own go to its root, with the
//! points kept in the design's frame moved to where the component is in its own file, and the rest stays out. A
//! subcomponent keeps its own, as it keeps its bodies.

use std::collections::{BTreeSet, HashMap};

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_doc::annotations::{ModelControls, PlaneSource};
use solidcraft_doc::face_roles::RoleFace;
use solidcraft_doc::model_ref::Status;
use solidcraft_doc::{Document, Mat, NamedSelection, PlaneRef, WorldNames, apply_point, map_plane, mat_inverse};
use solidcraft_geom::gdt::DatumReference;
use solidcraft_sketch::{LinkSource, Sketch};

use super::{Scope, local_path};
use crate::Session;

/// What the component `sc` had on it in `s`, on its way into the new design.
pub(super) struct Along<'a> {
    pub(super) s: &'a Session,
    pub(super) sc: &'a Scope,
    /// What the notices call the new design.
    pub(super) stem: &'a str,
}

impl Along<'_> {
    /// The component of the new design that `component` becomes, for the ones that own what goes along.
    fn to(&self, component: u64) -> Option<u64> {
        if component == self.sc.comp { Some(0) } else { self.sc.children.contains(&component).then_some(component) }
    }

    /// From the design into the component's own frame, at the placement `path` goes through; at its first one for
    /// an empty path. `None` for a path that goes elsewhere.
    fn inward(&self, path: &[u64]) -> Option<Mat> {
        let own = match path.iter().rposition(|o| self.sc.own.contains(o)) {
            Some(i) => path.get(..=i)?.to_vec(),
            None if path.is_empty() => self.s.doc.first_path(self.sc.comp),
            None => return None,
        };
        mat_inverse(&self.s.doc.path_transform(self.sc.comp, &own)?)
    }

    /// Moves a face or edge of `body`, which feature `maker` made, placed through `path`, and gives the way inward
    /// there. `None` for a body that does not go along.
    fn take(&self, part: &Document, body: &str, maker: u64, path: &mut Vec<u64>) -> Option<Mat> {
        let goes = self.sc.bodies.contains(body) || self.sc.along_bodies.contains(body);
        let inward = self.inward(path).filter(|_| goes && part.feature(maker).is_some())?;
        local_path(path, &self.sc.own);
        Some(inward)
    }

    /// Whether all that `source` is projected from goes along: its bodies, and the sketch or construction geometry.
    fn projects(&self, part: &Document, source: &LinkSource) -> bool {
        let there = |feature: u64| part.feature(feature).is_some();
        let made_by = match source {
            LinkSource::ConstructionPoint { feature }
            | LinkSource::ConstructionAxis { feature }
            | LinkSource::ConstructionPlane { feature }
            | LinkSource::FeatureBodies { feature } => there(*feature),
            _ => solidcraft_doc::project::source_sketches(source).is_ok_and(|sketches| sketches.into_iter().all(there)),
        };
        made_by && source.bodies().into_iter().all(|body| self.sc.bodies.contains(body) || self.sc.along_bodies.contains(body))
    }

    fn take_controls(&self, part: &Document, controls: &mut ModelControls) -> bool {
        match controls {
            ModelControls::Face { face, at } => {
                let Some(inward) = self.take(part, &face.body, face.origin_feature, &mut face.path) else { return false };
                *at = apply_point(&inward, *at);
                true
            }
            ModelControls::Edge { edge, .. } => self.take(part, &edge.body, edge.origin_feature, &mut edge.path).is_some(),
            ModelControls::Dimension { .. } => true,
        }
    }

    fn stays(&self, what: &str) -> String {
        format!("{what} stays in this design: what it is on is not in {}", self.stem)
    }

    /// Before the new design `part` is evaluated: its annotations and notes are the component's and its
    /// subcomponents'. Returns what stays behind, as notices.
    pub(super) fn take_annotations(&self, part: &mut Document) -> Vec<String> {
        let mut left = Vec::new();
        let mut annotations = std::mem::take(&mut part.annotations);
        annotations.standards = annotations.standards.iter().filter_map(|(c, standard)| Some((self.to(*c)?, *standard))).collect();
        // Where the notes on each plane that goes along are read from.
        let mut planes: HashMap<u64, Option<Mat>> = HashMap::new();
        annotations.planes.retain_mut(|plane| {
            let Some(component) = self.to(plane.component) else { return false };
            plane.component = component;
            // A plane the design has is in the component's own frame; a face's is where the face was found.
            let inward = match &mut plane.on {
                PlaneSource::Plane { .. } => self.inward(&[]),
                PlaneSource::Face { face, plane: at, .. } => {
                    let inward = self.take(part, &face.body, face.origin_feature, &mut face.path);
                    let Some((inward, moved)) = inward.and_then(|inward| Some((inward, map_plane(&inward, at)?))) else {
                        left.push(self.stays(&format!("annotation plane {}, with what is on it,", plane.name)));
                        return false;
                    };
                    *at = moved;
                    Some(inward)
                }
            };
            let projected = plane.sketch.links.iter().all(|link| self.projects(part, &link.source));
            if projected {
                for placement in plane.sketch.links.iter_mut().filter_map(|link| link.placement.as_mut()) {
                    local_path(&mut placement.source, &self.sc.own);
                    local_path(&mut placement.author, &self.sc.own);
                }
            } else {
                left.push(self.stays(&format!("what is projected onto {}, with its dimensions,", plane.name)));
                plane.sketch = Sketch::new();
            }
            let keeps = |controls: &mut ModelControls| {
                (projected || !matches!(controls, ModelControls::Dimension { .. })) && self.take_controls(part, controls)
            };
            plane.datums.retain_mut(|datum| {
                let kept = keeps(&mut datum.controls);
                if !kept {
                    left.push(self.stays(&format!("datum {} on {}", datum.letters, plane.name)));
                }
                kept
            });
            plane.frames.retain_mut(|frame| {
                let kept = keeps(&mut frame.controls);
                if !kept {
                    left.push(self.stays(&format!("the {} frame on {}", frame.characteristic.text(), plane.name)));
                }
                kept
            });
            planes.insert(plane.id, inward);
            true
        });
        part.annotations = annotations;
        let mut roles = std::mem::take(&mut part.face_roles);
        roles.retain_mut(|role| {
            let Some(component) = self.to(role.component) else { return false };
            role.component = component;
            let taken = |f: &mut RoleFace| {
                let inward = self.take(part, &f.face.body, f.face.origin_feature, &mut f.face.path);
                inward.inspect(|inward| f.at = apply_point(inward, f.at)).is_some()
            };
            let kept = role.faces.iter_mut().all(taken);
            if !kept {
                left.push(self.stays(&format!("the function {} of a face", role.role.word())));
            }
            // The part it works with stays in this design.
            role.mates_with = role.mates_with.take().and_then(|mut mate| taken(&mut mate).then_some(mate));
            kept
        });
        part.face_roles = roles;
        part.notes.retain_mut(|note| {
            let Some(component) = self.to(note.component) else { return false };
            note.component = component;
            note.plane = note.plane.filter(|plane| planes.contains_key(plane));
            let inward = note.plane.and_then(|plane| planes.get(&plane).copied().flatten()).or_else(|| self.inward(&[]));
            if let Some(inward) = inward {
                note.anchor = apply_point(&inward, note.anchor);
            }
            true
        });
        left
    }

    /// Once `part` is evaluated: what is lost there stays out (a new design starts with nothing lost), and the
    /// named selections hold what they have in it, by its names there. Returns what stays behind, as notices.
    pub(super) fn settle(&self, part: &mut Session) -> Vec<String> {
        let mut left = Vec::new();
        if !part.doc.annotations.planes.is_empty() {
            let found = |status: &Status| matches!(status, Status::Ok);
            let mut annotations = part.doc.annotations.clone();
            let mut gone = BTreeSet::new();
            annotations.planes.retain_mut(|plane| {
                if !found(&part.doc.annotation_plane_status(&part.model, plane)) {
                    left.push(self.stays(&format!("annotation plane {}, with what is on it,", plane.name)));
                    gone.insert(plane.id);
                    return false;
                }
                let as_it_is = plane.clone();
                let there = |controls: &ModelControls| found(&part.doc.model_controls_status(&part.model, &as_it_is, controls));
                plane.datums.retain(|datum| {
                    let kept = there(&datum.controls);
                    if !kept {
                        left.push(self.stays(&format!("datum {} on {}", datum.letters, as_it_is.name)));
                    }
                    kept
                });
                plane.frames.retain(|frame| {
                    let kept = there(&frame.controls);
                    if !kept {
                        left.push(self.stays(&format!("the {} frame on {}", frame.characteristic.text(), as_it_is.name)));
                    }
                    kept
                });
                true
            });
            // A tolerance stays on its feature, also where the datum it names is on another part.
            for plane in &annotations.planes {
                let was = if plane.component == 0 { self.sc.comp } else { plane.component };
                for frame in &plane.frames {
                    let missing = |letters: &str| {
                        annotations.datum_lettered(plane.component, letters).is_none()
                            && self.s.doc.annotations.datum_lettered(was, letters).is_some()
                    };
                    for datum in frame.datums.iter().flat_map(DatumReference::letters).filter(|letters| missing(letters)) {
                        left.push(format!(
                            "the {} frame on {} goes into {} without its datum {datum}, which stays in this design",
                            frame.characteristic.text(),
                            plane.name,
                            self.stem,
                        ));
                    }
                }
            }
            if annotations != part.doc.annotations {
                let doc = part.doc_mut();
                doc.annotations = annotations;
                for note in doc.notes.iter_mut().filter(|note| note.plane.is_some_and(|plane| gone.contains(&plane))) {
                    note.plane = None;
                }
            }
        }
        let mut roles = part.doc.face_roles.clone();
        roles.retain(|role| {
            let found = role.faces.iter().all(|f| part.doc.contact_face(&part.model, &f.face).is_ok());
            if !found {
                left.push(self.stays(&format!("the function {} of a face", role.role.word())));
            }
            found
        });
        if roles.len() < part.doc.face_roles.len() {
            part.doc_mut().face_roles = roles;
        }
        if !part.doc.named_selections.is_empty() {
            let selections = self.selections(part);
            part.doc_mut().named_selections = selections;
        }
        left
    }

    /// The named selections of the new design: what each has that went along. One with nothing left stays behind.
    fn selections(&self, part: &Session) -> Vec<NamedSelection> {
        let (doc, state) = (&self.s.doc, self.s.model.state());
        let there = part.model.state();
        let (names, new_names) = (WorldNames::new(doc, &state), WorldNames::new(&part.doc, &there));
        // Each body that goes along, by what the design calls it in each placement: its name in the new design, and
        // the way inward from there.
        let mut placed: HashMap<String, (String, Option<Mat>)> = HashMap::new();
        for (component, path, _) in doc.placements() {
            // A linked part placed elsewhere too is in both designs.
            let to = self.to(component).or_else(|| self.sc.along.contains(&component).then_some(component));
            let Some(to) = to.filter(|_| path.iter().any(|o| self.sc.own.contains(o))) else { continue };
            let mut local = path.clone();
            local_path(&mut local, &self.sc.own);
            for b in state.bodies.iter().filter(|b| doc.model_body_component(b) == component) {
                let name = names.name(&b.name, component, &path);
                placed.entry(name).or_insert_with(|| (new_names.name(&b.name, to, &local), self.inward(&path)));
            }
        }
        let take = |item: &Value| -> Option<Value> {
            let mut item = item.clone();
            let feature = |key: &str| item.get(key).and_then(Value::as_u64).is_some_and(|id| part.doc.feature(id).is_some());
            let key = match item.get("type").and_then(Value::as_str)? {
                "body" => "name",
                "face" | "edge" | "vertex" => "body",
                "feature" => return feature("id").then_some(item),
                "plane" | "construction_point" | "axis" => return feature("feature").then_some(item),
                "occurrence" => {
                    let mut path: Vec<u64> = serde_json::from_value(item.get("path")?.clone()).ok()?;
                    path.iter().any(|o| self.sc.own.contains(o)).then_some(())?;
                    local_path(&mut path, &self.sc.own);
                    let kept = !path.is_empty() && path.iter().all(|o| part.doc.occurrences.iter().any(|x| x.id == *o));
                    return kept.then(|| json!({"type": "occurrence", "path": path}));
                }
                _ => return None,
            };
            if item.get("made_by").is_some() && !feature("made_by") {
                return None;
            }
            let (name, inward) = placed.get(item.get(key).and_then(Value::as_str)?)?;
            let at = item.get("point").and_then(|p| serde_json::from_value::<Vec3>(p.clone()).ok());
            let o = item.as_object_mut()?;
            o.insert(key.into(), json!(name));
            if let Some(at) = at {
                o.insert("point".into(), serde_json::to_value(apply_point(inward.as_ref()?, at)).ok()?);
            }
            Some(item)
        };
        let mut out = Vec::new();
        for selection in &part.doc.named_selections {
            let mut items: Vec<Value> = Vec::new();
            // The same face picked on two placements of the component is one here: by its name, as the points come
            // back from two places.
            let named = |item: &Value| ["type", "body", "name"].map(|key| item.get(key).cloned());
            let same = |a: &Value, b: &Value| a == b || a.get("name").is_some() && named(a) == named(b);
            for item in selection.items.iter().filter_map(take) {
                if !items.iter().any(|kept| same(kept, &item)) {
                    items.push(item);
                }
            }
            if !items.is_empty() {
                out.push(NamedSelection { items, ..selection.clone() });
            }
        }
        out
    }
}

/// The subcomponents' annotations and notes that `part` has now go from the design they came from, `s`: the
/// subcomponents are not in it any more, and what was on them would read lost. What stays of theirs, on other parts,
/// is the design's own from now on, where it is.
pub(super) fn leave(s: &mut Session, sc: &Scope, part: &Document) {
    let gone = |component: u64| sc.children.contains(&component);
    let mut annotations = s.doc.annotations.clone();
    annotations.standards.retain(|component, _| !gone(*component));
    if annotations.planes.iter().any(|plane| gone(plane.component)) {
        let (values, state) = (s.doc.evaluation_values(), s.model.state());
        annotations.planes.retain_mut(|plane| {
            if !gone(plane.component) {
                return true;
            }
            let at = s.doc.annotation_plane_frame(&values, &state, plane);
            if let Some(taken) = part.annotations.plane(plane.id) {
                plane.datums.retain(|datum| !taken.datums.iter().any(|x| x.id == datum.id));
                plane.frames.retain(|frame| !taken.frames.iter().any(|x| x.id == frame.id));
                if plane.sketch.links.is_empty() || !taken.sketch.links.is_empty() {
                    plane.sketch = Sketch::new();
                }
                if plane.datums.is_empty() && plane.frames.is_empty() && plane.sketch.links.is_empty() {
                    return false;
                }
            }
            plane.component = 0;
            // One on a face of another part lies on it as before.
            let on_other = matches!(&plane.on, PlaneSource::Face { face, .. } if !sc.bodies.contains(&face.body));
            if let Ok(plane_now) = at
                && !on_other
            {
                plane.on = PlaneSource::Plane { plane: PlaneRef::Custom { plane: plane_now } };
            }
            // Its projections were read from where the subcomponent was placed.
            for link in &mut plane.sketch.links {
                link.sketch_placements.clear();
                if let Some(placement) = &mut link.placement {
                    placement.author.clear();
                    placement.seen = None;
                }
            }
            true
        });
    }
    let doc = s.doc_mut();
    doc.annotations = annotations;
    doc.face_roles.retain(|role| !(gone(role.component) && part.face_roles.iter().any(|kept| kept.id == role.id)));
    for role in doc.face_roles.iter_mut().filter(|role| gone(role.component)) {
        role.component = 0;
    }
    doc.notes.retain(|note| !(gone(note.component) && part.notes.iter().any(|kept| kept.id == note.id)));
}

#[cfg(test)]
#[path = "component_extract_annotations_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
