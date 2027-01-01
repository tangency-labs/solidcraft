//! What a design keeps on the faces and edges of a body by their names, and no feature of it: its named
//! selections and its annotations (planes, datums, feature control frames, and what is projected onto a
//! plane). When other features build the body anew, its faces get other names, and these take them: behind a
//! link or out of one each face is where it was ([`InPlace`], #42756), and a part built again in another size
//! has the same features under other ids (`parts::follow_rebuilt_faces`, #42641).

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::annotations::{ModelControls, PlaneSource, annotated_face};
use solidcraft_doc::model_ref::ModelFace;
use solidcraft_doc::{Document, Mat, ModelBody, ModelState};
use solidcraft_sketch::{Link, LinkSource};
use std::collections::BTreeMap;
use std::sync::Arc;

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

    /// The face `name` of it, and the body it is on now. `near` is a point of it in the body's own frame.
    fn face(&self, body: &str, maker: Option<u64>, name: &str, near: Vec3) -> Option<(BodyNow, String)>;

    /// The edge `name` of it, and the body it is on now. `picked` is where it was picked, if that is known.
    fn edge(&self, body: &str, maker: Option<u64>, name: &str, picked: Option<Vec3>) -> Option<(BodyNow, String)>;

    /// The face `name` of it where no point of it is known: that one, or each piece of it where later features cut
    /// it. Empty unless all are found.
    fn face_pieces(&self, body: &str, maker: Option<u64>, name: &str) -> Vec<(BodyNow, String)> {
        self.face(body, maker, name, Vec3::ZERO).into_iter().collect()
    }

    /// The vertex `name` of it, and the body it is on now.
    fn vertex(&self, body: &str, name: &str) -> Option<(BodyNow, String)>;

    /// `at`, a point of the design, in the own frame of `body`, placed through `path`.
    fn inside(&self, _doc: &Document, _body: &str, _path: &[u64], at: Vec3) -> Vec3 {
        at
    }

    /// Where the body that has the place of `body`, under its name, really is.
    fn place(&self, _body: &str) -> Option<&Place> {
        None
    }

    /// What the world calls the body now that it called `shown`, if that is another name.
    fn shown(&self, _shown: &str) -> Option<&str> {
        None
    }
}

/// Bodies built anew where they were, with the same shape: as they were, and as the model has them now.
pub(in crate::cmd) struct InPlace<'a> {
    /// Each body as it was, alone: the copies of a pattern share the names of their faces.
    was: Vec<ModelState>,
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

impl<'a> InPlace<'a> {
    pub(in crate::cmd) fn new<'b>(was: impl IntoIterator<Item = &'b ModelBody>, world: &'a ModelState, now: Vec<&'a ModelBody>) -> Self {
        let alone = |b: &ModelBody| {
            let mut state = ModelState::default();
            state.bodies.push(b.clone());
            state
        };
        InPlace { was: was.into_iter().map(alone).collect(), world, now, placed: None }
    }

    /// The same, with `now` in the places of the bodies as they were.
    pub(in crate::cmd) fn placed(self, placed: Placed<'a>) -> Self {
        InPlace { placed: Some(placed), ..self }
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
        let holder = self.after(body).filter(has_it).or_else(|| self.now.iter().copied().find(has_it))?;
        Some(((holder.name.clone(), holder.feature), name))
    }

    /// Each looked for from a point of its own, clear of its edges: another face has the same point there.
    fn face_pieces(&self, body: &str, maker: Option<u64>, name: &str) -> Vec<(BodyNow, String)> {
        let Some((_, was)) = self.before(body, maker) else { return Vec::new() };
        let (faces, _) = solidcraft_doc::drawing::dimension::faces_named(was, name);
        let cut = faces.len() > 1;
        let piece = |index: usize| {
            let at = crate::cmd::features::face_look_point(&was.body, index).ok().flatten()?;
            let own = if cut { was.picked_face_name(index, at)? } else { name.to_owned() };
            self.face(body, maker, &own, at)
        };
        faces.into_iter().map(piece).collect::<Option<Vec<_>>>().unwrap_or_default()
    }

    /// Looked for from its middle: other edges end where it ends, so neither the point it was picked at nor the one
    /// nearest to a point elsewhere will do. `picked` is only for an edge the body no longer had by this name (a
    /// fillet took it). `None` where there is no point to look from.
    fn edge(&self, body: &str, maker: Option<u64>, name: &str, picked: Option<Vec3>) -> Option<(BodyNow, String)> {
        let (_, was) = self.before(body, maker)?;
        let near = match solidcraft_doc::naming::edge_named(was, name) {
            Some(edge) => solidcraft_kernel::edge_middle(&was.body, edge).ok().flatten(),
            None => picked,
        };
        self.face(body, maker, name, near?)
    }

    /// The vertex in the same place.
    fn vertex(&self, body: &str, name: &str) -> Option<(BodyNow, String)> {
        use solidcraft_doc::naming::{vertex_names, vertex_near};
        let (_, was) = self.before(body, None)?;
        let at = was.body.vertex_point(vertex_names(was).iter().position(|n| n == name)?)?;
        let near = self.now.iter().filter_map(|b| vertex_near(b, at).map(|(i, away)| (*b, i, away)));
        let (holder, i, _) = near.min_by(|a, b| a.2.total_cmp(&b.2))?;
        let name = vertex_names(holder).get(i).filter(|name| !name.is_empty())?.clone();
        Some(((holder.name.clone(), holder.feature), name))
    }

    fn inside(&self, doc: &Document, body: &str, path: &[u64], at: Vec3) -> Vec3 {
        let frame = match &self.placed {
            Some(placed) => self.before(body, None).and_then(|(_, was)| placed.doc.body_frame_at(was, path).ok()),
            None => self.after(body).and_then(|b| doc.body_frame_at(b, path).ok()),
        };
        frame.map_or(at, |frame| inside(&frame, at))
    }

    fn place(&self, body: &str) -> Option<&Place> {
        self.placed.as_ref().and_then(|placed| placed.at.get(body))
    }

    fn shown(&self, shown: &str) -> Option<&str> {
        self.placed.as_ref().and_then(|placed| placed.shown.get(shown)).map(String::as_str)
    }
}

/// `at`, a point of the design, in the frame `frame`.
fn inside(frame: &Mat, at: Vec3) -> Vec3 {
    solidcraft_doc::mat_inverse(frame).map_or(at, |back| solidcraft_doc::apply_point(&back, at))
}

/// The face or edge `name` of `body`, which feature `maker` made, placed through `path`: all three as they are now.
/// `at` is a point of a face in the design; an edge has none.
fn follow(doc: &Document, anew: &dyn BuiltAnew, (body, maker, name): (&mut String, &mut u64, &mut String), path: &mut Vec<u64>, at: Option<Vec3>) {
    let renamed = match at {
        Some(at) => anew.face(body, Some(*maker), name, anew.inside(doc, body, path, at)),
        None => anew.edge(body, Some(*maker), name, None),
    };
    if let Some(now) = renamed {
        go_over(anew, now, (body, maker, name), path);
    }
}

/// The names of a face or an edge, and its path, where it is now.
fn go_over(
    anew: &dyn BuiltAnew,
    ((holder, made_by), new): (BodyNow, String),
    (body, maker, name): (&mut String, &mut u64, &mut String),
    path: &mut Vec<u64>,
) {
    (*maker, *name) = (made_by, new);
    match anew.place(&holder) {
        Some(place) => {
            body.clone_from(&place.name);
            path.extend(&place.below);
        }
        None => *body = holder,
    }
}

/// The face `face` that a general tolerance leaves out, as it is called now: one that later features cut is each of
/// its pieces. As it was where it isn't found.
fn follow_left_out(anew: &dyn BuiltAnew, face: ModelFace) -> Vec<ModelFace> {
    let now = anew.face_pieces(&face.body, Some(face.origin_feature), &face.name);
    if now.is_empty() {
        return vec![face];
    }
    let renamed = now.into_iter().map(|now| {
        let mut face = face.clone();
        go_over(anew, now, (&mut face.body, &mut face.origin_feature, &mut face.name), &mut face.path);
        // It is for the component wherever that is placed.
        face.path.clear();
        face
    });
    renamed.collect()
}

/// An item of a named selection, on a body of the world. `world` is the world as it is now.
fn follow_item(anew: &dyn BuiltAnew, item: &mut Value, world: &dyn Fn() -> Option<Arc<ModelState>>) {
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
    let point = item.get("point").and_then(|p| serde_json::from_value::<Vec3>(p.clone()).ok());
    let near = point.map(|point| placed.map_or(point, |placed| inside(&placed.source_transform, point)));
    let renamed = match (item.get("name").and_then(Value::as_str), near) {
        (Some(name), Some(near)) if kind == "face" => anew.face(body, maker, name, near),
        (Some(name), Some(_)) if kind == "edge" => anew.edge(body, maker, name, near),
        _ => None,
    };
    let (now, name) = match renamed {
        Some((now, name)) => (Some(now), Some(name)),
        None => (anew.body(body, maker), None),
    };
    let Some((holder, made_by)) = now else { return };
    // On a body of another name, the item names it as the same placement has it. One that is not found leaves the
    // item as it is, lost, rather than on a body that has no such face.
    if holder != body {
        let known = placed.map(|_| body);
        let Some(alike) = world().and_then(|world| placed_alike(&world, &shown, known, &holder)) else { return };
        if let Some(o) = item.as_object_mut() {
            o.insert(key.into(), Value::String(alike));
        }
    } else if let Some(now) = placed.and_then(|placed| anew.shown(&placed.name))
        && let Some(o) = item.as_object_mut()
    {
        o.insert(key.into(), Value::String(now.to_string()));
    }
    let Some(o) = item.as_object_mut() else { return };
    if o.contains_key("made_by") {
        o.insert("made_by".into(), Value::from(made_by));
    }
    if let Some(name) = name {
        o.insert("name".into(), Value::String(name));
    }
}

/// What `world` calls the body `now` in the placement in which the body `was` was called `shown`. A later placement's
/// copy is called after its body and then its placement (`Pair (Pair:2)`), or by a key where that is no sure name.
/// Without `was` (the world has no such body any more) the placement is told by what the copies of `now` end in.
fn placed_alike(world: &ModelState, shown: &str, was: Option<&str>, now: &str) -> Option<String> {
    let copies = || world.bodies.iter().filter(|b| b.definition_name() == now);
    if let Some(was) = was {
        let label = shown.strip_prefix(was)?;
        return copies().find(|b| b.name.strip_prefix(now) == Some(label)).map(|b| b.name.clone());
    }
    if shown.contains("@occ[") {
        return None;
    }
    let ends_alike = |b: &&ModelBody| b.name.strip_prefix(now).is_some_and(|label| !label.is_empty() && shown.ends_with(label));
    copies().filter(ends_alike).max_by_key(|b| b.name.len()).or_else(|| copies().find(|b| b.name == now)).map(|b| b.name.clone())
}

/// What is projected onto an annotation plane. Its point is in the body's own frame already. What it is projected
/// from can be on another body now, and its names and its body change together or not at all.
fn follow_link(anew: &dyn BuiltAnew, link: &mut Link) {
    let (LinkSource::Edge { body, at } | LinkSource::Face { body, at } | LinkSource::Vertex { body, at }) = &mut link.source else { return };
    // A projection has no placement: it shows the body where the first one does.
    if anew.place(body).is_some_and(|place| !place.first) {
        return;
    }
    let near = *at;
    let face = link.face_name.as_ref().map(|name| anew.face(body, None, name, near));
    let edge = link.edge_name.as_ref().map(|name| anew.edge(body, None, name, Some(near)));
    let vertex = link.vertex_name.as_ref().map(|name| anew.vertex(body, name));
    // The one it is read by, of the one its source is.
    let Some(Some(((holder, _), _))) = face.as_ref().or(edge.as_ref()).or(vertex.as_ref()) else { return };
    let holder = holder.clone();
    for name in link.curve_edges.iter_mut().chain(&mut link.omit_edges).filter(|name| !name.is_empty()) {
        if let Some((_, new)) = anew.edge(body, None, name, None) {
            *name = new;
        }
    }
    for (kept, new) in [(&mut link.face_name, face), (&mut link.edge_name, edge), (&mut link.vertex_name, vertex)] {
        if let Some(Some((_, new))) = new {
            *kept = Some(new);
        }
    }
    let place = anew.place(&holder);
    if let Some(onto) = place.and_then(|place| place.onto.as_ref()) {
        *at = solidcraft_doc::apply_point(onto, near);
    }
    *body = place.map_or(holder, |place| place.name.clone());
}

/// The named selections and annotations of the design on the faces and edges of the bodies `anew` name them as
/// those bodies do now.
pub(in crate::cmd) fn follow_faces(s: &mut Session, anew: &dyn BuiltAnew) {
    let mut selections = s.doc.named_selections.clone();
    // (asked for only where a body has another name now)
    let world = || s.world_state().ok();
    selections.iter_mut().flat_map(|selection| &mut selection.items).for_each(|item| follow_item(anew, item, &world));
    let mut annotations = s.doc.annotations.clone();
    for plane in &mut annotations.planes {
        if let PlaneSource::Face { face, plane, .. } = &mut plane.on {
            follow(&s.doc, anew, (&mut face.body, &mut face.origin_feature, &mut face.name), &mut face.path, Some(plane.origin));
        }
        let datums = plane.datums.iter_mut().map(|datum| &mut datum.controls);
        for controls in datums.chain(plane.frames.iter_mut().map(|frame| &mut frame.controls)) {
            match controls {
                ModelControls::Face { face, at } => {
                    follow(&s.doc, anew, (&mut face.body, &mut face.origin_feature, &mut face.name), &mut face.path, Some(*at));
                }
                ModelControls::Edge { edge, .. } => {
                    follow(&s.doc, anew, (&mut edge.body, &mut edge.origin_feature, &mut edge.name), &mut edge.path, None);
                }
                ModelControls::Dimension { .. } => {}
            }
        }
        plane.sketch.links.iter_mut().for_each(|link| follow_link(anew, link));
    }
    for surface in annotations.general.iter_mut().flat_map(|general| &mut general.surface) {
        surface.except = std::mem::take(&mut surface.except).into_iter().flat_map(|face| follow_left_out(anew, face)).collect();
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
