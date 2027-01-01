//! How far the picks of a saved step lie from the faces and edges their names find.
//!
//! A name made by an older build can mean another face than the same name does now
//! ([`Feature::tool_faces_where_placed`]). When a cut is made again in front of the steps that use
//! its faces, the places those steps were picked at say which of the two their names mean.

use std::collections::BTreeSet;

use super::*;
use crate::BodyName;
use crate::name_lookup::locate_edge;

/// How well names fit the places they were picked at.
#[derive(Clone, Copy, Debug, Default)]
pub struct PicksOff {
    /// Whether anything was compared.
    seen: bool,
    /// Picks whose names find nothing.
    lost: usize,
    /// Picks that lie beside what their names find.
    beside: usize,
    /// How far those lie from it, added up.
    distance: f64,
}

impl PicksOff {
    /// Count one more pick, `distance` from what its name finds, if that finds anything.
    pub fn add(&mut self, distance: Option<f64>) {
        self.seen = true;
        match distance {
            None => self.lost += 1,
            Some(distance) if distance > solidcraft_geom::LINEAR_TOL => {
                self.beside += 1;
                self.distance += distance;
            }
            Some(_) => {}
        }
    }

    /// Whether anything was compared.
    pub fn any(&self) -> bool {
        self.seen
    }

    /// Whether every pick lies on what its name finds.
    pub fn fits(&self) -> bool {
        self.lost == 0 && self.beside == 0
    }

    /// Whether these names fit better than `other`. A name that finds nothing is worse than any
    /// distance, and one pick far away doesn't outvote several that lie on their faces.
    pub fn better_than(&self, other: &PicksOff) -> bool {
        (self.lost, self.beside, self.distance) < (other.lost, other.beside, other.distance)
    }
}

/// Whether a feature of this kind names the faces it makes after the faces of its tool body, where a mark
/// says how the two are compared ([`Feature::tool_faces_where_placed`]).
pub fn names_faces_after_a_tool(kind: &FeatureKind) -> bool {
    matches!(kind, FeatureKind::Split { .. } | FeatureKind::SolidSweep { .. } | FeatureKind::TabSlot { .. })
}

impl ModelState {
    /// The features that made the faces which cut `id` names its own after, for the tools whose
    /// component stands elsewhere than the body it changed. Empty for any other feature.
    pub fn moved_tool_makers(&self, id: u64) -> BTreeSet<u64> {
        let mut makers = BTreeSet::new();
        for origin in self.bodies.iter().filter_map(|b| b.names.origin.as_ref()) {
            if origin.feature.id != id || origin.tools_elsewhere.is_empty() {
                continue;
            }
            for tool in origin.tools_without_history().into_iter().filter_map(|name| origin.before.body(name)) {
                for name in crate::naming::names(tool).faces.iter() {
                    makers.extend(crate::persistent_name::FaceName::parse(name).into_iter().flat_map(|name| name.features()).map(|made| made.0));
                }
            }
        }
        makers
    }

    /// The names of the faces that `other`, the same model with the faces of cut `id` named another way,
    /// calls something else.
    pub fn faces_named_otherwise(&self, other: &ModelState, id: u64) -> BTreeSet<String> {
        let mut differ = BTreeSet::new();
        for b in self.bodies.iter().filter(|b| b.names.origin.as_ref().is_some_and(|origin| origin.feature.id == id)) {
            let Some(was) = other.body(&b.name) else { continue };
            for (now, was) in crate::naming::names(b).faces.iter().zip(crate::naming::names(was).faces.iter()).filter(|(now, was)| now != was) {
                differ.extend([now.clone(), was.clone()]);
            }
        }
        differ
    }
}

/// Drawing `d` in words, for a message.
pub fn drawing_in_words(d: &crate::drawing::Drawing) -> String {
    format!("drawing `{}`", d.name)
}

/// The drawings and annotation planes with something on a face in `names`, or on an edge of one, that saves
/// no place on it: a note, a balloon, a centre mark, a tolerance frame. Each in words, for a message.
pub fn marks_without_place(doc: &Document, names: &BTreeSet<String>) -> Vec<String> {
    let whole = |text: &str, name: &str| {
        text.match_indices(name).any(|(at, _)| !text.get(at + name.len()..).is_some_and(|rest| rest.starts_with(char::is_alphanumeric)))
    };
    let on = |text: &str| names.iter().any(|name| !name.is_empty() && whole(text, name));
    let drawings = doc.drawings.iter().filter(|d| {
        let Ok(mut saved) = serde_json::to_value::<&crate::drawing::Drawing>(d) else { return true };
        // What a dimension reads says more than its names.
        saved.as_object_mut().and_then(|all| all.remove("dimensions"));
        names_model(&saved, &on)
    });
    let planes = doc.annotations.planes.iter().filter(|p| serde_json::to_value(p).map_or(true, |saved| names_model(&saved, &on)));
    drawings.map(|d| drawing_in_words(d)).chain(planes.map(|p| format!("annotation plane `{}`", p.name))).collect()
}

/// Whether a reference to the model anywhere in the record `saved` ([`crate::model_ref`]: a body, the feature
/// that made it and a name) has a name that is `on` a face asked for.
fn names_model(saved: &serde_json::Value, on: &dyn Fn(&str) -> bool) -> bool {
    use serde_json::Value;
    match saved {
        Value::Object(fields) => {
            let reference = fields.contains_key("body") && fields.contains_key("origin_feature");
            let named = |value: &Value| match value {
                Value::String(name) => on(name),
                Value::Array(names) => names.iter().filter_map(Value::as_str).any(on),
                _ => false,
            };
            (reference && ["name", "edges"].iter().filter_map(|key| fields.get(*key)).any(named))
                || fields.values().any(|value| names_model(value, on))
        }
        Value::Array(items) => items.iter().any(|value| names_model(value, on)),
        _ => false,
    }
}

/// Whether `name`, of a face or an edge, holds a face made by one of `makers`.
fn made_by_one_of(name: &str, makers: &BTreeSet<u64>) -> bool {
    name.match_indices('F').any(|(at, _)| {
        let inside = name.get(..at).and_then(|before| before.chars().next_back()).is_some_and(char::is_alphanumeric);
        let id = name.get(at + 1..).and_then(|rest| rest.split_once(':')).and_then(|(id, _)| id.parse::<u64>().ok());
        !inside && id.is_some_and(|id| makers.contains(&id))
    })
}

/// The edges step `f` names, each with the body it is given on, where it says one, and its pick.
fn named_edges(f: &Feature) -> Vec<(Option<&BodyName>, Vec3, &str)> {
    let picks: Vec<(Option<&BodyName>, Vec3)> = match &f.kind {
        FeatureKind::Fillet { body, edges, .. } | FeatureKind::Chamfer { body, edges, .. } | FeatureKind::Dogbone { body, edges, .. } => {
            edges.iter().map(|p| (body.as_ref(), p.0)).collect()
        }
        kind => edge_picks::edge_picks(kind),
    };
    picks.into_iter().zip(&f.edge_names).map(|((body, p), name)| (body, p, name.as_str())).collect()
}

/// The faces (`true`) and edges (`false`) sketch links of step `f` name, each with its body and its pick.
fn linked(f: &Feature) -> Vec<(bool, &str, Vec3, &str)> {
    use solidcraft_sketch::LinkSource;
    let FeatureKind::Sketch { sketch, .. } = &f.kind else { return Vec::new() };
    let named = sketch.links.iter().filter_map(|l| match &l.source {
        LinkSource::Face { body, at } => Some((true, body.as_str(), *at, l.face_name.as_deref()?)),
        LinkSource::Edge { body, at } => Some((false, body.as_str(), *at, l.edge_name.as_deref()?)),
        _ => None,
    });
    named.collect()
}

/// The faces (`true`) and edges (`false`) the design itself names, each with its body and the point saved
/// with it: coloured faces, those with a picture or a plugin screen, and kept measurements.
fn kept(doc: &Document) -> Vec<(bool, &str, Vec3, &str)> {
    let mut out = Vec::new();
    out.extend(doc.appearances.faces.iter().filter_map(|f| Some((true, f.body.as_str(), f.point, f.name.as_deref()?))));
    out.extend(doc.print_faces.values().chain(doc.plugin_screens.values()).map(|f| (true, f.body.as_str(), f.point, f.name.as_str())));
    let measured = doc.measurements.iter().flat_map(|m| &m.items).filter(|i| i.kind == "face" || i.kind == "edge");
    out.extend(measured.filter_map(|i| Some((i.kind == "face", i.body.as_str(), Vec3::from(i.at?), i.name.as_str()))));
    out
}

/// Whether something of the design that is no step names a face made by one of `makers`: a joint, a
/// coloured face, a kept measurement.
pub fn design_names_faces_of(doc: &Document, makers: &BTreeSet<u64>) -> bool {
    let ours = |name: &str| made_by_one_of(name, makers);
    kept(doc).iter().any(|k| ours(k.3)) || crate::joints::names_a_side(doc, &ours)
}

/// Whether drawing dimension `d` measures to a face made by one of `makers`, or to an edge of one.
pub fn dimension_names_faces_of(d: &crate::drawing::dimension::Dimension, makers: &BTreeSet<u64>) -> bool {
    use crate::model_ref::Reference;
    d.kind.references().into_iter().any(|r| match r {
        Reference::Edge(edge) => made_by_one_of(&edge.name, makers),
        Reference::Face(face) => made_by_one_of(&face.name, makers),
        Reference::Point(point) => point.edges.iter().any(|name| made_by_one_of(name, makers)),
    })
}

/// As [`named_picks_off`], for what [`design_names_faces_of`] looks at, in the finished design `st`.
pub fn design_picks_off(doc: &Document, st: &ModelState, makers: &BTreeSet<u64>, off: &mut PicksOff) {
    let ours = |name: &str| made_by_one_of(name, makers);
    for (is_face, body, p, name) in kept(doc).into_iter().filter(|k| ours(k.3)) {
        // The point is where the body was made; the body may stand elsewhere now.
        let at = st.body(body).map_or(p, |b| crate::apply_point(&b.source_transform, p));
        off.add(if is_face { face_off(st, body, at, name) } else { edge_off(st, Some(body), at, name) });
    }
    crate::joints::sides_off(doc, st, &ours, off);
}

/// How far `p` lies from the edge `name` of `body` (of any body without one).
fn edge_off(st: &ModelState, body: Option<&str>, p: Vec3, name: &str) -> Option<f64> {
    let on = st.bodies.iter().filter(|b| body.is_none_or(|body| b.name == body) && !b.body.is_mesh());
    on.filter_map(|b| locate_edge(b, name, p).ok()).map(|hit| if hit.on_point { 0.0 } else { hit.point.dist(p) }).reduce(f64::min)
}

/// How far `p` lies from the face `name` of `body`.
fn face_off(st: &ModelState, body: &str, p: Vec3, name: &str) -> Option<f64> {
    let hit = crate::name_lookup::locate_face_on_body(st, Some(body), name, p)?;
    Some(if hit.on_point { 0.0 } else { hit.point.dist(p) })
}

/// Whether step `f` picked a face or an edge whose name holds a face made by one of `makers`.
pub fn names_faces_of(f: &Feature, makers: &BTreeSet<u64>) -> bool {
    let linked = linked(f);
    f.face_names.iter().chain(&f.edge_names).map(String::as_str).chain(linked.iter().map(|l| l.3)).any(|name| made_by_one_of(name, makers))
}

/// Add to `off` how far the picks of step `f` lie from what their names find in `st`, the state the step
/// reads, for the names that hold a face made by one of `makers`.
pub fn named_picks_off(doc: &Document, vals: &BTreeMap<String, Value>, st: &ModelState, f: &Feature, makers: &BTreeSet<u64>, off: &mut PicksOff) {
    let ours = |name: &str| made_by_one_of(name, makers);
    // The faces as the step finds them when it is built.
    let mut faces = f.clone();
    faces.face_names.iter_mut().filter(|name| !ours(name)).for_each(String::clear);
    if faces.face_names.iter().any(|name| !name.is_empty()) {
        match with_named_face_points(doc, vals, st, &faces) {
            Ok(Some((found, _))) => {
                let (picked, now) = (f.kind.face_points(), found.kind.face_points());
                for (p, _) in picked.iter().zip(&faces.face_names).filter(|(_, name)| !name.is_empty()) {
                    off.add(now.iter().map(|q| q.dist(*p)).reduce(f64::min));
                }
            }
            // It looks its face up in another way, and no point says where.
            Ok(None) => {}
            Err(_) => off.add(None),
        }
    }
    for (body, p, name) in named_edges(f).into_iter().filter(|(.., name)| ours(name)) {
        off.add(edge_off(st, body.map(AsRef::as_ref), p, name));
    }
    for (is_face, body, p, name) in linked(f).into_iter().filter(|(.., name)| ours(name)) {
        off.add(if is_face { face_off(st, body, p, name) } else { edge_off(st, Some(body), p, name) });
    }
}
