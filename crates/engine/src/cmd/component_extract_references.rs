//! What a design keeps on the faces and edges of a body by their names, and no feature of it: its named
//! selections and its annotations (planes, datums, feature control frames, and what is projected onto a
//! plane). When another feature builds the body anew, its faces are where they were under other names,
//! and these take the new ones (#42756).

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::annotations::{ModelControls, PlaneSource, annotated_face};
use solidcraft_doc::{Document, Mat, ModelBody, ModelState};
use solidcraft_sketch::{Link, LinkSource};

use super::{linked_rename, renamed_with};
use crate::Session;

/// Bodies built anew: as they were, and as the model has them now.
pub(in crate::cmd) struct BuiltAnew<'a> {
    /// Each body as it was, alone: the copies of a pattern share the names of their faces.
    was: Vec<ModelState>,
    /// The world as it was: what each placement of a body was called there.
    world: &'a ModelState,
    now: Vec<&'a ModelBody>,
}

impl<'a> BuiltAnew<'a> {
    pub(in crate::cmd) fn new<'b>(was: impl IntoIterator<Item = &'b ModelBody>, world: &'a ModelState, now: Vec<&'a ModelBody>) -> Self {
        let alone = |b: &ModelBody| {
            let mut state = ModelState::default();
            state.bodies.push(b.clone());
            state
        };
        BuiltAnew { was: was.into_iter().map(alone).collect(), world, now }
    }

    /// The body called `body` as it was, with a state that has it alone.
    fn before(&self, body: &str) -> Option<(&ModelState, &ModelBody)> {
        self.was.iter().filter_map(|state| Some((state, state.bodies.first()?))).find(|(_, b)| b.name == body)
    }

    fn after(&self, body: &str) -> Option<&'a ModelBody> {
        self.now.iter().copied().find(|b| b.name == body)
    }

    /// What the face or edge `name` of `body` is called now, and the body that has it: one body in pieces is
    /// a body a piece behind a link. `near` is a point of it in the body's own frame. The one in the very same
    /// place first: another piece close by can have a face that lies as this one does.
    fn renamed(&self, body: &str, name: &str, near: Vec3) -> Option<(&'a ModelBody, String)> {
        let (state, was) = self.before(body)?;
        let in_place = renamed_with(state, &self.now, name, near, true);
        let name = in_place.or_else(|| linked_rename(state, &[was], &self.now, name, near))?;
        let has_it = |b: &&ModelBody| annotated_face(b, &name).is_some() || solidcraft_doc::naming::find_edge(b, &name, near).is_ok();
        let holder = self.after(body).filter(has_it).or_else(|| self.now.iter().copied().find(has_it))?;
        Some((holder, name))
    }

    /// The face or edge `name` of `body`, which feature `maker` made, placed through `path`: all three as they are
    /// now. `at` is a point of it in the design. One that is not found stays as it is, and reads lost.
    fn follow(&self, doc: &Document, (body, maker, name): (&mut String, &mut u64, &mut String), path: &[u64], at: Option<Vec3>) {
        if !self.before(body).is_some_and(|(_, was)| was.feature == *maker) {
            return;
        }
        let frame = self.after(body).and_then(|b| doc.body_frame_at(b, path).ok());
        let near = at.map_or(Vec3::ZERO, |at| frame.map_or(at, |frame| inside(&frame, at)));
        if let Some((holder, new)) = self.renamed(body, name, near) {
            *name = new;
            *maker = holder.feature;
            body.clone_from(&holder.name);
        }
    }

    /// An item of a named selection, on a body of the world.
    fn follow_item(&self, item: &mut Value) {
        let kind = item.get("type").and_then(Value::as_str).unwrap_or_default().to_string();
        let key = match kind.as_str() {
            "body" => "name",
            "face" | "edge" => "body",
            _ => return,
        };
        let Some(placed) = item.get(key).and_then(Value::as_str).and_then(|shown| self.world.body(shown)) else { return };
        let body = placed.definition_name();
        let Some((_, was)) = self.before(body) else { return };
        // A selection made on another body of this name (since removed) is stale, and stays so.
        if item.get("made_by").is_some_and(|f| f.as_u64() != Some(was.feature)) {
            return;
        }
        let near = item.get("point").and_then(|p| serde_json::from_value::<Vec3>(p.clone()).ok());
        let renamed = match (item.get("name").and_then(Value::as_str), near) {
            (Some(name), Some(near)) if kind != "body" => self.renamed(body, name, inside(&placed.source_transform, near)),
            _ => None,
        };
        let Some(holder) = renamed.as_ref().map(|(b, _)| *b).or_else(|| self.after(body)) else { return };
        let Some(o) = item.as_object_mut() else { return };
        if o.contains_key("made_by") {
            o.insert("made_by".into(), Value::from(holder.feature));
        }
        if let Some((_, name)) = renamed {
            o.insert("name".into(), Value::String(name));
            // (a later placement's copy is called after its placement, and keeps that)
            if holder.name != body && placed.name == body {
                o.insert("body".into(), Value::String(holder.name.clone()));
            }
        }
    }

    /// What is projected onto an annotation plane. Its point is in the body's own frame already.
    fn follow_link(&self, link: &mut Link) {
        let (LinkSource::Edge { body, at } | LinkSource::Face { body, at } | LinkSource::Vertex { body, at }) = &link.source else { return };
        let Some((state, was)) = self.before(body) else { return };
        let names = link.face_name.iter_mut().chain(&mut link.edge_name).chain(&mut link.vertex_name);
        for name in names.chain(&mut link.curve_edges).chain(&mut link.omit_edges).filter(|name| !name.is_empty()) {
            if let Some(new) = linked_rename(state, &[was], &self.now, name, *at) {
                *name = new;
            }
        }
    }
}

/// `at`, a point of the design, in the frame `frame`.
fn inside(frame: &Mat, at: Vec3) -> Vec3 {
    solidcraft_doc::mat_inverse(frame).map_or(at, |back| solidcraft_doc::apply_point(&back, at))
}

/// The named selections and annotations of the design on the faces and edges of the bodies `anew` name them as
/// those bodies do now.
pub(in crate::cmd) fn follow_faces(s: &mut Session, anew: &BuiltAnew) {
    let mut selections = s.doc.named_selections.clone();
    selections.iter_mut().flat_map(|selection| &mut selection.items).for_each(|item| anew.follow_item(item));
    let mut annotations = s.doc.annotations.clone();
    for plane in &mut annotations.planes {
        if let PlaneSource::Face { face, plane, .. } = &mut plane.on {
            anew.follow(&s.doc, (&mut face.body, &mut face.origin_feature, &mut face.name), &face.path, Some(plane.origin));
        }
        let datums = plane.datums.iter_mut().map(|datum| &mut datum.controls);
        for controls in datums.chain(plane.frames.iter_mut().map(|frame| &mut frame.controls)) {
            match controls {
                ModelControls::Face { face, at } => {
                    anew.follow(&s.doc, (&mut face.body, &mut face.origin_feature, &mut face.name), &face.path, Some(*at));
                }
                ModelControls::Edge { edge, .. } => {
                    anew.follow(&s.doc, (&mut edge.body, &mut edge.origin_feature, &mut edge.name), &edge.path, None);
                }
                ModelControls::Dimension { .. } => {}
            }
        }
        plane.sketch.links.iter_mut().for_each(|link| anew.follow_link(link));
    }
    if selections != s.doc.named_selections || annotations != s.doc.annotations {
        let d = s.doc_mut();
        d.named_selections = selections;
        d.annotations = annotations;
    }
}

#[cfg(test)]
#[path = "component_extract_references_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests;
