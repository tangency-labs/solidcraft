//! The annotations, notes and named selections a component takes along into the design Extract to File makes of it
//! (#42842). The new design starts as a copy of the whole one: here the component's own go to its root, with the
//! points kept in the design's frame moved to where the component is in its own file, and the rest stays out. A
//! subcomponent keeps its own, as it keeps its bodies.

use std::collections::{BTreeSet, HashMap};

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_doc::annotations::{ModelControls, PlaneSource};
use solidcraft_doc::model_ref::Status;
use solidcraft_doc::{Document, Mat, NamedSelection, WorldNames, apply_point, map_plane, mat_inverse};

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
            let goes = |body: &str| self.sc.bodies.contains(body) || self.sc.along_bodies.contains(body);
            let projected = plane.sketch.links.iter().all(|link| link.source.bodies().into_iter().all(goes));
            if projected {
                for placement in plane.sketch.links.iter_mut().filter_map(|link| link.placement.as_mut()) {
                    local_path(&mut placement.source, &self.sc.own);
                    local_path(&mut placement.author, &self.sc.own);
                }
            } else {
                left.push(self.stays(&format!("what is projected onto {}, with its dimensions,", plane.name)));
                plane.sketch = solidcraft_sketch::Sketch::new();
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
                let there = |controls: &ModelControls| found(&part.doc.resolve_model_controls(&part.model, &as_it_is, controls).0);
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
            if annotations != part.doc.annotations {
                let doc = part.doc_mut();
                doc.annotations = annotations;
                for note in doc.notes.iter_mut().filter(|note| note.plane.is_some_and(|plane| gone.contains(&plane))) {
                    note.plane = None;
                }
            }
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
            let Some(to) = self.to(component).filter(|_| path.iter().any(|o| self.sc.own.contains(o))) else { continue };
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
                "face" | "edge" => "body",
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

/// The subcomponents' annotations and notes that `part` has now go from the design they came from, `doc`: the
/// subcomponents are not in it any more, and what was on them would read lost.
pub(super) fn leave(doc: &mut Document, sc: &Scope, part: &Document) {
    let gone = |component: u64| sc.children.contains(&component);
    doc.annotations.standards.retain(|component, _| !gone(*component));
    doc.annotations.planes.retain(|plane| !(gone(plane.component) && part.annotations.plane(plane.id).is_some()));
    doc.notes.retain(|note| !(gone(note.component) && part.notes.iter().any(|kept| kept.id == note.id)));
}

#[cfg(test)]
#[path = "component_extract_annotations_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
