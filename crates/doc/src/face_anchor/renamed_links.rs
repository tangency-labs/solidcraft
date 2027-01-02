//! A linked part's face that Update Links brings in under another name, though it is the same face
//! in the same place: a feature of the part deleted and made again as it was names its faces after
//! its new number. What this design names such a face by (a fillet's edges, a hole's face, an
//! extrude's end, a projection into a sketch, a drawing's dimension, a weld's pick) takes the new
//! name, so it finds the face where it was.

use cad_geom::Aabb3;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_kernel::FaceSurface;
use solidcraft_kernel::api::FaceExact;
use solidcraft_kernel::api::topology::TopoLoop;
use solidcraft_kernel::query::Query;

use crate::weld::{FromEdges, WeldPick, WeldSettings};
use crate::weld_limits::{LimitAt, WeldLimits};
use crate::{Document, FaceMap, Feature, FeatureKind, ModelBody, ModelState};

use super::{LINKED_FACE_TOLERANCE, analytic_surface, on_surface};

impl Document {
    /// Give each face name of the bodies Import `feature` made in `before` that this design names
    /// a face by, and that no face of them answers to in `after`, the name of the one face there
    /// that is that face, unchanged and in the same place (on the same surface, bounded by the
    /// same edges), wherever this design names it: in its features, its named selections, its
    /// drawings and its welds. A name some face still answers to stays, as does one that no face, or
    /// more than one, is: its reference finds its face as before, or says it is lost. Joints and the
    /// attachments a certificate holds to a face follow their own picks
    /// ([`Document::rebind_linked_faces`]).
    pub fn follow_renamed_linked_faces(&mut self, feature: u64, before: &ModelState, after: &ModelState) {
        let ours = format!("F{feature}:");
        // The texts that can name a face of the link, in the features (an import names none; its
        // records and meshes are large), the named selections, the welds and the drawings.
        let mut used: Vec<String> = Vec::new();
        let mut naming: Vec<(usize, Value)> = Vec::new();
        for (at, f) in self.features.iter().enumerate() {
            if matches!(f.kind, FeatureKind::Import { .. } | FeatureKind::MeshImport { .. }) {
                continue;
            }
            let Ok(v) = serde_json::to_value(f) else { continue };
            let had = used.len();
            strings_with(&v, &ours, &mut used);
            if used.len() > had {
                naming.push((at, v));
            }
        }
        let selected = self.named_selections.iter().flat_map(|selection| &selection.items).filter_map(selected_face);
        used.extend(selected.filter(|name| name.contains(&ours)).map(str::to_string));
        let welded = self.welds.iter_mut().flat_map(|weld| weld_names(&mut weld.settings));
        used.extend(welded.filter(|name| name.contains(&ours)).map(|name| name.clone()));
        let component = self.links.iter().find(|(_, link)| link.feature == feature).map(|(component, _)| *component);
        let placements: Vec<u64> = self.occurrences.iter().filter(|o| Some(o.component) == component).map(|o| o.id).collect();
        let mut drawn: Vec<(String, Vec<String>)> = Vec::new();
        for old in before.bodies.iter().filter(|b| b.feature == feature) {
            let mut names: Vec<String> = Vec::new();
            for drawing in &self.drawings {
                for name in crate::drawing::remade::names_used(drawing, &old.name, feature, &placements) {
                    if name.contains(&ours) && !names.contains(&name) {
                        names.push(name);
                    }
                }
            }
            used.extend(names.iter().cloned());
            drawn.push((old.name.clone(), names));
        }
        if used.is_empty() {
            return;
        }
        // Only the faces these texts name are looked for (as written, and as a reference reads
        // them): a part can have thousands of faces made again.
        let (ids, bodies) = (std::collections::BTreeMap::new(), std::collections::BTreeMap::new());
        let read = used.iter().filter(|text| text.len() <= 64 * 1024).map(|text| crate::remap_topology(text, &ids, &bodies));
        let texts: String = used.iter().cloned().chain(read).collect::<Vec<_>>().join("\n");
        let map = renamed_faces(feature, before, after, &|name| texts.contains(name));
        if map.values().all(Option::is_none) {
            return;
        }
        let rename = |text: &str| -> Option<String> {
            if !text.contains(&ours) || text.len() > 64 * 1024 {
                return None;
            }
            // Only a name the map moves counts: any other may be written another way today.
            let today = crate::remap_topology(text, &ids, &bodies);
            let moved = crate::remap_topology_faces(text, &ids, &bodies, &map).ok()?;
            (moved != today).then_some(moved)
        };
        // Where a feature names a face is where a copy of it renames one: the copy's remap with the
        // faces found, beside the same remap with none, shows which of its texts name one. What it
        // calls itself, a body, a member or anything else a person types stays as it is.
        let moves: FaceMap = map.iter().filter(|(_, now)| now.is_some()).map(|(was, now)| (was.clone(), now.clone())).collect();
        for (at, mut v) in naming {
            let Some(f) = self.features.get_mut(at) else { continue };
            let (mut moved, mut kept) = (f.clone(), f.clone());
            if moved.remap_faces_in_place(&moves).is_err() || kept.remap_faces_in_place(&FaceMap::new()).is_err() {
                continue;
            }
            let (Ok(moved), Ok(kept)) = (serde_json::to_value(&moved), serde_json::to_value(&kept)) else { continue };
            if renamed_where(&mut v, &moved, &kept, &rename)
                && let Ok(now) = serde_json::from_value::<Feature>(v)
            {
                *f = now;
            }
        }
        for item in self.named_selections.iter_mut().flat_map(|selection| selection.items.iter_mut()) {
            if selected_face(item).is_some()
                && let Some(Value::String(name)) = item.get_mut("name")
                && let Some(now) = rename(name)
            {
                *name = now;
            }
        }
        for name in self.welds.iter_mut().flat_map(|weld| weld_names(&mut weld.settings)) {
            if let Some(now) = rename(name) {
                *name = now;
            }
        }
        let mut remade = Vec::new();
        for (body, names) in drawn {
            let names: Vec<(String, String)> = names.into_iter().filter_map(|name| rename(&name).map(|now| (name, now))).collect();
            if !names.is_empty() {
                let placements = placements.clone();
                remade.push(crate::drawing::remade::RemadeBody { body, placements, from: feature, to: feature, below: Vec::new(), names });
            }
        }
        if !remade.is_empty() {
            self.remake_drawing_references(remade);
        }
    }
}

/// The name of the face or edge a named-selection item is, if it is one: its `name`. The `name` of
/// a named body is the body's.
fn selected_face(item: &Value) -> Option<&str> {
    match item.get("type").and_then(Value::as_str) {
        Some("face" | "edge") => item.get("name")?.as_str(),
        _ => None,
    }
}

/// Every name of a face, edge or corner in a weld's `settings`: those of its picks, of the faces and
/// corners it runs from and to, and of what its clicks are kept by. Names of parts are not among them.
fn weld_names(settings: &mut WeldSettings) -> Vec<&mut String> {
    let mut names: Vec<&mut String> = Vec::new();
    let mut picks: Vec<&mut WeldPick> = settings.picks.values_mut().flatten().collect();
    for limit in settings.limits.iter_mut().flat_map(WeldLimits::each_mut) {
        match &mut limit.at {
            LimitAt::Face(pick) => picks.push(pick),
            LimitAt::Vertex { name, .. } => names.push(name),
            LimitAt::Origin(_) | LimitAt::Plane(_) => {}
        }
    }
    let mut kept: Vec<&mut FromEdges> = settings.corners_from.iter_mut().collect();
    for pick in picks {
        names.extend(&mut pick.name);
        kept.extend(&mut pick.from_edges);
    }
    for from in kept {
        names.extend(from.edges.iter_mut().chain(&mut from.on).chain(from.round.iter_mut().map(|circle| &mut circle.edge)));
    }
    names
}

/// Adds each string of `v` that holds `part` to `found`.
fn strings_with(v: &Value, part: &str, found: &mut Vec<String>) {
    match v {
        Value::String(text) if text.contains(part) => found.push(text.clone()),
        Value::Array(items) => items.iter().for_each(|item| strings_with(item, part, found)),
        Value::Object(fields) => fields.values().for_each(|item| strings_with(item, part, found)),
        _ => {}
    }
}

/// Each string of `v`, a feature as saved, that `rename` rewrites, where `moved` (the feature with
/// the faces found renamed) and `kept` (with none) differ, but in a face target a certificate holds
/// (an attachment's, which its pick renews): whether any was.
fn renamed_where(v: &mut Value, moved: &Value, kept: &Value, rename: &dyn Fn(&str) -> Option<String>) -> bool {
    match (v, moved, kept) {
        (Value::String(text), Value::String(moved), Value::String(kept)) if moved != kept => match rename(text) {
            Some(now) => {
                *text = now;
                true
            }
            None => false,
        },
        (Value::Array(items), Value::Array(moved), Value::Array(kept)) if items.len() == moved.len() && moved.len() == kept.len() => {
            items.iter_mut().zip(moved.iter().zip(kept)).fold(false, |any, (item, (moved, kept))| renamed_where(item, moved, kept, rename) | any)
        }
        (Value::Object(fields), _, _) if fields.contains_key("certificate") => false,
        (Value::Object(fields), Value::Object(moved), Value::Object(kept)) => {
            fields.iter_mut().fold(false, |any, (key, item)| match (moved.get(key), kept.get(key)) {
                (Some(moved), Some(kept)) => renamed_where(item, moved, kept, rename) | any,
                _ => any,
            })
        }
        _ => false,
    }
}

/// By each face name of the bodies Import `feature` made in `before` that `used` says this design
/// names a face by, and that no face of the same body has or answers to in `after` (a piece's name
/// its qualifier no longer gives included), the name of the one face of that body there that is the
/// same face in the same place ([`Sides::found`]), when no other face there has that name and no
/// face had it before. `None` for a name that no face, or more than one, is, and for one two bodies
/// give otherwise or one of them keeps.
fn renamed_faces(feature: u64, before: &ModelState, after: &ModelState, used: &dyn Fn(&str) -> bool) -> FaceMap {
    let mut map = FaceMap::new();
    let mut kept = std::collections::BTreeSet::new();
    for old in before.bodies.iter().filter(|b| b.feature == feature) {
        let new = after.bodies.iter().find(|b| b.feature == feature && b.definition_name() == old.definition_name());
        let was = crate::naming::face_names(old);
        let mut wanted = was.iter().enumerate().filter(|(_, name)| !name.is_empty() && used(name.as_str())).peekable();
        if wanted.peek().is_none() {
            continue;
        }
        let named = new.map(crate::naming::names);
        let now = named.as_ref().map(|named| named.faces.clone()).unwrap_or_default();
        // What a face of the body answers to now: its name, and its other and former names.
        let answers: std::collections::HashSet<&str> = named
            .iter()
            .flat_map(|named| named.faces.iter().chain(named.info.iter().flat_map(|info| info.synonyms.iter().chain(&info.aliases))))
            .map(String::as_str)
            .collect();
        let mut gone = Vec::new();
        for (index, name) in wanted {
            if answers.contains(name.as_str()) {
                kept.insert(name.clone());
            } else {
                gone.push((index, name.clone()));
            }
        }
        let sides = new.filter(|_| !gone.is_empty()).and_then(|new| Sides::of(old, new));
        for (index, name) in gone {
            let found = sides.as_ref().and_then(|sides| {
                let name = now.get(sides.found(index)?).filter(|n| !n.is_empty() && !was.contains(n))?;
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

#[cfg(test)]
thread_local! {
    /// How many faces of the old body [`Sides::found`] looked for, and how many faces of the new
    /// one passed its cheap tests (their boxes meet, on the same surface) and had their edges
    /// compared, on this thread.
    static SEARCHED: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

/// A body before an update and after it, each ready for exact queries of its edges and with each
/// face's box, to tell their faces apart.
struct Sides<'a> {
    old: &'a ModelBody,
    new: &'a ModelBody,
    old_edges: Query<'a>,
    new_edges: Query<'a>,
    /// Each face's box in either body, where the kernel boxes them: a face lies inside its box, so
    /// two faces whose boxes do not meet are not one.
    old_boxes: Option<Vec<Aabb3>>,
    new_boxes: Option<Vec<Aabb3>>,
    /// Each face of `new`'s analytic surface ([`analytic_surface`]), once asked for.
    new_surfaces: Vec<std::cell::OnceCell<Option<FaceSurface>>>,
    /// The box of `new`, inside which two surfaces are compared.
    region: Aabb3,
}

/// A face of the old body as [`Sides::found`] compares it, read once: its box, its analytic and
/// exact surfaces, the edges that bound it, a point inside it and which way it faces out there.
struct OldFace {
    bounds: Option<Aabb3>,
    analytic: Option<FaceSurface>,
    exact: FaceExact,
    rim: Vec<usize>,
    inside: Vec3,
    out: [f64; 3],
}

impl<'a> Sides<'a> {
    /// `None` for a mesh body, or one the kernel gives no box for.
    fn of(old: &'a ModelBody, new: &'a ModelBody) -> Option<Self> {
        if old.body.is_mesh() || new.body.is_mesh() {
            return None;
        }
        let region = new.body.exact_bounds().ok()?;
        let new_surfaces = (0..new.body.face_count()).map(|_| std::cell::OnceCell::new()).collect();
        let (old_boxes, new_boxes) = (old.body.face_boxes(), new.body.face_boxes());
        Some(Self { old, new, old_edges: Query::of(&old.body), new_edges: Query::of(&new.body), old_boxes, new_boxes, new_surfaces, region })
    }

    /// The one face of the new body that is face `index` of the old one, unchanged and in the same
    /// place: on the same surface (as [`super::linked_face_at`] compares them), bounded by the same
    /// edges ([`Sides::same_edge`]), and over a point inside the old face (a circle bounds two caps
    /// of a sphere), facing out of the material the same way there. `None` where no face, or more
    /// than one, is.
    fn found(&self, index: usize) -> Option<usize> {
        #[cfg(test)]
        SEARCHED.with(|n| n.set((n.get().0 + 1, n.get().1)));
        let inside = self.old.body.point_inside_face(index).ok()?;
        let out = self.old.body.face_normal_at(index, inside).ok().flatten()?;
        let face = OldFace {
            bounds: self.old_boxes.as_ref().and_then(|boxes| boxes.get(index)).map(|b| b.inflated(LINKED_FACE_TOLERANCE)),
            analytic: analytic_surface(self.old, index),
            exact: self.old.body.face_exact(index)?,
            rim: rim(self.old, index)?,
            inside,
            out: [out.x, out.y, out.z],
        };
        let mut same = (0..self.new.body.face_count()).filter(|&at| self.same_face(&face, at));
        let (Some(at), None) = (same.next(), same.next()) else { return None };
        Some(at)
    }

    /// Whether face `at` of the new body is `face` ([`Sides::found`]). A face whose box does not
    /// meet the old face's, or on another kind of surface, is turned away first.
    fn same_face(&self, face: &OldFace, at: usize) -> bool {
        if let (Some(was), Some(now)) = (&face.bounds, self.new_boxes.as_ref().and_then(|boxes| boxes.get(at)))
            && !was.meets(now)
        {
            return false;
        }
        let Some(now) = self.new_surfaces.get(at).map(|surface| surface.get_or_init(|| analytic_surface(self.new, at)).as_ref()) else {
            return false;
        };
        if let (Some(was), Some(now)) = (&face.analytic, now)
            && std::mem::discriminant(was) != std::mem::discriminant(now)
        {
            return false;
        }
        if !on_surface(face.analytic.as_ref(), &face.exact, self.new, at, now, &self.region) {
            return false;
        }
        #[cfg(test)]
        SEARCHED.with(|n| n.set((n.get().0, n.get().1 + 1)));
        let Some(mut free) = rim(self.new, at) else { return false };
        if face.rim.len() != free.len() {
            return false;
        }
        for &edge in &face.rim {
            let Some(k) = free.iter().position(|&other| self.same_edge(edge, other)) else { return false };
            free.swap_remove(k);
        }
        if self.new.body.point_lies_on_face(at, face.inside, LINKED_FACE_TOLERANCE).ok().flatten().is_none() {
            return false;
        }
        let out = self.new.body.face_normal_at(at, face.inside).ok().flatten();
        out.is_some_and(|now| solidcraft_kernel::points::same_direction(face.out, [now.x, now.y, now.z]))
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
    use crate::weld::WeldRecord;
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
        assert_eq!(Sides::of(&flat, &again).unwrap().found(0), Some(0), "two straight sheets are one face: this tests nothing");
        assert_eq!(Sides::of(&flat, &bent).unwrap().found(0), None);
        assert_eq!(Sides::of(&bent, &flat).unwrap().found(0), None);
    }

    /// A 5 mm plate of Import feature 1 over (0, 0) to (10 n, 10 n) with an n × n grid of 4 mm
    /// square holes, one in each 10 mm square, as linked from a part that names its faces `part`
    /// and their number: each face takes the link's name of its name there, as the import names
    /// the bodies it makes.
    fn plate(n: usize, part: &str) -> ModelBody {
        let size = 10.0 * n as f64;
        let outer = Loop2::polygon(&[Vec2::new(0.0, 0.0), Vec2::new(size, 0.0), Vec2::new(size, size), Vec2::new(0.0, size)]);
        let mut holes = Vec::new();
        for i in 0..n {
            for j in 0..n {
                let (x, y) = (10.0 * i as f64 + 5.0, 10.0 * j as f64 + 5.0);
                // A hole runs clockwise.
                holes.push(Loop2::polygon(&[
                    Vec2::new(x - 2.0, y - 2.0),
                    Vec2::new(x - 2.0, y + 2.0),
                    Vec2::new(x + 2.0, y + 2.0),
                    Vec2::new(x + 2.0, y - 2.0),
                ]));
            }
        }
        let body = solidcraft_kernel::extrude(&Plane::XY, &[Region2 { outer, holes }], 0.0, 5.0).unwrap().pop().unwrap();
        let carried: Vec<String> = (0..body.face_count()).map(|k| format!("{part}{k}")).collect();
        let made = crate::lineage::linked_tool_from(body, 1, &carried, None);
        let import = serde_json::json!({"id": 1, "name": "Base", "type": "import", "file": "part.sc", "step": ""});
        let feature = serde_json::from_value(import).unwrap();
        let origin = crate::naming::NamingOrigin { feature, before: std::sync::Arc::new(ModelState::default()), depth: 1, mats: Vec::new() };
        let mut plate = ModelBody::new("Plate".into(), made.body, 1);
        plate.names = crate::naming::NameCell::traced(Some(std::sync::Arc::new(origin)), made.lineage.map(std::sync::Arc::new));
        plate
    }

    /// The face of `plate` that is the first hole's wall at x = 3, by its box: x from 3 to 3, y
    /// from 3 to 7.
    fn wall(plate: &ModelBody) -> usize {
        let near = |a: f64, b: f64| (a - b).abs() < 0.01;
        let boxes = plate.body.face_boxes().unwrap();
        let mut walls = (0..boxes.len())
            .filter(|&k| near(boxes[k].min.x, 3.0) && near(boxes[k].max.x, 3.0) && near(boxes[k].min.y, 3.0) && near(boxes[k].max.y, 7.0));
        let (Some(wall), None) = (walls.next(), walls.next()) else { panic!("the plate has no one wall at x = 3 by the first hole") };
        wall
    }

    /// A Frame Member, feature 2, that names face `face` and calls itself, its body and its
    /// member `label`.
    fn member(face: &str, label: &str) -> Feature {
        serde_json::from_value(serde_json::json!({"id": 2, "name": label, "type": "frame_member", "path_sketch": 1,
            "profile": {"source": "library", "profile": {"kind": "rect_tube", "width": "40", "height": "40", "wall": "3"}},
            "face_names": [face], "body_name": label, "names": {"l1": label}}))
        .unwrap()
    }

    /// The plate `before` and `after` the update, as the link made them, with the name of the first
    /// hole's wall at x = 3 in each, and a design whose feature 2 is `member` of that wall.
    fn update(n: usize, label: Option<&str>) -> (ModelState, ModelState, String, String, Document) {
        let (was, now) = (plate(n, "a"), plate(n, "b"));
        let (old, new) = (crate::naming::face_names(&was)[wall(&was)].clone(), crate::naming::face_names(&now)[wall(&now)].clone());
        assert!(old.starts_with("F1:link:") && new.starts_with("F1:link:") && old != new, "the wall is not renamed: this tests nothing");
        let mut design = Document::new("plate");
        design.features.push(member(&old, label.unwrap_or(&old)));
        let (mut before, mut after) = (ModelState::default(), ModelState::default());
        before.bodies.push(was);
        after.bodies.push(now);
        (before, after, old, new, design)
    }

    fn feature(design: &Document) -> &Feature {
        design.features.iter().find(|f| f.id == 2).unwrap()
    }

    /// Every face of the part is made again under a new name; the design names one. Only that
    /// one is looked for, and of the faces of the new plate only that one has its edges compared:
    /// the 7 others on its plane, the walls at x = 3 of the other holes in its column, are turned
    /// away by their boxes, and the faces on other planes by their surfaces.
    #[test]
    fn only_a_face_the_design_names_is_looked_for_and_only_the_face_in_its_place_is_compared() {
        let n = 8;
        let (before, after, _, new, mut design) = update(n, Some("Member"));
        assert_eq!(before.bodies[0].body.face_count(), 6 + 4 * n * n);
        SEARCHED.with(|counts| counts.set((0, 0)));
        design.follow_renamed_linked_faces(1, &before, &after);
        assert_eq!(feature(&design).face_names, [new]);
        assert_eq!(SEARCHED.with(std::cell::Cell::get), (1, 1));
    }

    /// A Frame Member that calls itself, its body and its member by the name of the face it names
    /// keeps those: only the face it names follows the face (#43713 review).
    #[test]
    fn a_frame_member_whose_body_has_the_name_of_the_face_it_names_keeps_its_names() {
        let (before, after, old, new, mut design) = update(1, None);
        design.follow_renamed_linked_faces(1, &before, &after);
        let f = feature(&design);
        assert_eq!(f.face_names, [new]);
        assert_eq!(f.name, old);
        let FeatureKind::FrameMember { body_name, names, .. } = &f.kind else { panic!("not a Frame Member") };
        assert_eq!(body_name.as_deref(), Some(old.as_str()));
        assert_eq!(names.get("l1"), Some(&old));
    }

    /// Each place a weld names a face, an edge or a corner by takes the new name: its picks, the face
    /// and the corner it runs from and to, and what its clicks are kept by. The parts it names, here
    /// called like the face, keep their names.
    #[test]
    fn every_name_a_weld_keeps_follows_the_face_and_its_parts_keep_theirs() {
        let (before, after, old, new, mut design) = update(1, Some("Member"));
        let weld = |face: &str| -> serde_json::Value {
            let kept = |on: &str| {
                serde_json::json!({"edges": [format!("{on}|F9:+z"), "F9:+x|F9:+z"], "inward": [1.0, 2.0], "at": [0.0, 0.0, 0.0],
                    "on": format!("{on}|F9:+y|F9:+z"), "beside": old, "round": [{"edge": format!("{on}|F9:-z"), "axis": [[0.0, 0.0, 0.0], [0.0, 0.0, 1.0]]}]})
            };
            let mut corner = kept(face);
            corner["part"] = old.clone().into();
            let pick = serde_json::json!({"face": [3.0, 5.0, 2.0], "body": old, "index": 0, "name": face, "from_edges": kept(face)});
            serde_json::json!({"picks": {"ring": [pick]}, "corners_from": [corner], "limits": {
                "from": {"at": {"face": pick}}, "to": {"at": {"vertex": {"point": [3.0, 3.0, 5.0], "body": old, "name": format!("{face}|F9:+y|F9:+z")}}}}})
        };
        let mut settings: WeldSettings = serde_json::from_value(weld(&old)).unwrap();
        for name in weld_names(&mut settings) {
            assert!(name.contains(&old) || name == "F9:+x|F9:+z", "{name}");
        }
        design.welds.push(WeldRecord {
            id: 7,
            number: 1,
            label: None,
            settings,
            symbol: None,
            symbol_place: None,
            suppressed: false,
            symbol_deleted: false,
            review: None,
            tests: Vec::new(),
        });
        design.follow_renamed_linked_faces(1, &before, &after);
        let mut want: WeldSettings = serde_json::from_value(weld(&new)).unwrap();
        // (an edge's or a corner's faces are written in order)
        let (ids, bodies) = (std::collections::BTreeMap::new(), std::collections::BTreeMap::new());
        for name in weld_names(&mut want) {
            *name = crate::remap_topology(name, &ids, &bodies);
        }
        assert_eq!(design.welds[0].settings, want);
    }
}
