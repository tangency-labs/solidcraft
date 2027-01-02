//! What changed between two saved designs, in 3D: which bodies were added, removed or changed,
//! and which pieces of each changed body's surface moved.
//!
//! Each design is read from its bytes (never opened for editing) and evaluated here, so a big
//! design, one saved by another release or one in an older format compares too.
//! Bodies are matched by name, then leftovers by a similarity score (volume, area, centre and box,
//! measured on the exact faces). For a matched pair each side's display triangles, the pieces it
//! is drawn with, are measured at their corners, edge midpoints and centre, each moved onto its
//! own body's exact face first, against the other side's exact faces: within the tolerance unchanged, beyond it changed (a pair with the very
//! same B-rep is unchanged without measuring). Triangles that straddle
//! the two are split into four, down to about twice the tolerance (or [`FINEST`]), so a thin change such as a
//! chamfer along one edge is highlighted tightly instead of painting a whole flat face. A mesh
//! body has no exact faces, so its triangles are its surface. No Booleans: two versions of one
//! part share almost every surface, the case Booleans handle worst.
//! This compares shapes. A feature-by-feature compare of the two timelines (#7683) answers a
//! different question about the same pair of designs: what was edited, not what the part became.

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use cad_values::Vec3;
use serde::{Deserialize, Serialize};
use solidcraft_doc::{MeshData, ModelBody, ModelState};
use solidcraft_geom::compare::TriangleTree;
use solidcraft_geom::prelude::*;
use solidcraft_geom::{Aabb3, Mesh};
use solidcraft_kernel::FaceSurface;
use solidcraft_kernel::api::topology::TopoLoop;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    Unchanged,
    Added,
    Removed,
    Changed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    A,
    B,
}

/// One coloured piece of one body on one side: all its triangles share `change`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Piece {
    pub side: Side,
    pub body: String,
    pub change: Change,
    pub mesh: MeshData,
}

/// One row of the summary under the views.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BodyChange {
    /// The body's name; `"old → new"` for a body matched across a rename.
    pub body: String,
    pub change: Change,
    pub volume_a: Option<f64>,
    pub volume_b: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VersionCompare {
    pub pieces: Vec<Piece>,
    /// Changed ones first (Added, Removed, Changed), then Unchanged; by name within.
    pub bodies: Vec<BodyChange>,
    /// The tolerance actually used (mm).
    pub tolerance: f64,
    /// A cap was hit: the result is coarser (no subdivision) or bodies were left out.
    pub limited: bool,
    /// What the caller should know about the inputs, such as features that didn't rebuild.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// Input triangles per side, at most; bodies past it are left out.
const MAX_INPUT: usize = 2_000_000;
/// Above this many input triangles on a side, its triangles are classified whole.
const MAX_SUBDIVIDE_INPUT: usize = 1_000_000;
/// Output triangles per side, at most: splitting stops when they run out.
const MAX_OUTPUT: usize = 2_000_000;
/// Times a triangle is split into four, at most.
const MAX_DEPTH: u8 = 8;
/// The finest a change's outline is followed, as a share of the body's box diagonal: twice the
/// default tolerance's. A smaller tolerance finds smaller changes, but draws them no tighter.
const FINEST: f64 = 0.002;
/// Unmatched A × unmatched B pairs scored for similarity, at most.
const MAX_PAIRS: usize = 1_000_000;
/// The similarity a renamed pair needs to count as the same body.
const SIMILAR: f64 = 0.5;
/// Triangles measured together, between two checks for a stop.
const ASK_EVERY: usize = 1024;
/// What a comparison stopped part way says.
const STOPPED: &str = "the comparison was stopped";

type Tri = [Vec3; 3];

/// A face of a group: its B-rep's place in the group, then the face's in the B-rep.
type FaceOf = (usize, usize);
/// A triangle and the face it is drawn for.
type Facet = (Tri, FaceOf);

/// One body of one version: its exact faces, which the other version is measured against, and
/// the triangles it is drawn with, which become the coloured pieces.
struct Body<'a> {
    name: String,
    models: Vec<&'a ModelBody>,
    tris: Vec<Facet>,
    /// Measured on the exact faces.
    volume: f64,
    area: f64,
    centroid: Vec3,
    bbox: Aabb3,
}

/// The triangles `body`, B-rep `k` of its group, is drawn with, for the coloured pieces; nothing is
/// decided with them.
fn display_triangles(k: usize, body: &ModelBody) -> Vec<Facet> {
    let mesh = body.mesh();
    // A triangle with no face named (a mesh body's may have none) gets one no B-rep has.
    let faces = mesh.tri_face.iter().map(|f| *f as usize).chain(std::iter::repeat(usize::MAX));
    let corners = mesh.triangle_indices().iter().map(|t| mesh.tri(t));
    corners.zip(faces).filter_map(|(t, f)| Some((t?, (k, f)))).filter(|(t, _)| t.iter().all(|p| p.is_finite())).collect()
}

/// The triangles alone.
fn corners(facets: &[Facet]) -> Vec<Tri> {
    facets.iter().map(|(t, _)| *t).collect()
}

/// The error for a body the kernel has no volume or area for.
fn unmeasured(label: &str, name: &str, e: impl std::fmt::Display) -> String {
    format!("version {label}: body \"{name}\" can't be measured: {e}")
}

/// The bodies of one version, grouped by name, each measured on its exact faces. `label` names
/// the side in messages.
fn bodies<'a>(
    models: impl IntoIterator<Item = &'a ModelBody>,
    label: &str,
    limited: &mut bool,
    warnings: &mut Vec<String>,
) -> Result<Vec<Body<'a>>, String> {
    let mut groups: BTreeMap<&str, Vec<&ModelBody>> = BTreeMap::new();
    for m in models {
        groups.entry(m.name.as_str()).or_default().push(m);
    }
    let mut out = Vec::new();
    let mut used = 0usize;
    for (name, models) in groups {
        if crate::cmd::caller_cancelled() {
            return Err(STOPPED.into());
        }
        let tris: Vec<Facet> = models.iter().enumerate().flat_map(|(k, m)| display_triangles(k, m)).collect();
        if tris.is_empty() {
            warnings.push(format!("version {label}: body \"{name}\" has nothing to draw, so it is left out"));
            continue;
        }
        if used.saturating_add(tris.len()) > MAX_INPUT {
            *limited = true;
            continue;
        }
        used += tris.len();
        let (mut volume, mut area, mut weighted, mut bbox) = (0.0, 0.0, Vec3::ZERO, Aabb3::EMPTY);
        for m in &models {
            let at = solidcraft_kernel::measure_mass(&m.body).map_err(|e| unmeasured(label, name, e))?;
            volume += at.volume;
            area += at.area;
            weighted += at.centroid * at.area;
            bbox = bbox.union(&at.bbox);
        }
        let centroid = if area > 0.0 { weighted / area } else { bbox.center() };
        out.push(Body { name: name.to_string(), models, tris, volume, area, centroid, bbox });
    }
    Ok(out)
}

fn ratio(x: f64, y: f64) -> f64 {
    let (x, y) = (x.abs(), y.abs());
    let m = x.max(y);
    if m > 0.0 { x.min(y) / m } else { 1.0 }
}

/// How alike two bodies are, 0 to 1, from volume, area, box size and centroid.
fn similarity(a: &Body, b: &Body) -> f64 {
    let (da, db) = (a.bbox.diagonal(), b.bbox.diagonal());
    let size = da.max(db);
    let near = if size > 0.0 { (1.0_f64 - a.centroid.dist(b.centroid) / size).max(0.0) } else { 1.0 };
    let s = ratio(a.volume, b.volume) * ratio(a.area, b.area) * ratio(da, db) * near;
    if s.is_finite() { s } else { 0.0 }
}

fn longest_edge(t: &Tri) -> f64 {
    t[0].dist(t[1]).max(t[1].dist(t[2])).max(t[2].dist(t[0]))
}

/// One B-rep's exact faces, made ready for many points.
struct Faces<'a> {
    body: &'a solidcraft_kernel::Body,
    query: solidcraft_kernel::query::Query<'a>,
    /// Each face's surface, where it is a plane, cylinder, cone, sphere or torus, and whether the
    /// face is all of it (a whole ball or ring has no edge to tell its inside by).
    surfaces: Vec<Option<(FaceSurface, bool)>>,
    /// Each face's box, grown by the tolerance; `None` without boxes or a safe bound.
    boxes: Option<Vec<Aabb3>>,
}

/// A loop consisting of a single vertex (a pole) does not trim the surface.
fn comparison_surface(surface: FaceSurface, loops: &[TopoLoop]) -> Option<(FaceSurface, bool)> {
    let whole = !loops.iter().any(|l| matches!(l, TopoLoop::Edges(_)));
    (!whole || matches!(surface, FaceSurface::Sphere { .. } | FaceSurface::Torus { .. })).then_some((surface, whole))
}

/// A point can lie outside the box by a vertex's or edge's own tolerance and still
/// be on the face. Without any one of those bounds we cannot rule out a face by its box.
fn search_band(tolerance: f64, mut local: impl Iterator<Item = Option<f64>>) -> Option<f64> {
    local.try_fold(tolerance, |band, t| Some(band.max(t?)))
}

impl<'a> Faces<'a> {
    fn of(body: &'a solidcraft_kernel::Body, tol: f64) -> Faces<'a> {
        let query = solidcraft_kernel::query::Query::of(body);
        let surface = |f| comparison_surface(solidcraft_kernel::face_surface(body, f)?, &query.face_loops(f)?);
        let surfaces = (0..query.face_count()).map(surface).collect();
        let vertices = (0..body.vertex_count()).map(|v| body.vertex_tolerance(v));
        let edges = (0..body.edge_count()).map(|e| body.edge_tolerance(e));
        let band = search_band(query.tolerance(), vertices.chain(edges));
        let boxes = band.and_then(|band| body.face_boxes().map(|b| b.into_iter().map(|b| b.inflated(tol + band)).collect()));
        Faces { body, query, surfaces, boxes }
    }

    /// `p`'s nearest point on the whole surface face `f` lies on, where that has a closed form.
    fn foot(&self, f: usize, p: Vec3) -> Option<Vec3> {
        self.surfaces.get(f)?.as_ref()?.0.nearest(p)
    }

    /// Whether `p` lies within `accept` of face `f`, one with a [`Faces::foot`].
    fn holds(&self, f: usize, p: Vec3, accept: f64) -> bool {
        matches!(self.surfaces.get(f), Some(Some((_, true)))) || self.query.face_contains(f, p, accept)
    }

    /// `points`, drawn for face `f`, each moved to the nearest point of that face as it is trimmed.
    /// The kernel's own solve is slow, so it is asked only where the closed form's answer is off
    /// the face (beside a round rim) or there is none (a spline).
    fn on_face(&self, f: usize, mut points: Vec<Vec3>, tol: f64) -> Result<Vec<Vec3>, String> {
        let accept = self.query.tolerance().min(tol);
        let mut open = Vec::new();
        for p in &mut points {
            match self.foot(f, *p).filter(|q| self.holds(f, *q, accept)) {
                Some(q) => *p = q,
                None => open.push(p),
            }
        }
        let asked: Vec<[f64; 3]> = open.iter().map(|p| (**p).into()).collect();
        let found = if asked.is_empty() { Vec::new() } else { self.body.closest_to_points(&[f], &asked).map_err(|e| e.to_string())? };
        for (p, at) in open.into_iter().zip(found) {
            // A point the kernel finds no nearest for is measured where it is drawn.
            if let Some(at) = at {
                *p = Vec3::from(at.to);
            }
        }
        Ok(points)
    }

    /// Sets `near` for each of `points` that lies within `tol` of a face; the ones set already are
    /// not asked again.
    fn mark_near(&self, points: &[Vec3], tol: f64, near: &mut [bool]) -> Result<(), String> {
        // What the closed forms leave open: the points to ask the kernel's solve about, by face.
        let mut open: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (i, (p, near)) in points.iter().zip(near.iter_mut()).enumerate().filter(|(_, (_, near))| !**near) {
            let mut unsure = Vec::new();
            for f in 0..self.surfaces.len() {
                if self.boxes.as_ref().and_then(|b| b.get(f)).is_some_and(|b| !b.contains(*p)) {
                    continue;
                }
                match self.foot(f, *p) {
                    // Within the tolerance of the surface, and over the face or as near to its rim.
                    Some(q) => *near = q.dist(*p) <= tol && self.holds(f, *p, tol),
                    None => unsure.push(f),
                }
                if *near {
                    break;
                }
            }
            if !*near {
                unsure.into_iter().for_each(|f| open.entry(f).or_default().push(i));
            }
        }
        for (f, at) in open {
            let (at, asked): (Vec<usize>, Vec<[f64; 3]>) =
                at.into_iter().filter(|i| near.get(*i) == Some(&false)).filter_map(|i| Some((i, <[f64; 3]>::from(*points.get(i)?)))).unzip();
            if asked.is_empty() {
                continue;
            }
            let found = self.body.closest_to_points(&[f], &asked).map_err(|e| e.to_string())?;
            for (i, hit) in at.into_iter().zip(found) {
                if let Some(slot) = near.get_mut(i) {
                    *slot = hit.is_some_and(|c| c.distance <= tol);
                }
            }
        }
        Ok(())
    }
}

/// The surface the other version's triangles are measured against.
enum Surface<'a> {
    /// The faces of each B-rep of the group, and their box grown by the tolerance.
    Exact(Vec<Faces<'a>>, Aabb3),
    /// A mesh body, whose triangles are its surface.
    Mesh(TriangleTree),
}

impl<'a> Surface<'a> {
    fn of(body: &Body<'a>, tol: f64) -> Surface<'a> {
        if body.models.iter().any(|m| m.body.is_mesh()) {
            return Surface::Mesh(tree(&corners(&body.tris)));
        }
        Surface::Exact(body.models.iter().map(|m| Faces::of(&m.body, tol)).collect(), body.bbox.inflated(tol))
    }

    /// Whether each of `points` lies within `tol` of the surface. Many points in one call: the
    /// kernel makes a face ready once a call, which costs far more than one point's answer.
    fn near(&self, points: &[Vec3], tol: f64) -> Result<Vec<bool>, String> {
        let (bodies, reach) = match self {
            Surface::Exact(bodies, reach) => (bodies, reach),
            Surface::Mesh(tree) => return Ok(points.iter().map(|p| matches!(tree.nearest(*p), Some((d, _)) if d <= tol)).collect()),
        };
        let (at, inside): (Vec<usize>, Vec<Vec3>) = points.iter().copied().enumerate().filter(|(_, p)| reach.contains(*p)).unzip();
        let mut found = vec![false; inside.len()];
        for body in bodies {
            body.mark_near(&inside, tol, &mut found)?;
        }
        let mut near = vec![false; points.len()];
        for (i, hit) in at.into_iter().zip(found) {
            if let Some(slot) = near.get_mut(i) {
                *slot = hit;
            }
        }
        Ok(near)
    }
}

/// Sorts one side's triangles into unchanged and changed by how far their body's own surface there
/// is from `other`.
struct Classifier<'a, 'b> {
    /// The side's own surface, its B-reps as [`FaceOf`] numbers them.
    own: &'a Surface<'b>,
    other: &'a Surface<'b>,
    tol: f64,
    /// Triangles with no edge longer than this are not split.
    finest: f64,
    subdivide: bool,
    /// Output triangles this side may still add by splitting.
    budget: &'a mut usize,
    limited: &'a mut bool,
    /// Points already measured, and whether each is far: neighbouring triangles of a face share
    /// corners and edge midpoints.
    seen: HashMap<(FaceOf, [u64; 3]), bool>,
}

/// Where a triangle is measured: its corners, its edges' midpoints and its centre.
fn samples([a, b, c]: Tri) -> [Vec3; 7] {
    [a, b, c, (a + b) * 0.5, (b + c) * 0.5, (c + a) * 0.5, (a + b + c) / 3.0]
}

impl Classifier<'_, '_> {
    /// Measures the points of `facets` not measured yet. A point of a flat triangle lies off the
    /// round face it is drawn for, by more than a small tolerance, so each is first moved to the
    /// nearest point of that face as it is trimmed: what is measured is the body, not its drawing.
    fn measure(&mut self, facets: &[Facet]) -> Result<(), String> {
        let mut new: BTreeMap<FaceOf, Vec<Vec3>> = BTreeMap::new();
        for (t, face) in facets {
            for p in samples(*t) {
                if let Entry::Vacant(slot) = self.seen.entry((*face, key(p))) {
                    // Far until measured, which also keeps a shared point from being asked twice.
                    slot.insert(true);
                    new.entry(*face).or_default().push(p);
                }
            }
        }
        let (mut keys, mut points) = (Vec::new(), Vec::new());
        for ((k, face), drawn) in new {
            if crate::cmd::caller_cancelled() {
                return Err(STOPPED.into());
            }
            keys.extend(drawn.iter().map(|p| ((k, face), key(*p))));
            let faces = match self.own {
                Surface::Exact(bodies, _) => bodies.get(k),
                Surface::Mesh(_) => None,
            };
            points.extend(match faces {
                Some(faces) => faces.on_face(face, drawn, self.tol)?,
                None => drawn,
            });
        }
        let near = self.other.near(&points, self.tol)?;
        self.seen.extend(keys.into_iter().zip(near).map(|(k, near)| (k, !near)));
        Ok(())
    }

    /// Every triangle of `facets` once, then the ones split off them, and so on.
    fn run(&mut self, facets: &[Facet], same: &mut Vec<Tri>, changed: &mut Vec<Tri>) -> Result<(), String> {
        let mut level = facets.to_vec();
        for depth in 0..=MAX_DEPTH {
            let mut next = Vec::new();
            for part in level.chunks(ASK_EVERY) {
                self.measure(part)?;
                for &(t, face) in part {
                    let points = samples(t);
                    let far = points.map(|p| self.seen.get(&(face, key(p))).copied().unwrap_or(true));
                    let n = far.iter().filter(|f| **f).count();
                    if n == 0 {
                        same.push(t);
                        continue;
                    }
                    if n == far.len() {
                        changed.push(t);
                        continue;
                    }
                    if self.subdivide && depth < MAX_DEPTH && longest_edge(&t) > self.finest {
                        if *self.budget >= 3 {
                            *self.budget -= 3;
                            let [a, b, c, ab, bc, ca, _] = points;
                            next.extend([[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]].map(|t| (t, face)));
                            continue;
                        }
                        *self.limited = true;
                    }
                    // Not split any further. At the tolerance's own size the centre decides; a bigger
                    // one is changed, so that a small change in it is never lost.
                    if far[6] || longest_edge(&t) > 2.0 * self.tol { changed.push(t) } else { same.push(t) }
                }
            }
            level = next;
        }
        Ok(())
    }
}

fn tree(tris: &[Tri]) -> TriangleTree {
    let positions: Vec<Vec3> = tris.iter().flatten().copied().collect();
    let triangles = (0..tris.len())
        .map(|i: usize| u32::try_from(i.saturating_mul(3)).unwrap_or(u32::MAX))
        .map(|k| [k, k.saturating_add(1), k.saturating_add(2)])
        .collect();
    TriangleTree::new(&Mesh { positions, triangles, ..Mesh::default() })
}

/// Exact key of a point: splits are midpoints, so a vertex shared by two triangles has the same bits.
fn key(p: Vec3) -> [u64; 3] {
    // +0.0 for -0.0, so the two zeros are one point.
    [p.x + 0.0, p.y + 0.0, p.z + 0.0].map(f64::to_bits)
}

/// The split points strictly inside edge `p`-`q`, in order from `p`: every split is a midpoint, so
/// they are found by asking for midpoints, halving as long as there is one.
fn edge_points(p: Vec3, q: Vec3, at: &HashSet<[u64; 3]>, depth: u8, out: &mut Vec<Vec3>) {
    let m = (p + q) * 0.5;
    // A midpoint that is an end (an edge of no length) splits nothing.
    if depth > MAX_DEPTH || key(m) == key(p) || key(m) == key(q) || !at.contains(&key(m)) {
        return;
    }
    edge_points(p, m, at, depth + 1, out);
    out.push(m);
    edge_points(m, q, at, depth + 1, out);
}

/// `tris` without T-junctions: a triangle with another one's corner on its edge becomes a fan
/// around its centre through those corners. The viewport groups flat triangles into faces, and a
/// T-junction there shows as triangles of the wrong piece across the face. The triangles it adds
/// come out of `budget`; when they don't fit, `tris` as they are, and `limited`.
fn conform(tris: &[Tri], budget: &mut usize, limited: &mut bool) -> Vec<Tri> {
    let at: HashSet<[u64; 3]> = tris.iter().flatten().map(|p| key(*p)).collect();
    let mut out = Vec::with_capacity(tris.len());
    let mut ring = Vec::new();
    let mut left = *budget;
    for t in tris {
        ring.clear();
        for i in 0..3 {
            let (p, q) = (t[i], t[(i + 1) % 3]);
            ring.push(p);
            edge_points(p, q, &at, 0, &mut ring);
        }
        if ring.len() == 3 {
            out.push(*t);
            continue;
        }
        let Some(rest) = left.checked_sub(ring.len().saturating_sub(1)) else {
            *limited = true;
            return tris.to_vec();
        };
        left = rest;
        let centre = (t[0] + t[1] + t[2]) / 3.0;
        out.extend((0..ring.len()).map(|i| [centre, ring[i], ring[(i + 1) % ring.len()]]));
    }
    *budget = left;
    out
}

fn piece(side: Side, body: &str, change: Change, tris: &[Tri]) -> Piece {
    let positions: Vec<f64> = tris.iter().flatten().flat_map(|p| [p.x, p.y, p.z]).collect();
    let triangles: Vec<u32> = (0..tris.len().saturating_mul(3)).map(|i| u32::try_from(i).unwrap_or(u32::MAX)).collect();
    let mesh = MeshData {
        name: body.to_string(),
        positions: Arc::from(positions),
        triangles: Arc::from(triangles),
        corner_normals: Arc::from(Vec::new()),
        fan_diagonals: Arc::from(Vec::new()),
        color: None,
        placement: None,
    };
    Piece { side, body: body.to_string(), change, mesh }
}

/// Compares two versions' evaluated bodies (bodies with one name are one body). `tolerance`: None
/// = 0.1% of the combined box diagonal, clamped to [0.001, 1.0] mm. Stops with an error when the
/// work it runs under is stopped ([`compare_design_bytes`]'s time limit, or a cancel).
pub fn compare_versions<'a>(
    a: impl IntoIterator<Item = &'a ModelBody>,
    b: impl IntoIterator<Item = &'a ModelBody>,
    tolerance: Option<f64>,
) -> Result<VersionCompare, String> {
    let (mut limited, mut warnings) = (false, Vec::new());
    let bodies_a = bodies(a, "A", &mut limited, &mut warnings)?;
    let bodies_b = bodies(b, "B", &mut limited, &mut warnings)?;

    let tol = match tolerance {
        Some(t) if t.is_finite() && t > 0.0 => t,
        Some(_) => return Err("the tolerance must be a positive number".into()),
        None => {
            let all = bodies_a.iter().chain(&bodies_b).fold(Aabb3::EMPTY, |acc, x| acc.union(&x.bbox));
            let d = if all.is_empty() { 0.0 } else { all.diagonal() * 0.001 };
            if d.is_finite() { d.clamp(0.001, 1.0) } else { 0.001 }
        }
    };

    // Pairs by equal name (both lists are sorted by name), then leftovers by similarity.
    let mut pairs: Vec<(Body, Body)> = Vec::new();
    let (mut left_a, mut left_b) = (Vec::new(), Vec::new());
    {
        let mut rest_b: BTreeMap<String, Body> = bodies_b.into_iter().map(|x| (x.name.clone(), x)).collect();
        for x in bodies_a {
            match rest_b.remove(&x.name) {
                Some(y) => pairs.push((x, y)),
                None => left_a.push(x),
            }
        }
        left_b.extend(rest_b.into_values());
    }
    if left_a.len().saturating_mul(left_b.len()) > MAX_PAIRS {
        limited = true;
    } else if !left_a.is_empty() && !left_b.is_empty() {
        let mut scored: Vec<(f64, usize, usize)> = Vec::new();
        for (i, x) in left_a.iter().enumerate() {
            if crate::cmd::caller_cancelled() {
                return Err(STOPPED.into());
            }
            for (j, y) in left_b.iter().enumerate() {
                let s = similarity(x, y);
                if s >= SIMILAR {
                    scored.push((s, i, j));
                }
            }
        }
        scored.sort_by(|p, q| q.0.total_cmp(&p.0).then(p.1.cmp(&q.1)).then(p.2.cmp(&q.2)));
        // Best pairs first; a body already taken is skipped.
        let mut slots_a: Vec<Option<Body>> = left_a.drain(..).map(Some).collect();
        let mut slots_b: Vec<Option<Body>> = left_b.drain(..).map(Some).collect();
        for (_, i, j) in scored {
            if let (Some(sa), Some(sb)) = (slots_a.get_mut(i), slots_b.get_mut(j))
                && sa.is_some()
                && sb.is_some()
                && let (Some(x), Some(y)) = (sa.take(), sb.take())
            {
                pairs.push((x, y));
            }
        }
        left_a = slots_a.into_iter().flatten().collect();
        left_b = slots_b.into_iter().flatten().collect();
    }

    let count = |side: &[Body]| side.iter().map(|x| x.tris.len()).sum::<usize>();
    let input_a = pairs.iter().map(|p| p.0.tris.len()).sum::<usize>() + count(&left_a);
    let input_b = pairs.iter().map(|p| p.1.tris.len()).sum::<usize>() + count(&left_b);
    let (sub_a, sub_b) = (input_a <= MAX_SUBDIVIDE_INPUT, input_b <= MAX_SUBDIVIDE_INPUT);
    if !pairs.is_empty() && !(sub_a && sub_b) {
        limited = true;
    }
    let mut budget_a = MAX_OUTPUT.saturating_sub(input_a);
    let mut budget_b = MAX_OUTPUT.saturating_sub(input_b);

    let mut pieces = Vec::new();
    let mut rows = Vec::new();
    for (x, y) in &pairs {
        if crate::cmd::caller_cancelled() {
            return Err(STOPPED.into());
        }
        let (mut same_a, mut changed_a, mut same_b, mut changed_b) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        // Most bodies of a revision are the very same B-rep: nothing to measure.
        if x.models.len() == y.models.len() && x.models.iter().zip(&y.models).all(|(m, n)| !m.body.is_mesh() && m.body.same_content(&n.body)) {
            same_a = corners(&x.tris);
            same_b = corners(&y.tris);
        } else {
            let (surface_a, surface_b) = (Surface::of(x, tol), Surface::of(y, tol));
            let finest = (2.0 * tol).max(FINEST * x.bbox.diagonal().max(y.bbox.diagonal()));
            for (side, own, other, subdivide, budget, same, changed) in [
                (x, &surface_a, &surface_b, sub_a, &mut budget_a, &mut same_a, &mut changed_a),
                (y, &surface_b, &surface_a, sub_b, &mut budget_b, &mut same_b, &mut changed_b),
            ] {
                let mut c = Classifier { own, other, tol, finest, subdivide, budget, limited: &mut limited, seen: HashMap::new() };
                c.run(&side.tris, same, changed)?;
            }
        }
        for (side, name, change, tris) in [
            (Side::A, &x.name, Change::Unchanged, &same_a),
            (Side::A, &x.name, Change::Changed, &changed_a),
            (Side::B, &y.name, Change::Unchanged, &same_b),
            (Side::B, &y.name, Change::Changed, &changed_b),
        ] {
            if !tris.is_empty() {
                let budget = match side {
                    Side::A => &mut budget_a,
                    Side::B => &mut budget_b,
                };
                pieces.push(piece(side, name, change, &conform(tris, budget, &mut limited)));
            }
        }
        let change = if changed_a.is_empty() && changed_b.is_empty() { Change::Unchanged } else { Change::Changed };
        let body = if x.name == y.name { y.name.clone() } else { format!("{} → {}", x.name, y.name) };
        rows.push(BodyChange { body, change, volume_a: Some(x.volume), volume_b: Some(y.volume) });
    }
    for x in &left_a {
        pieces.push(piece(Side::A, &x.name, Change::Removed, &corners(&x.tris)));
        rows.push(BodyChange { body: x.name.clone(), change: Change::Removed, volume_a: Some(x.volume), volume_b: None });
    }
    for y in &left_b {
        pieces.push(piece(Side::B, &y.name, Change::Added, &corners(&y.tris)));
        rows.push(BodyChange { body: y.name.clone(), change: Change::Added, volume_a: None, volume_b: Some(y.volume) });
    }
    let rank = |c: Change| match c {
        Change::Added => 0,
        Change::Removed => 1,
        Change::Changed => 2,
        Change::Unchanged => 3,
    };
    rows.sort_by(|p, q| rank(p.change).cmp(&rank(q.change)).then_with(|| p.body.cmp(&q.body)));
    if crate::cmd::caller_cancelled() {
        return Err(STOPPED.into());
    }
    Ok(VersionCompare { pieces, bodies: rows, tolerance: tol, limited, warnings })
}

/// Compares two design files' bytes (containers or plain JSON designs) with
/// [`compare_versions`], all of it stopped once `time_limit` has passed. Each design is read and
/// evaluated here, with the model its file keeps when that is this design's. Nothing is opened for
/// editing, saved or locked, so a design in an older format, or one open somewhere else, compares
/// as it is. Features that fail to rebuild are named in `warnings`: their bodies are missing from
/// that side. In a browser (wasm32) there is no thread to time the work with, so `time_limit` does
/// nothing there and the comparison runs to its end.
pub fn compare_design_bytes(a: &[u8], b: &[u8], tolerance: Option<f64>, time_limit: Duration) -> Result<VersionCompare, String> {
    compare_designs((a, None), (b, None), tolerance, time_limit)
}

/// [`compare_design_bytes`] for designs read from files, each given as its bytes and its path. A
/// design saved without its linked bodies takes them from the linked files, as opening it does. They
/// are the bodies those files hold now, so `warnings` names a link that changed since the save.
pub fn compare_design_files(a: (&[u8], &str), b: (&[u8], &str), tolerance: Option<f64>, time_limit: Duration) -> Result<VersionCompare, String> {
    compare_designs((a.0, Some(a.1)), (b.0, Some(b.1)), tolerance, time_limit)
}

fn compare_designs(
    a: (&[u8], Option<&str>),
    b: (&[u8], Option<&str>),
    tolerance: Option<f64>,
    time_limit: Duration,
) -> Result<VersionCompare, String> {
    let (result, late) = crate::cmd::within_time(time_limit, || {
        let (state_a, mut warnings) = design_state(a, "A")?;
        let (state_b, more) = design_state(b, "B")?;
        warnings.extend(more);
        let mut r = compare_versions(&state_a.bodies, &state_b.bodies, tolerance)?;
        warnings.append(&mut r.warnings);
        r.warnings = warnings;
        Ok(r)
    });
    // A rebuild stopped part way leaves bodies out: no answer rather than a wrong one.
    if late {
        return Err(format!("the comparison ran past its time limit of {} s", time_limit.as_secs_f64()));
    }
    result
}

/// One design evaluated, and what to warn about it. `label` names the side in messages.
fn design_state((bytes, path): (&[u8], Option<&str>), label: &str) -> Result<(Arc<ModelState>, Vec<String>), String> {
    let read = if crate::io::is_design_container(bytes) {
        crate::io::read_design_with_model(bytes)
    } else {
        crate::io::read_design(bytes).map(|doc| (doc, None))
    };
    let (doc, saved) = read.map_err(|e| format!("version {label}: {e}"))?;
    let (s, linked) = match path {
        Some(_) => crate::Session::opened_at_reading(doc, saved.as_ref(), path, Default::default(), crate::cmd::LinkedRead::All),
        None => (crate::Session::opened(doc, saved.as_ref()), Vec::new()),
    };
    if crate::cmd::caller_cancelled() {
        return Err(STOPPED.into());
    }
    let failed: Vec<&str> = s.model.results.iter().filter(|r| r.error.is_some()).map(|r| r.name.as_str()).collect();
    let mut warnings: Vec<String> = linked.iter().map(|w| format!("version {label}: {w}")).collect();
    if !failed.is_empty() {
        warnings.push(format!("version {label}: features that don't rebuild here, so their bodies are left out: {}", failed.join(", ")));
    }
    let state = s.world_state().map_err(|e| format!("version {label}: {e}"))?;
    Ok((state, warnings))
}

#[cfg(test)]
#[path = "version_compare_tests.rs"]
mod tests;
