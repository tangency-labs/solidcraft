//! What became of the faces and edges a requirement is on, between two versions of a design:
//! `annotation.compare`'s question to the exact model. A face with the very same surface and
//! outline is the same. Flat faces on one plane are taken from each other as regions, so what was
//! lost and what was added is known; a curved face is measured. The kernel does the geometry
//! ([`solidcraft_kernel::planar_regions_boolean`], [`solidcraft_kernel::axes::same_surface`]); a
//! face it can't tell stays open, never the same.

use std::collections::HashMap;
use std::sync::Arc;

use cad_values::Region2;
use solidcraft_doc::annotations::{annotated_edge, annotated_faces};
use solidcraft_doc::persistent_name::{EdgeName, FaceName, Suffix};
use solidcraft_doc::{FeatureKind, ModelBody, ModelState, PatternKind, naming};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::BoolOp;
use solidcraft_kernel::api::record::brep::{Brep, Curve, Edge, Face, Loop};
use solidcraft_kernel::api::record::{Plane, Vec3};

use crate::Session;

/// The most face and edge pairs that differ and are measured: past it, the others stay open.
const MAX_MEASURED: usize = 2_000;
/// The part of a face's area below which two measured areas are one.
const SAME_AREA: f64 = 1e-6;
/// How near two points must be to be one, in mm: a nanometre.
const SAME_POINT: f64 = 1e-6;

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
    edge_names: HashMap<(usize, usize), Arc<Vec<String>>>,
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
            edge_names: HashMap::new(),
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
        let Some(pair) = self.pair(before, after) else { return Scope::NotFound };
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
            return Scope::Open("this build can't read its exact geometry".into());
        };
        if let ([f], [g]) = (old.as_slice(), new.as_slice())
            && same_face(ra, *f, rb, *g)
        {
            return Scope::Same;
        }
        if !self.room() {
            return not_measured();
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
        let Some(pair) = self.pair(before, after) else { return Scope::NotFound };
        let key = (pair.0, pair.1, name.to_owned());
        if let Some(known) = self.edges.get(&key) {
            return known.clone();
        }
        let found = self.compare_edge(pair, name);
        self.edges.insert(key, found.clone());
        found
    }

    /// Whether the faces, or edges, two names find lie exactly on each other: one thing made in two
    /// ways. `kind` is `face` or `edge`.
    pub fn same_place(&mut self, kind: &str, (before, old): (BodyOf, &str), (after, new): (BodyOf, &str)) -> bool {
        let Some(pair) = self.pair(before, after) else { return false };
        let [before, after] = self.states.clone();
        let (Some(a), Some(b)) = (before.bodies.get(pair.0), after.bodies.get(pair.1)) else { return false };
        let (Ok(ra), Ok(rb)) = (a.body.try_record(), b.body.try_record()) else { return false };
        if kind == "edge" {
            return self.edge_named(0, pair.0, old).zip(self.edge_named(1, pair.1, new)).is_some_and(|(e, f)| same_edge(ra, e, rb, f));
        }
        match (annotated_faces(a, old).as_slice(), annotated_faces(b, new).as_slice()) {
            ([f], [g]) if kind == "face" => same_face(ra, *f, rb, *g) || (self.room() && measure_faces(a, &[*f], b, &[*g]) == Scope::Same),
            _ => false,
        }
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
            return if self.measured > MAX_MEASURED { not_measured() } else { Scope::NotFound };
        };
        if one_body && e == f {
            return Scope::Same;
        }
        let [before, after] = self.states.clone();
        let (Some(a), Some(b)) = (before.bodies.get(pair.0), after.bodies.get(pair.1)) else { return Scope::NotFound };
        let (Ok(ra), Ok(rb)) = (a.body.try_record(), b.body.try_record()) else {
            return Scope::Open("this build can't read its exact geometry".into());
        };
        if same_edge(ra, e, rb, f) {
            return Scope::Same;
        }
        if !self.room() {
            return not_measured();
        }
        if let Some(m) = (0..rb.edges.len()).find(|m| *m != f && same_edge(ra, e, rb, *m)) {
            let other = self.names_of_edges(1, pair.1).get(m).cloned().unwrap_or_default();
            return Scope::Open(format!(
                "edge `{name}` is at another place now, and edge `{other}` is where it was: the names may have changed over"
            ));
        }
        self.settle(name, ScopeChange { why: format!("edge `{name}` moved, or is longer or shorter now"), ..ScopeChange::default() })
    }

    /// `change`, of the face or edge `name` finds in both versions, unless the name alone doesn't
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

fn not_measured() -> Scope {
    Scope::Open(format!("more than {MAX_MEASURED} faces and edges differ, and this one was not measured"))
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
    if (x - y).abs() > x.max(y) * SAME_AREA + SAME_AREA {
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
        && c.dist(d) > size * SAME_AREA + SAME_POINT
    {
        return change(None, None, "the curved face is at another place now, with the same area".into());
    }
    if one_surface && centres.0.is_some() && same_outline(a, *f, b, *g) {
        return Scope::Same;
    }
    Scope::Open("the curved face has the same area and centre, but its outline is built another way: it isn't proven to be the same".into())
}

/// The outlines of face `f` of `a` and face `g` of `b` have the same corners and as many edges, for
/// two faces known to be on one surface with one area and one centre.
fn same_outline(a: &ModelBody, f: usize, b: &ModelBody, g: usize) -> bool {
    let corners = |body: &ModelBody, face: usize| -> Option<Vec<[[f64; 3]; 2]>> {
        let record = body.body.try_record().ok()?;
        outline(record, record.faces.get(face)?)?.into_iter().map(|(e, _)| ends(record, e)).collect()
    };
    match (corners(a, f), corners(b, g)) {
        (Some(x), Some(y)) => x.len() == y.len() && x.iter().all(|e| y.iter().any(|o| same_ends(e, o))),
        _ => false,
    }
}

/// The edges round face `face`, each with the way its loop runs along it.
fn outline<'r>(record: &'r Brep, face: &Face) -> Option<Vec<(&'r Edge, bool)>> {
    let mut out = Vec::new();
    for l in &face.loops {
        match l {
            Loop::Edges { edges } => {
                for used in edges {
                    out.push((record.edges.get(usize::try_from(used.edge).ok()?)?, used.forward));
                }
            }
            Loop::Vertex { .. } => {}
        }
    }
    Some(out)
}

fn ends(record: &Brep, edge: &Edge) -> Option<[[f64; 3]; 2]> {
    let point = |v: u32| record.vertices.get(usize::try_from(v).ok()?).map(|v| v.point);
    Some([point(edge.vertices[0])?, point(edge.vertices[1])?])
}

fn near(p: &[f64; 3], q: &[f64; 3]) -> bool {
    p.iter().zip(q).all(|(a, b)| (a - b).abs() <= SAME_POINT)
}

fn same_ends(a: &[[f64; 3]; 2], b: &[[f64; 3]; 2]) -> bool {
    let ([p, q], [r, s]) = (a, b);
    (near(p, r) && near(q, s)) || (near(p, s) && near(q, r))
}

/// Face `f` of `a` and face `g` of `b` are one: the same surface, and the same edges round them,
/// number for number.
fn same_face(a: &Brep, f: usize, b: &Brep, g: usize) -> bool {
    let (Some(x), Some(y)) = (a.faces.get(f), b.faces.get(g)) else { return false };
    if x.surface != y.surface || x.nurbs != y.nurbs || x.loops.len() != y.loops.len() {
        return false;
    }
    let (Some(p), Some(q)) = (outline(a, x), outline(b, y)) else { return false };
    p.len() == q.len()
        && p.iter().all(|(e, forward)| {
            q.iter().any(|(o, way)| {
                forward == way && e.curve == o.curve && e.interval == o.interval && ends(a, e).is_some_and(|u| ends(b, o).is_some_and(|v| u == v))
            })
        })
}

/// Edge `e` of `a` and edge `f` of `b` are one: the same curve between the same ends, a line with the
/// same two ends, or a whole circle with the same centre and radius in the same plane.
fn same_edge(a: &Brep, e: usize, b: &Brep, f: usize) -> bool {
    let (Some(x), Some(y)) = (a.edges.get(e), b.edges.get(f)) else { return false };
    let (Some(p), Some(q)) = (ends(a, x), ends(b, y)) else { return false };
    if x.curve == y.curve && x.interval == y.interval && p == q {
        return true;
    }
    match (&x.curve, &y.curve) {
        (Curve::Line { .. }, Curve::Line { .. }) => same_ends(&p, &q),
        (Curve::Circle { frame: s, radius: r }, Curve::Circle { frame: t, radius: u }) => {
            let plane = |f: &solidcraft_kernel::api::record::brep::Frame| Plane { origin: f.origin.into(), x: f.x_axis.into(), y: f.y_axis.into() };
            x.vertices[0] == x.vertices[1]
                && y.vertices[0] == y.vertices[1]
                && (r - u).abs() <= SAME_POINT
                && near(&s.origin, &t.origin)
                && solidcraft_kernel::planar::same_plane(&plane(s), &plane(t))
        }
        _ => false,
    }
}
