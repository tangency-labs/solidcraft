//! What a design keeps on the faces and edges of a body by their names, and no feature of it: its named
//! selections and its annotations (planes, datums, feature control frames, and what is projected onto a
//! plane). When another feature builds the body anew, its faces are where they were under other names,
//! and these take the new ones (#42756).

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::annotations::{ModelControls, PlaneSource, annotated_face};
use solidcraft_doc::{Document, Mat, ModelBody, ModelState};
use solidcraft_sketch::{Link, LinkSource};
use std::collections::BTreeMap;
use std::sync::Arc;

use super::{linked_rename, renamed_with};
use crate::Session;

/// Bodies built anew: as they were, and as the model has them now.
pub(in crate::cmd) struct BuiltAnew<'a> {
    /// Each body as it was, alone: the copies of a pattern share the names of their faces.
    was: Vec<ModelState>,
    /// The world as it was: what each placement of a body was called there.
    world: &'a ModelState,
    now: Vec<&'a ModelBody>,
    placed: Option<Placed<'a>>,
}

/// Where the bodies built anew really are: `now` has each in the place, and under the name, of the body it was.
pub(in crate::cmd) struct Placed<'a> {
    /// The design as it was.
    pub doc: &'a Document,
    /// By the names the bodies had.
    pub at: BTreeMap<String, Place>,
    /// What the world calls a body now, of those it called otherwise before.
    pub shown: &'a BTreeMap<String, String>,
}

/// The place of one of them.
pub(in crate::cmd) struct Place {
    /// The body's name in the model.
    pub name: String,
    /// The placements from the part down to the one that shows it.
    pub below: Vec<u64>,
    /// That is the first placement of its component.
    pub first: bool,
    /// What takes a point in the frame of the body as it was to the body's own frame.
    pub onto: Option<Mat>,
}

impl<'a> BuiltAnew<'a> {
    pub(in crate::cmd) fn new<'b>(was: impl IntoIterator<Item = &'b ModelBody>, world: &'a ModelState, now: Vec<&'a ModelBody>) -> Self {
        let alone = |b: &ModelBody| {
            let mut state = ModelState::default();
            state.bodies.push(b.clone());
            state
        };
        BuiltAnew { was: was.into_iter().map(alone).collect(), world, now, placed: None }
    }

    /// The same, with `now` in the places of the bodies as they were.
    pub(in crate::cmd) fn placed(self, placed: Placed<'a>) -> Self {
        BuiltAnew { placed: Some(placed), ..self }
    }

    fn place(&self, body: &str) -> Option<&Place> {
        self.placed.as_ref().and_then(|placed| placed.at.get(body))
    }

    /// The body called `body` as it was, with a state that has it alone.
    fn before(&self, body: &str) -> Option<(&ModelState, &ModelBody)> {
        self.was.iter().filter_map(|state| Some((state, state.bodies.first()?))).find(|(_, b)| b.name == body)
    }

    fn after(&self, body: &str) -> Option<&'a ModelBody> {
        self.now.iter().copied().find(|b| b.name == body)
    }

    /// What the face `name` of `body` is called now, and the body that has it: one body in pieces is a body a
    /// piece behind a link. `near` is a point of it in the body's own frame. The one in the very same place first:
    /// another piece close by can have a face that lies as this one does.
    fn renamed(&self, body: &str, name: &str, near: Vec3) -> Option<(&'a ModelBody, String)> {
        let (state, was) = self.before(body)?;
        let in_place = renamed_with(state, &self.now, name, near, true);
        let name = in_place.or_else(|| linked_rename(state, &[was], &self.now, name, near))?;
        let has_it = |b: &&ModelBody| annotated_face(b, &name).is_some() || solidcraft_doc::naming::find_edge(b, &name, near).is_ok();
        let holder = self.after(body).filter(has_it).or_else(|| self.now.iter().copied().find(has_it))?;
        Some((holder, name))
    }

    /// [`Self::renamed`] for the edge `name` of `body`, looked for from its middle: other edges end where it ends, so
    /// neither the point it was picked at nor the one nearest to a point elsewhere will do. `picked` is only for an
    /// edge the body no longer had by this name (a fillet took it). `None` where there is no point to look from.
    fn renamed_edge(&self, body: &str, name: &str, picked: Option<Vec3>) -> Option<(&'a ModelBody, String)> {
        let (_, was) = self.before(body)?;
        let near = match solidcraft_doc::naming::edge_named(was, name) {
            Some(edge) => solidcraft_kernel::edge_middle(&was.body, edge).ok().flatten(),
            None => picked,
        };
        self.renamed(body, name, near?)
    }

    /// [`Self::renamed`] for the vertex `name` of `body`: the vertex in the same place.
    fn renamed_vertex(&self, body: &str, name: &str) -> Option<(&'a ModelBody, String)> {
        use solidcraft_doc::naming::{vertex_names, vertex_near};
        let (_, was) = self.before(body)?;
        let at = was.body.vertex_point(vertex_names(was).iter().position(|n| n == name)?)?;
        let near = self.now.iter().filter_map(|b| vertex_near(b, at).map(|(i, away)| (*b, i, away)));
        let (holder, i, _) = near.min_by(|a, b| a.2.total_cmp(&b.2))?;
        vertex_names(holder).get(i).filter(|name| !name.is_empty()).map(|name| (holder, name.clone()))
    }

    /// The face or edge `name` of `body`, which feature `maker` made, placed through `path`: all three as they are
    /// now. `at` is a point of a face in the design; an edge has none. One that is not found stays as it is, and
    /// reads lost.
    fn follow(&self, doc: &Document, (body, maker, name): (&mut String, &mut u64, &mut String), path: &mut Vec<u64>, at: Option<Vec3>) {
        let Some((_, was)) = self.before(body).filter(|(_, was)| was.feature == *maker) else { return };
        let frame = match &self.placed {
            Some(placed) => placed.doc.body_frame_at(was, path).ok(),
            None => self.after(body).and_then(|b| doc.body_frame_at(b, path).ok()),
        };
        let renamed = match at {
            Some(at) => self.renamed(body, name, frame.map_or(at, |frame| inside(&frame, at))),
            None => self.renamed_edge(body, name, None),
        };
        if let Some((holder, new)) = renamed {
            *name = new;
            *maker = holder.feature;
            match self.place(&holder.name) {
                Some(place) => {
                    body.clone_from(&place.name);
                    path.extend(&place.below);
                }
                None => body.clone_from(&holder.name),
            }
        }
    }

    /// An item of a named selection, on a body of the world. `world` is the world as it is now.
    fn follow_item(&self, item: &mut Value, world: &dyn Fn() -> Option<Arc<ModelState>>) {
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
            (Some(name), Some(near)) if kind == "face" => self.renamed(body, name, inside(&placed.source_transform, near)),
            (Some(name), Some(near)) if kind == "edge" => self.renamed_edge(body, name, Some(inside(&placed.source_transform, near))),
            _ => None,
        };
        let Some(holder) = renamed.as_ref().map(|(b, _)| *b).or_else(|| self.after(body)) else { return };
        // On another piece, the item names that piece as the same placement has it. One that is not found leaves
        // the item as it is, lost, rather than on a body that has no such face.
        let shown = if holder.name == body {
            self.placed.as_ref().and_then(|now| now.shown.get(&placed.name)).unwrap_or(&placed.name).clone()
        } else {
            let Some(shown) = world().and_then(|world| placed_alike(&world, placed, body, &holder.name)) else { return };
            shown
        };
        let Some(o) = item.as_object_mut() else { return };
        o.insert(key.into(), Value::String(shown));
        if o.contains_key("made_by") {
            o.insert("made_by".into(), Value::from(holder.feature));
        }
        if let Some((_, name)) = renamed {
            o.insert("name".into(), Value::String(name));
        }
    }

    /// What is projected onto an annotation plane. Its point is in the body's own frame already. What it is projected
    /// from can be on another piece now, and its names and its body change together or not at all.
    fn follow_link(&self, link: &mut Link) {
        let (LinkSource::Edge { body, at } | LinkSource::Face { body, at } | LinkSource::Vertex { body, at }) = &mut link.source else { return };
        // A projection has no placement: it shows the body where the first one does.
        if self.place(body).is_some_and(|place| !place.first) {
            return;
        }
        let near = *at;
        let face = link.face_name.as_ref().map(|name| self.renamed(body, name, near));
        let edge = link.edge_name.as_ref().map(|name| self.renamed_edge(body, name, Some(near)));
        let vertex = link.vertex_name.as_ref().map(|name| self.renamed_vertex(body, name));
        // The one it is read by, of the one its source is.
        let Some(Some((holder, _))) = face.as_ref().or(edge.as_ref()).or(vertex.as_ref()) else { return };
        let holder = *holder;
        for name in link.curve_edges.iter_mut().chain(&mut link.omit_edges).filter(|name| !name.is_empty()) {
            if let Some((_, new)) = self.renamed_edge(body, name, None) {
                *name = new;
            }
        }
        for (kept, new) in [(&mut link.face_name, face), (&mut link.edge_name, edge), (&mut link.vertex_name, vertex)] {
            if let Some(Some((_, new))) = new {
                *kept = Some(new);
            }
        }
        let place = self.place(&holder.name);
        if let Some(onto) = place.and_then(|place| place.onto.as_ref()) {
            *at = solidcraft_doc::apply_point(onto, near);
        }
        body.clone_from(place.map_or(&holder.name, |place| &place.name));
    }
}

/// What `world` calls the body `now` in the placement in which the body `was` was called `placed`. A later placement's
/// copy is called after its body and then its placement (`Pair (Pair:2)`).
fn placed_alike(world: &ModelState, placed: &ModelBody, was: &str, now: &str) -> Option<String> {
    let shown = format!("{now}{}", placed.name.strip_prefix(was)?);
    world.body(&shown).filter(|b| b.definition_name() == now).map(|_| shown)
}

/// `at`, a point of the design, in the frame `frame`.
fn inside(frame: &Mat, at: Vec3) -> Vec3 {
    solidcraft_doc::mat_inverse(frame).map_or(at, |back| solidcraft_doc::apply_point(&back, at))
}

/// The named selections and annotations of the design on the faces and edges of the bodies `anew` name them as
/// those bodies do now.
pub(in crate::cmd) fn follow_faces(s: &mut Session, anew: &BuiltAnew) {
    let mut selections = s.doc.named_selections.clone();
    // (asked for only where a body came apart into pieces)
    let world = || s.world_state().ok();
    selections.iter_mut().flat_map(|selection| &mut selection.items).for_each(|item| anew.follow_item(item, &world));
    let mut annotations = s.doc.annotations.clone();
    for plane in &mut annotations.planes {
        if let PlaneSource::Face { face, plane, .. } = &mut plane.on {
            anew.follow(&s.doc, (&mut face.body, &mut face.origin_feature, &mut face.name), &mut face.path, Some(plane.origin));
        }
        let datums = plane.datums.iter_mut().map(|datum| &mut datum.controls);
        for controls in datums.chain(plane.frames.iter_mut().map(|frame| &mut frame.controls)) {
            match controls {
                ModelControls::Face { face, at } => {
                    anew.follow(&s.doc, (&mut face.body, &mut face.origin_feature, &mut face.name), &mut face.path, Some(*at));
                }
                ModelControls::Edge { edge, .. } => {
                    anew.follow(&s.doc, (&mut edge.body, &mut edge.origin_feature, &mut edge.name), &mut edge.path, None);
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
