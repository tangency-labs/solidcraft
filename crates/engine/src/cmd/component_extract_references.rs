//! What a design keeps on the faces and edges of a body by their names, and no feature of it: its named
//! selections and its annotations (planes, datums, feature control frames, and what is projected onto a
//! plane). When other features build the body anew, its faces get other names, and these take them: behind a
//! link or out of one each face is where it was ([`InPlace`], #42756), and a part built again in another size
//! has the same features under other ids (`parts::follow_rebuilt_faces`, #42641).

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::annotations::{ModelControls, PlaneSource, annotated_face};
use solidcraft_doc::{Document, Mat, ModelBody, ModelState};
use solidcraft_sketch::{Link, LinkSource};

use super::{linked_rename, renamed_with};
use crate::Session;

/// A body as it is called now, and the feature that makes it.
pub(in crate::cmd) type BodyNow = (String, u64);

/// What the bodies that were built anew, and their faces and edges, are called now. `None` for what is not one of
/// them, or is not found: it stays as it is, and reads lost.
pub(in crate::cmd) trait BuiltAnew {
    /// A world that knows the bodies as the design still calls them, each placement's copy by its own name.
    fn world(&self) -> &ModelState;

    /// The body `body`, which feature `maker` made (not known in an old named selection).
    fn body(&self, body: &str, maker: Option<u64>) -> Option<BodyNow>;

    /// The face or edge `name` of it, and the body it is on now. `near` is a point of it in the body's own frame.
    fn face(&self, body: &str, maker: Option<u64>, name: &str, near: Vec3) -> Option<(BodyNow, String)>;

    /// `at`, a point of the design, in the own frame of `body`, placed through `path`.
    fn inside(&self, _doc: &Document, _body: &str, _path: &[u64], at: Vec3) -> Vec3 {
        at
    }
}

/// Bodies built anew where they were, with the same shape: as they were, and as the model has them now.
pub(in crate::cmd) struct InPlace<'a> {
    /// Each body as it was, alone: the copies of a pattern share the names of their faces.
    was: Vec<ModelState>,
    world: &'a ModelState,
    now: Vec<&'a ModelBody>,
}

impl<'a> InPlace<'a> {
    pub(in crate::cmd) fn new<'b>(was: impl IntoIterator<Item = &'b ModelBody>, world: &'a ModelState, now: Vec<&'a ModelBody>) -> Self {
        let alone = |b: &ModelBody| {
            let mut state = ModelState::default();
            state.bodies.push(b.clone());
            state
        };
        InPlace { was: was.into_iter().map(alone).collect(), world, now }
    }

    /// The body called `body` as it was, with a state that has it alone. A body of this name that another feature
    /// than `maker` made (since removed) is not it.
    fn before(&self, body: &str, maker: Option<u64>) -> Option<(&ModelState, &ModelBody)> {
        let mut bodies = self.was.iter().filter_map(|state| Some((state, state.bodies.first()?)));
        bodies.find(|(_, b)| b.name == body && maker.is_none_or(|maker| b.feature == maker))
    }

    fn after(&self, body: &str) -> Option<&'a ModelBody> {
        self.now.iter().copied().find(|b| b.name == body)
    }
}

impl BuiltAnew for InPlace<'_> {
    fn world(&self) -> &ModelState {
        self.world
    }

    fn body(&self, body: &str, maker: Option<u64>) -> Option<BodyNow> {
        self.before(body, maker)?;
        self.after(body).map(|b| (b.name.clone(), b.feature))
    }

    /// The one in the very same place first: another piece of the body close by can have a face that lies as this
    /// one does. One body in pieces is a body a piece behind a link.
    fn face(&self, body: &str, maker: Option<u64>, name: &str, near: Vec3) -> Option<(BodyNow, String)> {
        let (state, was) = self.before(body, maker)?;
        let in_place = renamed_with(state, &self.now, name, near, true);
        let name = in_place.or_else(|| linked_rename(state, &[was], &self.now, name, near))?;
        let has_it = |b: &&ModelBody| annotated_face(b, &name).is_some() || solidcraft_doc::naming::find_edge(b, &name, near).is_ok();
        // (a vertex is on no one of them: it stays on the body)
        let holder = self.after(body).filter(has_it).or_else(|| self.now.iter().copied().find(has_it)).or_else(|| self.after(body))?;
        Some(((holder.name.clone(), holder.feature), name))
    }

    fn inside(&self, doc: &Document, body: &str, path: &[u64], at: Vec3) -> Vec3 {
        let frame = self.after(body).and_then(|b| doc.body_frame_at(b, path).ok());
        frame.map_or(at, |frame| inside(&frame, at))
    }
}

/// `at`, a point of the design, in the frame `frame`.
fn inside(frame: &Mat, at: Vec3) -> Vec3 {
    solidcraft_doc::mat_inverse(frame).map_or(at, |back| solidcraft_doc::apply_point(&back, at))
}

/// The face or edge `name` of `body`, which feature `maker` made, placed through `path`: all three as they are now.
/// `at` is a point of it in the design.
fn follow(doc: &Document, anew: &dyn BuiltAnew, (body, maker, name): (&mut String, &mut u64, &mut String), path: &[u64], at: Option<Vec3>) {
    let near = at.map_or(Vec3::ZERO, |at| anew.inside(doc, body, path, at));
    if let Some(((holder, made_by), new)) = anew.face(body, Some(*maker), name, near) {
        (*body, *maker, *name) = (holder, made_by, new);
    }
}

/// An item of a named selection, on a body of the world.
fn follow_item(anew: &dyn BuiltAnew, item: &mut Value) {
    let kind = item.get("type").and_then(Value::as_str).unwrap_or_default().to_string();
    let key = match kind.as_str() {
        "body" => "name",
        "face" | "edge" => "body",
        _ => return,
    };
    let Some(shown) = item.get(key).and_then(Value::as_str).map(str::to_string) else { return };
    let placed = anew.world().body(&shown);
    let body = placed.map_or(shown.as_str(), |placed| placed.definition_name());
    let maker = item.get("made_by").and_then(Value::as_u64);
    let near = item.get("point").and_then(|p| serde_json::from_value::<Vec3>(p.clone()).ok());
    let renamed = match (item.get("name").and_then(Value::as_str), near) {
        (Some(name), Some(near)) if kind != "body" => {
            anew.face(body, maker, name, placed.map_or(near, |placed| inside(&placed.source_transform, near)))
        }
        _ => None,
    };
    let (now, name) = match renamed {
        Some((now, name)) => (Some(now), Some(name)),
        None => (anew.body(body, maker), None),
    };
    let (Some((holder, made_by)), Some(o)) = (now, item.as_object_mut()) else { return };
    // (a later placement's copy is called after its placement too, and keeps that)
    if holder != body && shown == body {
        o.insert(key.into(), Value::String(holder));
    }
    if o.contains_key("made_by") {
        o.insert("made_by".into(), Value::from(made_by));
    }
    if let Some(name) = name {
        o.insert("name".into(), Value::String(name));
    }
}

/// What is projected onto an annotation plane. Its point is in the body's own frame already.
fn follow_link(anew: &dyn BuiltAnew, link: &mut Link) {
    let (LinkSource::Edge { body, at } | LinkSource::Face { body, at } | LinkSource::Vertex { body, at }) = &link.source else { return };
    let names = link.face_name.iter_mut().chain(&mut link.edge_name).chain(&mut link.vertex_name);
    for name in names.chain(&mut link.curve_edges).chain(&mut link.omit_edges).filter(|name| !name.is_empty()) {
        if let Some((_, new)) = anew.face(body, None, name, *at) {
            *name = new;
        }
    }
}

/// The named selections and annotations of the design on the faces and edges of the bodies `anew` name them as
/// those bodies do now.
pub(in crate::cmd) fn follow_faces(s: &mut Session, anew: &dyn BuiltAnew) {
    let mut selections = s.doc.named_selections.clone();
    selections.iter_mut().flat_map(|selection| &mut selection.items).for_each(|item| follow_item(anew, item));
    let mut annotations = s.doc.annotations.clone();
    for plane in &mut annotations.planes {
        if let PlaneSource::Face { face, plane, .. } = &mut plane.on {
            follow(&s.doc, anew, (&mut face.body, &mut face.origin_feature, &mut face.name), &face.path, Some(plane.origin));
        }
        let datums = plane.datums.iter_mut().map(|datum| &mut datum.controls);
        for controls in datums.chain(plane.frames.iter_mut().map(|frame| &mut frame.controls)) {
            match controls {
                ModelControls::Face { face, at } => {
                    follow(&s.doc, anew, (&mut face.body, &mut face.origin_feature, &mut face.name), &face.path, Some(*at));
                }
                ModelControls::Edge { edge, .. } => {
                    follow(&s.doc, anew, (&mut edge.body, &mut edge.origin_feature, &mut edge.name), &edge.path, None);
                }
                ModelControls::Dimension { .. } => {}
            }
        }
        plane.sketch.links.iter_mut().for_each(|link| follow_link(anew, link));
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
