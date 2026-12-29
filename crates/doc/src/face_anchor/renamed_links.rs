//! A linked part's face that Update Links brings in under another name, though it is the same face
//! in the same place: a feature of the part deleted and made again as it was names its faces after
//! its new number. What this design names such a face by (a fillet's edges, a hole's face, an
//! extrude's end, a projection into a sketch, a drawing's dimension) takes the new name, so it finds
//! the face where it was.

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_kernel::api::topology::TopoLoop;
use solidcraft_kernel::query::Query;

use crate::walk::{Ref, Walk};
use crate::{BodyName, Document, FaceMap, Feature, FeatureKind, FeatureName, ModelBody, ModelState};

use super::{LINKED_FACE_TOLERANCE, on_surface};

impl Document {
    /// Give each face name of the bodies Import `feature` made in `before` that no face of them
    /// answers to in `after` the name of the one face there that is that face, unchanged and in the
    /// same place (on the same surface, bounded by the same edges), wherever this design names it:
    /// in its features, its named selections and its drawings. A name some face still answers to
    /// stays, as does one that no face, or more than one, is: its reference finds its face as
    /// before, or says it is lost. Joints and the attachments a certificate holds to a face follow
    /// their own picks ([`Document::rebind_linked_faces`]).
    pub fn follow_renamed_linked_faces(&mut self, feature: u64, before: &ModelState, after: &ModelState) {
        let map = renamed_faces(feature, before, after);
        if map.values().all(Option::is_none) {
            return;
        }
        let ours = format!("F{feature}:");
        let rename = |text: &str| -> Option<String> {
            if !text.contains(&ours) || text.len() > 64 * 1024 {
                return None;
            }
            let (ids, bodies) = (std::collections::BTreeMap::new(), std::collections::BTreeMap::new());
            // Only a name the map moves counts: any other may be written another way today.
            let today = crate::remap_topology(text, &ids, &bodies);
            let moved = crate::remap_topology_faces(text, &ids, &bodies, &map).ok()?;
            (moved != today).then_some(moved)
        };
        // An import names no face; its records and meshes are large.
        let names_faces = |f: &&mut Feature| !matches!(f.kind, FeatureKind::Import { .. } | FeatureKind::MeshImport { .. });
        for f in self.features.iter_mut().filter(names_faces) {
            let Ok(mut v) = serde_json::to_value(&*f) else { continue };
            if renamed_strings(&mut v, &rename)
                && let Ok(mut moved) = serde_json::from_value::<Feature>(v)
            {
                keep_labels(&mut moved, f);
                *f = moved;
            }
        }
        // A named face or edge is its item's `name`; a named body's `name` is the body's.
        for item in self.named_selections.iter_mut().flat_map(|selection| selection.items.iter_mut()) {
            if matches!(item.get("type").and_then(Value::as_str), Some("face" | "edge"))
                && let Some(Value::String(name)) = item.get_mut("name")
                && let Some(now) = rename(name)
            {
                *name = now;
            }
        }
        let component = self.links.iter().find(|(_, link)| link.feature == feature).map(|(component, _)| *component);
        let placements: Vec<u64> = self.occurrences.iter().filter(|o| Some(o.component) == component).map(|o| o.id).collect();
        let mut remade = Vec::new();
        for old in before.bodies.iter().filter(|b| b.feature == feature) {
            let mut names: Vec<(String, String)> = Vec::new();
            for drawing in &self.drawings {
                for name in crate::drawing::remade::names_used(drawing, &old.name, feature, &placements) {
                    if !names.iter().any(|(was, _)| *was == name)
                        && let Some(now) = rename(&name)
                    {
                        names.push((name, now));
                    }
                }
            }
            if !names.is_empty() {
                let (body, placements) = (old.name.clone(), placements.clone());
                remade.push(crate::drawing::remade::RemadeBody { body, placements, from: feature, to: feature, below: Vec::new(), names });
            }
        }
        if !remade.is_empty() {
            self.remake_drawing_references(remade);
        }
    }
}

/// `moved`, feature `was` with its references renamed, given back what `was` calls itself and the
/// bodies, features and parameters it names: labels a person types (`timeline.rename` takes any
/// text), which may read like a face's name without being one.
fn keep_labels(moved: &mut Feature, was: &Feature) {
    moved.name.clone_from(&was.name);
    for (now, then) in [
        (&mut moved.body_names, &was.body_names),
        (&mut moved.requested_body_names, &was.requested_body_names),
        (&mut moved.param_names, &was.param_names),
        (&mut moved.participants, &was.participants),
        (&mut moved.kept_names, &was.kept_names),
        (&mut moved.requested_kept_names, &was.requested_kept_names),
        (&mut moved.split_names, &was.split_names),
    ] {
        now.clone_from(then);
    }
    moved.added_by_open.clone_from(&was.added_by_open);
    // The bodies and features its kind names, in the order the walk visits them in both.
    let mut labels = Vec::new();
    was.kind.walk_refs(&mut |r| match r {
        Ref::FeatureName(name) => labels.push(name.as_ref().to_string()),
        Ref::Body(body) => labels.push(body.as_ref().to_string()),
        Ref::Sketch(_) | Ref::Feature(_) => {}
    });
    let mut labels = labels.into_iter();
    moved.kind.walk_refs_mut(&mut |r| match r {
        Ref::FeatureName(name) => {
            if let Some(label) = labels.next() {
                *name = FeatureName(label);
            }
        }
        Ref::Body(body) => {
            if let Some(label) = labels.next() {
                *body = BodyName(label);
            }
        }
        Ref::Sketch(_) | Ref::Feature(_) => {}
    });
}

/// Each string in `v` that `rename` rewrites, rewritten, but in a face target a certificate holds
/// (an attachment's, which its pick renews) and the face name of a sketch's projection of the face
/// it is on: whether any was.
fn renamed_strings(v: &mut Value, rename: &dyn Fn(&str) -> Option<String>) -> bool {
    match v {
        Value::String(text) => match rename(text) {
            Some(now) => {
                *text = now;
                true
            }
            None => false,
        },
        Value::Array(items) => items.iter_mut().fold(false, |changed, item| renamed_strings(item, rename) | changed),
        Value::Object(fields) if fields.contains_key("certificate") => false,
        Value::Object(fields) => {
            // A sketch's projection of the face it is on follows its attachment, renamed with it
            // (`Document::rename_attached_outlines`), not the map.
            let own_face = fields.get("auto_face") == Some(&Value::Bool(true));
            let fields = fields.iter_mut().filter(|(key, _)| !own_face || key.as_str() != "face_name");
            fields.fold(false, |changed, (_, item)| renamed_strings(item, rename) | changed)
        }
        _ => false,
    }
}

/// By each face name of the bodies Import `feature` made in `before` that no face of the same body
/// has or answers to in `after` (a piece's name its qualifier no longer gives included), the name
/// of the one face of that body there that is the same face in the same place
/// ([`Sides::same_face`]), when no other face there has that name and no face had it before.
/// `None` for a name that no face, or more than one, is, and for one two bodies give otherwise or
/// one of them keeps.
fn renamed_faces(feature: u64, before: &ModelState, after: &ModelState) -> FaceMap {
    let mut map = FaceMap::new();
    let mut kept = std::collections::BTreeSet::new();
    for old in before.bodies.iter().filter(|b| b.feature == feature) {
        let new = after.bodies.iter().find(|b| b.feature == feature && b.definition_name() == old.definition_name());
        let (was, named) = (crate::naming::face_names(old), new.map(crate::naming::names));
        let now = named.as_ref().map(|named| named.faces.clone()).unwrap_or_default();
        // What a face of the body answers to now: its name, and its other and former names.
        let answers: std::collections::HashSet<&str> = named
            .iter()
            .flat_map(|named| named.faces.iter().chain(named.info.iter().flat_map(|info| info.synonyms.iter().chain(&info.aliases))))
            .map(String::as_str)
            .collect();
        let mut gone = Vec::new();
        for (index, name) in was.iter().enumerate().filter(|(_, name)| !name.is_empty()) {
            if answers.contains(name.as_str()) {
                kept.insert(name.clone());
            } else {
                gone.push((index, name.clone()));
            }
        }
        let sides = new.filter(|_| !gone.is_empty()).and_then(|new| Sides::of(old, new));
        for (index, name) in gone {
            let found = sides.as_ref().and_then(|sides| {
                let mut same = (0..sides.new.body.face_count()).filter(|&at| sides.same_face(index, at));
                let (Some(at), None) = (same.next(), same.next()) else { return None };
                let name = now.get(at).filter(|n| !n.is_empty() && !was.contains(n))?;
                (now.iter().filter(|other| *other == name).count() == 1).then(|| name.clone())
            });
            let entry = map.entry(name).or_insert_with(|| found.clone());
            if *entry != found {
                *entry = None;
            }
        }
    }
    for name in kept {
        if let Some(found) = map.get_mut(&name) {
            *found = None;
        }
    }
    map
}

/// A body before an update and after it, each ready for exact queries of its edges, to tell their
/// faces apart.
struct Sides<'a> {
    old: &'a ModelBody,
    new: &'a ModelBody,
    old_edges: Query<'a>,
    new_edges: Query<'a>,
    /// The box of `new`, inside which two surfaces are compared.
    region: cad_geom::Aabb3,
}

impl<'a> Sides<'a> {
    /// `None` for a mesh body, or one the kernel gives no box for.
    fn of(old: &'a ModelBody, new: &'a ModelBody) -> Option<Self> {
        if old.body.is_mesh() || new.body.is_mesh() {
            return None;
        }
        let region = new.body.exact_bounds().ok()?;
        Some(Self { old, new, old_edges: Query::of(&old.body), new_edges: Query::of(&new.body), region })
    }

    /// Whether face `at` of the new body is face `index` of the old one, unchanged and in the same
    /// place: on the same surface (as [`super::linked_face_at`] compares them), bounded by the same
    /// edges, and over a point inside the old face (a circle bounds two caps of a sphere), facing
    /// out of the material the same way there. Each edge of one is one of the other's
    /// ([`Sides::same_edge`]).
    fn same_face(&self, index: usize, at: usize) -> bool {
        let analytic = solidcraft_kernel::face_surface(&self.old.body, index).filter(|s| !s.is_lemon());
        let Some(exact) = self.old.body.face_exact(index) else { return false };
        if !on_surface(analytic.as_ref(), &exact, self.new, at, &self.region) {
            return false;
        }
        let (Some(rim), Some(mut free)) = (rim(self.old, index), rim(self.new, at)) else { return false };
        if rim.len() != free.len() {
            return false;
        }
        for edge in rim {
            let Some(k) = free.iter().position(|&other| self.same_edge(edge, other)) else { return false };
            free.swap_remove(k);
        }
        let Ok(inside) = self.old.body.point_inside_face(index) else { return false };
        if self.new.body.point_lies_on_face(at, inside, LINKED_FACE_TOLERANCE).ok().flatten().is_none() {
            return false;
        }
        let out = |b: &ModelBody, face: usize| b.body.face_normal_at(face, inside).ok().flatten().map(|n| [n.x, n.y, n.z]);
        matches!((out(self.old, index), out(self.new, at)), (Some(was), Some(now)) if solidcraft_kernel::points::same_direction(was, now))
    }

    /// Whether edge `edge` of the old body and edge `other` of the new one are one curve between
    /// the same ends. Two straight edges are when the ends of each lie on the other; two arcs of
    /// circles when their ends and their points a quarter, half and three quarters along do (three
    /// points of an arc make its circle, a whole circle's too). Points do not make any other curve
    /// (a spline can pass through all of them and still leave the line between): such an edge is
    /// the other only when both are the very same curve over the same stretch.
    fn same_edge(&self, edge: usize, other: usize) -> bool {
        use solidcraft_kernel::EdgeCurveKind::{Circle, Line};
        match (self.old.body.edge_curve_kind(edge), self.new.body.edge_curve_kind(other)) {
            (Line, Line) | (Circle { .. }, Circle { .. }) => {
                runs_along(&self.old_edges, edge, self.new, other) && runs_along(&self.new_edges, other, self.old, edge)
            }
            _ => self.old.body.edge_exact(edge).is_some_and(|curve| self.new.body.edge_exact(other).as_ref() == Some(&curve)),
        }
    }
}

/// The edges that bound face `face` of `b`: those of its loops, but a seam (an edge its loops run
/// along both ways, which bounds nothing). `None` for a face the body does not have.
fn rim(b: &ModelBody, face: usize) -> Option<Vec<usize>> {
    let mut edges: Vec<u32> = b
        .body
        .topology()
        .face_loops(face)?
        .into_iter()
        .flat_map(|l| match l {
            TopoLoop::Edges(edges) => edges.into_iter().map(|(edge, _)| edge).collect::<Vec<u32>>(),
            TopoLoop::Vertex(_) => Vec::new(),
        })
        .collect();
    edges.sort_unstable();
    let twice = |k: usize, edge: &u32| k.checked_sub(1).and_then(|j| edges.get(j)) == Some(edge) || edges.get(k + 1) == Some(edge);
    Some(edges.iter().enumerate().filter(|(k, edge)| !twice(*k, edge)).map(|(_, edge)| *edge as usize).collect())
}

/// Whether edge `edge` of the body `edges` queries runs along edge `other` of `b`: its ends and its
/// points a quarter, half and three quarters along its parameter lie on it.
fn runs_along(edges: &Query<'_>, edge: usize, b: &ModelBody, other: usize) -> bool {
    let Some([t0, t1]) = edges.edge_interval(edge) else { return false };
    let on = |p: Vec3| solidcraft_kernel::edge_distance(&b.body, other, p).is_ok_and(|d| d.is_some_and(|d| d <= LINKED_FACE_TOLERANCE));
    [0.0, 0.25, 0.5, 0.75, 1.0].into_iter().all(|part| edges.edge_at(edge, t0 + part * (t1 - t0)).is_some_and(|(p, _)| on(p)))
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use cad_values::{Loop2, Plane, Region2, Seg2, Vec2};

    /// A 10 mm square sheet on XY whose bottom edge is `bottom`.
    fn sheet(bottom: Seg2) -> ModelBody {
        let line = |a: [f64; 2], b: [f64; 2]| Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) };
        let segs = vec![bottom, line([10.0, 0.0], [10.0, 10.0]), line([10.0, 10.0], [0.0, 10.0]), line([0.0, 10.0], [0.0, 0.0])];
        let body = solidcraft_kernel::patch_region(&Plane::XY, &Region2 { outer: Loop2 { segs }, holes: Vec::new() }).unwrap();
        ModelBody::new("Sheet".into(), body, 1)
    }

    /// A straight bottom edge from (0, 0) to (10, 0), and a cubic with control points (0, 0),
    /// (10/3, 2), (20/3, -2) and (10, 0): the cubic has the line's ends and passes through its
    /// middle (5, 0) at t = 1/2, but at t = 1/4 it lies 3 (3/4)² (1/4) 2 - 3 (3/4) (1/4)² 2, that
    /// is 0.84375 - 0.28125 = 0.5625 mm, off the line. The sheets bounded by them are not one
    /// face; two straight ones are.
    #[test]
    fn a_face_whose_straight_edge_became_a_curve_through_its_ends_and_middle_is_not_the_same_face() {
        let straight = || Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(10.0, 0.0) };
        let wavy = Seg2::Cubic { p0: Vec2::new(0.0, 0.0), p1: Vec2::new(10.0 / 3.0, 2.0), p2: Vec2::new(20.0 / 3.0, -2.0), p3: Vec2::new(10.0, 0.0) };
        let (flat, again, bent) = (sheet(straight()), sheet(straight()), sheet(wavy));
        assert!(Sides::of(&flat, &again).unwrap().same_face(0, 0), "two straight sheets are one face: this tests nothing");
        assert!(!Sides::of(&flat, &bent).unwrap().same_face(0, 0));
        assert!(!Sides::of(&bent, &flat).unwrap().same_face(0, 0));
    }
}
