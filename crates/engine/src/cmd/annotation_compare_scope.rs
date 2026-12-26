//! What became of the faces and edges a requirement is on, between two versions of a design:
//! `annotation.compare`'s question to the exact model. A face with the very same surface and
//! outline is the same. Flat faces on one plane are taken from each other as regions, so what was
//! lost and what was added is known; a curved face is measured. The kernel does the geometry
//! ([`solidcraft_kernel::planar_regions_boolean`], [`solidcraft_kernel::axes::same_surface`]) and
//! `cad-geom` the maths on points and circles; what they can't tell stays open, never the same and
//! never another one.

use std::collections::HashMap;
use std::sync::Arc;

use cad_geom::constraint::frame_normal;
use cad_geom::cylinder::circles_coincide;
use cad_geom::expected_measure::{ExpectedMeasure, MEASURE_ACCURACY};
use cad_geom::loop_flatten::{same_ends, within};
use cad_values::Region2;
use solidcraft_doc::annotations::{annotated_edge, annotated_faces};
use solidcraft_doc::persistent_name::{EdgeName, FaceName, Suffix};
use solidcraft_doc::{FeatureKind, ModelBody, ModelState, PatternKind, naming};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::BoolOp;
use solidcraft_kernel::api::record::brep::{Brep, Curve, Edge, Frame, Loop, Shell};
use solidcraft_kernel::api::record::{Plane, Vec3};

use crate::Session;

/// The most pairs of faces, edges and corners that differ and are measured: past it, the others stay
/// open.
const MAX_MEASURED: usize = 2_000;
/// The part of a face's area below which two measured areas are one.
const SAME_AREA: f64 = 1e-6;
/// How near two points must be to be one, in mm: a nanometre.
const SAME_POINT: f64 = 1e-6;
/// The most corners tried to see which way a curved face looks.
const MAX_CORNERS: usize = 8;

/// Why something past [`MAX_MEASURED`] stays open.
const NOT_MEASURED: &str = "too much differs to measure all of it, and this was not measured";
/// Why something on a body without a readable record stays open.
const NOT_READ: &str = "this build can't read its exact geometry";

/// What became of a face or edge.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Scope {
    Same,
    Changed(ScopeChange),
    /// Not told: why.
    Open(String),
    /// Not found on one of the two models: its status says that.
    NotFound,
}

/// Where the thing one name finds in the open design lies, beside what another name found in the
/// saved one.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Place {
    /// Exactly there: one thing made in two ways.
    Same,
    /// Surely elsewhere, or of another shape.
    Other,
    /// Not told: why.
    Unknown(String),
}

/// How a face or edge changed: areas in mm², `lost` and `added` only where they are known.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct ScopeChange {
    pub before: Option<f64>,
    pub after: Option<f64>,
    pub lost: Option<f64>,
    pub added: Option<f64>,
    pub why: String,
}

/// The faces and edges of two versions, compared as they are asked for; each answer is kept.
pub(super) struct Scopes<'a> {
    before: &'a Session,
    after: &'a Session,
    states: [Arc<ModelState>; 2],
    same_bodies: HashMap<(usize, usize), bool>,
    faces: HashMap<(usize, usize, String), Scope>,
    edges: HashMap<(usize, usize, String), Scope>,
    corners: HashMap<(usize, usize, String), Scope>,
    edge_names: HashMap<(usize, usize), Arc<Vec<String>>>,
    corner_names: HashMap<(usize, usize), Arc<Vec<String>>>,
    places: HashMap<(Pair, &'static str, String, String), Place>,
    measured: usize,
}

/// A body of each version, by its place in its model.
type Pair = (usize, usize);

/// A body by its name and, when it is known, the feature that made it.
pub(super) type BodyOf<'n> = (&'n str, Option<u64>);

impl<'a> Scopes<'a> {
    pub fn new(before: &'a Session, after: &'a Session) -> Scopes<'a> {
        Scopes {
            before,
            after,
            states: [before.model.state(), after.model.state()],
            same_bodies: HashMap::new(),
            faces: HashMap::new(),
            edges: HashMap::new(),
            corners: HashMap::new(),
            edge_names: HashMap::new(),
            corner_names: HashMap::new(),
            places: HashMap::new(),
            measured: 0,
        }
    }

    /// The bodies `before` and `after` name, one in each version.
    fn pair(&self, before: BodyOf, after: BodyOf) -> Option<Pair> {
        let [a, b] = &self.states;
        let find = |st: &ModelState, (name, origin): BodyOf| {
            st.bodies.iter().position(|b| b.name == name && origin.is_none_or(|f| f == b.feature) && !b.body.is_mesh())
        };
        Some((find(a, before)?, find(b, after)?))
    }

    fn body(&self, side: usize, index: usize) -> Option<&ModelBody> {
        self.states.get(side)?.bodies.get(index)
    }

    /// The two bodies have the same faces, edges and corners, item for item.
    fn same_body(&mut self, pair: Pair) -> bool {
        if let Some(known) = self.same_bodies.get(&pair) {
            return *known;
        }
        let same = match (self.body(0, pair.0), self.body(1, pair.1)) {
            (Some(a), Some(b)) => a.body.same_content(&b.body),
            _ => false,
        };
        self.same_bodies.insert(pair, same);
        same
    }

    /// Room to measure one more pair.
    fn room(&mut self) -> bool {
        self.measured += 1;
        self.measured <= MAX_MEASURED
    }

    /// What became of face `name`, on body `before` of the saved design and `after` of the open one.
    pub fn face(&mut self, before: BodyOf, after: BodyOf, name: &str) -> Scope {
        let Some(pair) = self.pair(before, after).filter(|_| !name.is_empty()) else { return Scope::NotFound };
        let key = (pair.0, pair.1, name.to_owned());
        if let Some(known) = self.faces.get(&key) {
            return known.clone();
        }
        let found = self.compare_face(pair, name);
        self.faces.insert(key, found.clone());
        found
    }

    fn compare_face(&mut self, pair: Pair, name: &str) -> Scope {
        let one_body = self.same_body(pair);
        let [before, after] = self.states.clone();
        let (Some(a), Some(b)) = (before.bodies.get(pair.0), after.bodies.get(pair.1)) else { return Scope::NotFound };
        let (old, new) = (annotated_faces(a, name), annotated_faces(b, name));
        if old.is_empty() || new.is_empty() {
            return Scope::NotFound;
        }
        if one_body && old == new {
            return Scope::Same;
        }
        let (Ok(ra), Ok(rb)) = (a.body.try_record(), b.body.try_record()) else {
            return Scope::Open(NOT_READ.into());
        };
        if let ([f], [g]) = (old.as_slice(), new.as_slice())
            && same_face(ra, *f, rb, *g)
            && sides(ra, *f) == sides(rb, *g)
        {
            return Scope::Same;
        }
        if !self.room() {
            return Scope::Open(NOT_MEASURED.into());
        }
        let change = match measure_faces(a, &old, b, &new) {
            Scope::Changed(change) => change,
            other => return other,
        };
        // Where the old face was, is there another face now? Then the name may have gone to
        // another one of several like features.
        if let [f] = old.as_slice()
            && let Some(m) = (0..rb.faces.len()).find(|m| !new.contains(m) && same_face(ra, *f, rb, *m))
        {
            let other = naming::face_names(b).get(m).cloned().unwrap_or_default();
            return Scope::Open(format!(
                "face `{name}` is at another place now, and face `{other}` is where it was: the names may have changed over"
            ));
        }
        self.settle(name, change)
    }

    /// What became of edge `name`, as [`Scopes::face`].
    pub fn edge(&mut self, before: BodyOf, after: BodyOf, name: &str) -> Scope {
        let Some(pair) = self.pair(before, after).filter(|_| !name.is_empty()) else { return Scope::NotFound };
        let key = (pair.0, pair.1, name.to_owned());
        if let Some(known) = self.edges.get(&key) {
            return known.clone();
        }
        let found = self.compare_edge(pair, name);
        self.edges.insert(key, found.clone());
        found
    }

    /// What became of corner `name`, as [`Scopes::face`].
    pub fn corner(&mut self, before: BodyOf, after: BodyOf, name: &str) -> Scope {
        let Some(pair) = self.pair(before, after).filter(|_| !name.is_empty()) else { return Scope::NotFound };
        let key = (pair.0, pair.1, name.to_owned());
        if let Some(known) = self.corners.get(&key) {
            return known.clone();
        }
        let found = self.compare_corner(pair, name);
        self.corners.insert(key, found.clone());
        found
    }

    fn compare_corner(&mut self, pair: Pair, name: &str) -> Scope {
        let (Some((_, p)), Some((_, q))) = (self.corner_named(0, pair.0, name), self.corner_named(1, pair.1, name)) else {
            return if self.measured > MAX_MEASURED { Scope::Open(NOT_MEASURED.into()) } else { Scope::NotFound };
        };
        if within(p, q, SAME_POINT) {
            return Scope::Same;
        }
        if !self.room() {
            return Scope::Open(NOT_MEASURED.into());
        }
        let names = self.names_of_corners(1, pair.1);
        let there = |i: &usize| self.body(1, pair.1).and_then(|b| b.body.vertex_point(*i)).is_some_and(|at| within(p, at, SAME_POINT));
        if let Some(other) = (0..names.len()).find(there).and_then(|i| names.get(i)) {
            return Scope::Open(format!(
                "corner `{name}` is at another place now, and corner `{other}` is where it was: the names may have changed over"
            ));
        }
        self.settle(name, ScopeChange { why: format!("corner `{name}` is at another place now"), ..ScopeChange::default() })
    }

    /// Whether what name `new` finds in the open design lies exactly where what name `old` found lay
    /// in the saved one. `kind` is a reference's: only faces, edges and corners are told.
    pub fn same_place(&mut self, kind: &'static str, (before, old): (BodyOf, &str), (after, new): (BodyOf, &str)) -> Place {
        let Some(pair) = self.pair(before, after) else {
            return Place::Unknown("its body isn't found, or is a mesh, in one of the two designs".into());
        };
        let key = (pair, kind, old.to_owned(), new.to_owned());
        if let Some(known) = self.places.get(&key) {
            return known.clone();
        }
        let found = self.compare_places(pair, kind, old, new);
        self.places.insert(key, found.clone());
        found
    }

    fn compare_places(&mut self, pair: Pair, kind: &str, old: &str, new: &str) -> Place {
        let unknown = |why: &str| Place::Unknown(why.to_owned());
        let not_one = "its name doesn't find one thing in each of the two designs";
        // A later change can cut and rename a face or edge: the old name still leads to what is left.
        let renamed = "its old name leads to the same one in the open design, which changed too";
        let [before, after] = self.states.clone();
        let (Some(a), Some(b)) = (before.bodies.get(pair.0), after.bodies.get(pair.1)) else { return unknown(not_one) };
        let (Ok(ra), Ok(rb)) = (a.body.try_record(), b.body.try_record()) else { return unknown(NOT_READ) };
        match kind {
            "face" => {
                let (was, is) = (annotated_faces(a, old), annotated_faces(b, new));
                let ([f], [g]) = (was.as_slice(), is.as_slice()) else { return unknown(not_one) };
                if same_face(ra, *f, rb, *g) && sides(ra, *f) == sides(rb, *g) {
                    return Place::Same;
                }
                if !self.room() {
                    return unknown(NOT_MEASURED);
                }
                match measure_faces(a, &[*f], b, &[*g]) {
                    Scope::Same => Place::Same,
                    Scope::Changed(_) if annotated_faces(b, old).contains(g) => unknown(renamed),
                    Scope::Changed(_) => Place::Other,
                    Scope::Open(why) => Place::Unknown(why),
                    Scope::NotFound => unknown(not_one),
                }
            }
            "edge" => {
                let (Some(e), Some(f)) = (self.edge_named(0, pair.0, old), self.edge_named(1, pair.1, new)) else {
                    return unknown(if self.measured > MAX_MEASURED { NOT_MEASURED } else { not_one });
                };
                match read_alike(ra, e, rb, f) {
                    Some(true) => return Place::Same,
                    None if !self.room() => return unknown(NOT_MEASURED),
                    _ => {}
                }
                match one_edge(a, e, b, f) {
                    Some(true) => Place::Same,
                    Some(false) => match self.edge_named(1, pair.1, old) {
                        Some(same) if same == f => unknown(renamed),
                        None if self.measured > MAX_MEASURED => unknown(NOT_MEASURED),
                        _ => Place::Other,
                    },
                    None => unknown("the edge is built another way now: it isn't proven to be the same"),
                }
            }
            "vertex" => {
                let (Some((_, p)), Some((corner, q))) = (self.corner_named(0, pair.0, old), self.corner_named(1, pair.1, new)) else {
                    return unknown(if self.measured > MAX_MEASURED { NOT_MEASURED } else { not_one });
                };
                if within(p, q, SAME_POINT) {
                    return Place::Same;
                }
                match self.corner_named(1, pair.1, old) {
                    Some((same, _)) if same == corner => unknown(renamed),
                    None if self.measured > MAX_MEASURED => unknown(NOT_MEASURED),
                    _ => Place::Other,
                }
            }
            _ => unknown("only faces, edges and corners are looked for by their place"),
        }
    }

    /// Whether the open design still has the placement `path` leads to.
    pub fn is_placed(&self, path: &[u64]) -> bool {
        self.after.doc.stored_path_placement(path).is_some()
    }

    /// The names of a body's edges, read once.
    fn names_of_edges(&mut self, side: usize, index: usize) -> Arc<Vec<String>> {
        if let Some(known) = self.edge_names.get(&(side, index)) {
            return known.clone();
        }
        let names = Arc::new(self.body(side, index).map(naming::edge_names).unwrap_or_default());
        self.edge_names.insert((side, index), names.clone());
        names
    }

    /// The names of a body's corners, read once.
    fn names_of_corners(&mut self, side: usize, index: usize) -> Arc<Vec<String>> {
        if let Some(known) = self.corner_names.get(&(side, index)) {
            return known.clone();
        }
        let names = Arc::new(self.body(side, index).map(naming::vertex_names).unwrap_or_default());
        self.corner_names.insert((side, index), names.clone());
        names
    }

    /// The corner `name` finds on a body, and where it is: the one with that name, else the one it
    /// leads to when it is spelled as an older build wrote it, or after a later change cut and renamed
    /// a face ([`naming::locate_vertex`]). Only the second is looked up a limited number of times. The
    /// saved point isn't given to it: a corner guessed from that isn't proven to be the same.
    fn corner_named(&mut self, side: usize, index: usize, name: &str) -> Option<(usize, Vec3)> {
        let names = self.names_of_corners(side, index);
        if let Some(corner) = one_named(&names, name) {
            return Some((corner, self.body(side, index)?.body.vertex_point(corner)?));
        }
        if names.iter().any(|n| n == name) || !self.room() {
            return None;
        }
        let nowhere = Vec3::new(f64::NAN, f64::NAN, f64::NAN);
        let hit = naming::locate_vertex(self.body(side, index)?, name, nowhere).ok()?;
        Some((hit.vertex, hit.point))
    }

    /// The edge `name` finds on a body: the one with that name, else the one its faces lead to
    /// after a later change cut and renamed them. Only the second is looked up a limited number of
    /// times.
    fn edge_named(&mut self, side: usize, index: usize, name: &str) -> Option<usize> {
        let names = self.names_of_edges(side, index);
        if let Some(edge) = one_named(&names, name) {
            return Some(edge);
        }
        if names.iter().any(|n| n == name) || !self.room() {
            return None;
        }
        self.body(side, index).and_then(|b| annotated_edge(b, name))
    }

    fn compare_edge(&mut self, pair: Pair, name: &str) -> Scope {
        let one_body = self.same_body(pair);
        let (Some(e), Some(f)) = (self.edge_named(0, pair.0, name), self.edge_named(1, pair.1, name)) else {
            return if self.measured > MAX_MEASURED { Scope::Open(NOT_MEASURED.into()) } else { Scope::NotFound };
        };
        if one_body && e == f {
            return Scope::Same;
        }
        let [before, after] = self.states.clone();
        let (Some(a), Some(b)) = (before.bodies.get(pair.0), after.bodies.get(pair.1)) else { return Scope::NotFound };
        let (Ok(ra), Ok(rb)) = (a.body.try_record(), b.body.try_record()) else {
            return Scope::Open(NOT_READ.into());
        };
        if read_alike(ra, e, rb, f) == Some(true) {
            return Scope::Same;
        }
        if !self.room() {
            return Scope::Open(NOT_MEASURED.into());
        }
        let one = one_edge(a, e, b, f);
        if one == Some(true) {
            return Scope::Same;
        }
        if let Some(m) = (0..rb.edges.len()).find(|m| *m != f && read_alike(ra, e, rb, *m) == Some(true)) {
            let other = self.names_of_edges(1, pair.1).get(m).cloned().unwrap_or_default();
            return Scope::Open(format!(
                "edge `{name}` is at another place now, and edge `{other}` is where it was: the names may have changed over"
            ));
        }
        if one.is_none() {
            return Scope::Open(format!("edge `{name}` is built another way now: it isn't proven to be the same"));
        }
        self.settle(name, ScopeChange { why: format!("edge `{name}` moved, or is longer or shorter now"), ..ScopeChange::default() })
    }

    /// `change`, of the face, edge or corner `name` finds in both versions, unless the name alone doesn't
    /// say that it is the same one: a number that only counts pieces, or a copy of a pattern
    /// whose copies are numbered another way now.
    fn settle(&self, name: &str, change: ScopeChange) -> Scope {
        let faces = match EdgeName::parse(name) {
            Ok(edge) if edge.tie.is_some() => {
                return Scope::Open(format!("{}; its name tells it from its neighbours only by a number, which may have moved on", change.why));
            }
            Ok(edge) => edge.faces,
            Err(_) => return Scope::Open(format!("{}; its name can't be read", change.why)),
        };
        if faces.iter().any(numbered) {
            return Scope::Open(format!("{}; its name tells it from its neighbours only by a number, which may have moved on", change.why));
        }
        match faces.iter().find_map(|f| self.renumbered(f)) {
            Some(why) => Scope::Open(format!("{}; {why}", change.why)),
            None => Scope::Changed(change),
        }
    }

    /// Why face `name`, a copy, may be another copy now: its pattern runs in two directions and has
    /// another number of columns, and its copies are numbered through, row by row.
    fn renumbered(&self, name: &FaceName) -> Option<String> {
        name.suffixes.iter().find_map(|s| {
            let Suffix::Copy { feature, .. } = s else { return None };
            let columns = |s: &Session| {
                let f = s.doc.feature(feature.0)?;
                let FeatureKind::Pattern { pattern: pattern @ PatternKind::Rectangular { .. }, .. } = &f.kind else { return None };
                Some((f.name.clone(), pattern.rectangular_columns(&s.doc.evaluation_values()).ok()))
            };
            let ((label, old), (_, new)) = (columns(self.before)?, columns(self.after)?);
            (old != new || old.is_none())
                .then(|| format!("it is a copy of pattern `{label}`, whose second quantity changed, and with it the numbers of its copies"))
        })
    }
}

/// Where `name` is in `names`, when it is there once.
fn one_named(names: &[String], name: &str) -> Option<usize> {
    let mut found = names.iter().enumerate().filter(|(_, n)| *n == name).map(|(i, _)| i);
    found.next().filter(|_| found.next().is_none())
}

/// Whether only a number tells the face from another piece of the same face.
fn numbered(name: &FaceName) -> bool {
    name.suffixes.iter().any(|s| match s {
        Suffix::Numbered(_) => true,
        Suffix::Piece(q) => q.tie.is_some(),
        Suffix::Copy { .. } => false,
    })
}

/// Faces `old` of `a` against faces `new` of `b`, which one name finds.
fn measure_faces(a: &ModelBody, old: &[usize], b: &ModelBody, new: &[usize]) -> Scope {
    let areas = |body: &ModelBody, faces: &[usize]| -> Option<f64> {
        let mut sum = 0.0;
        for f in faces {
            sum += body.body.face_area(*f).ok().flatten()?;
        }
        Some(sum)
    };
    let (before, after) = (areas(a, old), areas(b, new));
    let change = |lost: Option<f64>, added: Option<f64>, why: String| Scope::Changed(ScopeChange { before, after, lost, added, why });
    let pieces = if new.len() > 1 { format!(", in {} pieces", new.len()) } else { String::new() };
    let size = a.body.size().max(b.body.size());
    let tol = (size * 1e-6).max(1e-6);
    let flat = |body: &ModelBody, faces: &[usize]| faces.iter().map(|f| body.body.planar_face(*f)).collect::<Option<Vec<Plane>>>();
    if let (Some(from), Some(to)) = (flat(a, old), flat(b, new))
        && let Some(plane) = from.first()
    {
        if !from.iter().chain(&to).all(|p| solidcraft_kernel::planar::same_plane(plane, p)) {
            return change(None, None, format!("the face lies on another plane now{pieces}"));
        }
        let regions = |body: &ModelBody, faces: &[usize]| -> Result<(Vec<Region2>, Vec<Vec3>), String> {
            let on = solidcraft_kernel::planar_faces_on(&body.body, plane, tol).map_err(|e| e.to_string())?;
            let of: Vec<_> = on.into_iter().filter(|f| faces.contains(&f.face)).collect();
            if of.len() != faces.len() {
                return Err("its outline isn't read on its plane".into());
            }
            let outward = of.iter().map(|f| f.outward).collect();
            Ok((of.into_iter().flat_map(|f| f.regions).collect(), outward))
        };
        let cut = |x: &[Region2], y: &[Region2]| {
            solidcraft_kernel::planar_regions_boolean(x, y, BoolOp::Cut, tol)
                .map(|left| left.iter().map(|r| r.area()).sum::<f64>())
                .map_err(|e| e.to_string())
        };
        return match regions(a, old).and_then(|x| Ok((x, regions(b, new)?))) {
            Ok(((x, facing), (y, facing_now))) => {
                let first = facing.first().copied();
                if first.is_some_and(|n| {
                    facing.iter().chain(&facing_now).any(|m| !solidcraft_kernel::directions_aligned(n.into(), (*m).into(), 0.0, false))
                }) {
                    return change(None, None, "the face looks the other way now".into());
                }
                match (cut(&x, &y), cut(&y, &x)) {
                    (Ok(lost), Ok(added)) => {
                        let least = before.unwrap_or(0.0).max(after.unwrap_or(0.0)) * 1e-9 + SAME_AREA;
                        if lost <= least && added <= least && old.len() == new.len() {
                            return Scope::Same;
                        }
                        let (lost, added) = (if lost <= least { 0.0 } else { lost }, if added <= least { 0.0 } else { added });
                        change(Some(lost), Some(added), format!("the face covers another area now{pieces}"))
                    }
                    (Err(e), _) | (_, Err(e)) => Scope::Open(format!("the old and the new face could not be taken from each other: {e}")),
                }
            }
            Err(e) => Scope::Open(format!("the face could not be compared: {e}")),
        };
    }
    let (Some(x), Some(y)) = (before, after) else { return Scope::Open("the face could not be measured".into()) };
    if !ExpectedMeasure::Value(x).admits(y, SAME_AREA, MEASURE_ACCURACY) {
        return change(
            None,
            None,
            format!("the curved face has another area now{pieces}: on a curved face the lost and the added part aren't told apart"),
        );
    }
    if new.len() != old.len() {
        return change(None, None, format!("the curved face has the same area{pieces}"));
    }
    let ([f], [g]) = (old, new) else { return Scope::Open("the face was in pieces already, and its pieces aren't told apart".into()) };
    let one_surface = match (solidcraft_kernel::face_surface(&a.body, *f), solidcraft_kernel::face_surface(&b.body, *g), a.body.exact_bounds()) {
        (Some(s), Some(t), Ok(region)) => solidcraft_kernel::axes::same_surface(&s, &t, tol, &region),
        _ => false,
    };
    let centres = (a.body.face_centroid(*f).ok().flatten(), b.body.face_centroid(*g).ok().flatten());
    if let (Some((_, c)), Some((_, d))) = centres
        && !within(c, d, size * SAME_AREA + SAME_POINT)
    {
        return change(None, None, "the curved face is at another place now, with the same area".into());
    }
    if one_surface && centres.0.is_some() && centres.1.is_some() && same_outline(a, *f, b, *g) {
        return match same_side(a, *f, b, *g) {
            Some(true) => Scope::Same,
            Some(false) => change(None, None, "the face looks the other way now".into()),
            None => Scope::Open("the curved face lies where it did, but which way it looks isn't known".into()),
        };
    }
    Scope::Open("the curved face has the same area and centre, but its outline is built another way: it isn't proven to be the same".into())
}

/// Face `f` of `a` and face `g` of `b`, on one surface, have the same edges round them. An edge the
/// face meets itself along, such as a cylinder's seam, bounds nothing and may lie elsewhere.
fn same_outline(a: &ModelBody, f: usize, b: &ModelBody, g: usize) -> bool {
    let rim = |body: &ModelBody, face: usize| -> Option<Vec<usize>> {
        let edges: Vec<usize> = outline(body.body.try_record().ok()?, face)?.into_iter().map(|(e, _)| e).collect();
        Some(edges.iter().copied().filter(|e| edges.iter().filter(|o| *o == e).count() == 1).collect())
    };
    match (rim(a, f), rim(b, g)) {
        (Some(x), Some(y)) => x.len() == y.len() && x.iter().all(|e| y.iter().any(|o| one_edge(a, *e, b, *o) == Some(true))),
        _ => false,
    }
}

/// Whether face `f` of `a` and face `g` of `b`, which lie in one place, look the same way: out of
/// the material, or to a surface body's front. `None` when no corner tells.
fn same_side(a: &ModelBody, f: usize, b: &ModelBody, g: usize) -> Option<bool> {
    let (ra, rb) = (a.body.try_record().ok()?, b.body.try_record().ok()?);
    if same_face(ra, f, rb, g) {
        return Some(sides(ra, f) == sides(rb, g));
    }
    let corners = outline(ra, f)?.into_iter().filter_map(|(e, _)| ends(ra, ra.edges.get(e)?)).flatten();
    corners.take(MAX_CORNERS).find_map(|at| {
        let outward = |body: &ModelBody, face: usize| body.body.face_normal_at(face, at).ok().flatten();
        Some(solidcraft_kernel::directions_aligned(outward(a, f)?.into(), outward(b, g)?.into(), 0.0, false))
    })
}

/// Which way face `face` looks from its surface, in each shell that has it.
fn sides(record: &Brep, face: usize) -> Vec<bool> {
    let mut out: Vec<bool> = Vec::new();
    for shell in &record.shells {
        if let Shell::Faces { faces, .. } = shell {
            out.extend(faces.iter().filter(|o| usize::try_from(o.face) == Ok(face)).map(|o| o.forward));
        }
    }
    out.sort_unstable();
    out
}

/// The edges round face `face`, each with the way its loop runs along it.
fn outline(record: &Brep, face: usize) -> Option<Vec<(usize, bool)>> {
    let mut out = Vec::new();
    for l in &record.faces.get(face)?.loops {
        if let Loop::Edges { edges } = l {
            for used in edges {
                out.push((usize::try_from(used.edge).ok()?, used.forward));
            }
        }
    }
    Some(out)
}

/// The two ends of an edge: one point twice for a closed one.
fn ends(record: &Brep, edge: &Edge) -> Option<[Vec3; 2]> {
    let point = |v: u32| record.vertices.get(usize::try_from(v).ok()?).map(|v| Vec3::from(v.point));
    Some([point(edge.vertices[0])?, point(edge.vertices[1])?])
}

/// Face `f` of `a` and face `g` of `b` have the same surface and the same edges round them, number
/// for number, whichever way each looks ([`sides`]).
fn same_face(a: &Brep, f: usize, b: &Brep, g: usize) -> bool {
    let (Some(x), Some(y)) = (a.faces.get(f), b.faces.get(g)) else { return false };
    if x.surface != y.surface || x.nurbs != y.nurbs || x.loops.len() != y.loops.len() {
        return false;
    }
    let (Some(p), Some(q)) = (outline(a, f), outline(b, g)) else { return false };
    p.len() == q.len() && p.iter().all(|(e, forward)| q.iter().any(|(o, way)| forward == way && identical(a, *e, b, *o)))
}

/// Edge `e` of `a` and edge `f` of `b` are the same curve between the same ends, number for number.
fn identical(a: &Brep, e: usize, b: &Brep, f: usize) -> bool {
    let (Some(x), Some(y)) = (a.edges.get(e), b.edges.get(f)) else { return false };
    x.curve == y.curve && x.nurbs == y.nurbs && x.interval == y.interval && ends(a, x).is_some_and(|p| ends(b, y) == Some(p))
}

/// Whether edge `e` of `a` and edge `f` of `b` are one, as far as their records tell: the same
/// numbers, two lines with the same ends, or two whole circles that are one. `None` where the
/// curves have to be asked.
fn read_alike(a: &Brep, e: usize, b: &Brep, f: usize) -> Option<bool> {
    if identical(a, e, b, f) {
        return Some(true);
    }
    let (x, y) = (a.edges.get(e)?, b.edges.get(f)?);
    let (closed, closed_now) = (x.vertices[0] == x.vertices[1], y.vertices[0] == y.vertices[1]);
    let ends_meet = same_ends(ends(a, x)?, ends(b, y)?, SAME_POINT);
    match (&x.curve, &y.curve) {
        (Curve::Line { .. }, Curve::Line { .. }) => Some(ends_meet),
        (Curve::Circle { frame: s, radius: r }, Curve::Circle { frame: t, radius: u }) if !one_circle((s, *r), (t, *u)) => Some(false),
        (Curve::Circle { .. }, Curve::Circle { .. }) if closed && closed_now => Some(true),
        _ if closed != closed_now || (!closed && !ends_meet) => Some(false),
        _ => None,
    }
}

fn one_circle((s, r): (&Frame, f64), (t, u): (&Frame, f64)) -> bool {
    let circle = |f: &Frame, radius: f64| (f.origin, frame_normal(f.x_axis, f.y_axis), radius);
    let plane = |f: &Frame| Plane { origin: f.origin.into(), x: f.x_axis.into(), y: f.y_axis.into() };
    circles_coincide(circle(s, r), circle(t, u), SAME_POINT) && solidcraft_kernel::planar::same_plane(&plane(s), &plane(t))
}

/// Whether edge `e` of `a` and edge `f` of `b` are one. Where [`read_alike`] doesn't tell, each
/// one's ends and middle are looked for on the other: one that is off it proves two edges, and on
/// one circle all of them prove one. `None` when it stays unknown.
fn one_edge(a: &ModelBody, e: usize, b: &ModelBody, f: usize) -> Option<bool> {
    let (ra, rb) = (a.body.try_record().ok()?, b.body.try_record().ok()?);
    if let Some(told) = read_alike(ra, e, rb, f) {
        return Some(told);
    }
    let (x, y) = (ra.edges.get(e)?, rb.edges.get(f)?);
    let tol = x.tolerance + y.tolerance + SAME_POINT;
    let mut all_on = true;
    for (from, edge, record, one, to, other) in [(a, e, ra, x, b, f), (b, f, rb, y, a, e)] {
        let middle = solidcraft_kernel::edge_middle(&from.body, edge).ok().flatten();
        for at in ends(record, one)?.into_iter().map(Some).chain([middle]) {
            match at.and_then(|at| solidcraft_kernel::edge_distance(&to.body, other, at).ok().flatten()) {
                Some(off) if off > tol => return Some(false),
                Some(_) => {}
                None => all_on = false,
            }
        }
    }
    (all_on && matches!((&x.curve, &y.curve), (Curve::Circle { .. }, Curve::Circle { .. }))).then_some(true)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// Two faces that aren't measured any more are neither one place nor two: the top and the bottom
    /// of a cube are two while there is room to measure, and unknown after that.
    #[test]
    fn a_place_that_is_not_measured_is_unknown() {
        let mut cube = Session::default();
        cube.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "body_name": "Cube"})).unwrap();
        let on = |name| (("Cube", None), name);
        let (top, bottom) = (on("F1:+z"), on("F1:-z"));
        assert_eq!(Scopes::new(&cube, &cube).same_place("face", top, bottom), Place::Other);
        let mut full = Scopes::new(&cube, &cube);
        full.measured = MAX_MEASURED;
        assert_eq!(full.same_place("face", top, bottom), Place::Unknown(NOT_MEASURED.into()));
        // What needs no measuring is told all the same, and what isn't found is unknown.
        assert_eq!(full.same_place("face", top, top), Place::Same);
        for lost in [on("F9:+z"), (("Ball", None), "F1:+z")] {
            assert!(matches!(full.same_place("face", top, lost), Place::Unknown(_)), "{lost:?}");
        }
    }
}
