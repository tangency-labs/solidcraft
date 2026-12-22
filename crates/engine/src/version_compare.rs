//! What changed between two saved designs, in 3D: which bodies were added, removed or changed,
//! and which pieces of each changed body's surface moved.
//!
//! Each design is read from its bytes (never opened for editing) and evaluated here, so a big
//! design, one saved by another release or one in an older format compares too.
//! Bodies are matched by name, then leftovers by a similarity score (volume, area, centre and box,
//! measured on the exact faces). For a matched pair each side's display triangles, the pieces it
//! is drawn with, are measured at their corners, edge midpoints and centre against the other
//! side's exact faces: within the tolerance unchanged, beyond it changed (a pair with the very
//! same B-rep is unchanged without measuring). Triangles that straddle
//! the two are split into four, down to about twice the tolerance, so a thin change such as a
//! chamfer along one edge is highlighted tightly instead of painting a whole flat face. A mesh
//! body has no exact faces, so its triangles are its surface. No Booleans: two versions of one
//! part share almost every surface, the case Booleans handle worst.
//! This compares shapes. A feature-by-feature compare of the two timelines (#7683) answers a
//! different question about the same pair of designs: what was edited, not what the part became.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use cad_values::Vec3;
use serde::{Deserialize, Serialize};
use solidcraft_doc::{MeshData, ModelBody, ModelState};
use solidcraft_geom::compare::TriangleTree;
use solidcraft_geom::prelude::*;
use solidcraft_geom::{Aabb3, Mesh};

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
/// Unmatched A × unmatched B pairs scored for similarity, at most.
const MAX_PAIRS: usize = 1_000_000;
/// The similarity a renamed pair needs to count as the same body.
const SIMILAR: f64 = 0.5;
/// Triangles classified between two checks for a stop.
const ASK_EVERY: usize = 256;
/// What a comparison stopped part way says.
const STOPPED: &str = "the comparison was stopped";

type Tri = [Vec3; 3];

/// One body of one version: its exact faces, which the other version is measured against, and
/// the triangles it is drawn with, which become the coloured pieces.
struct Body<'a> {
    name: String,
    models: Vec<&'a ModelBody>,
    tris: Vec<Tri>,
    /// Measured on the exact faces.
    volume: f64,
    area: f64,
    centroid: Vec3,
    bbox: Aabb3,
}

/// The triangles `body` is drawn with, for the coloured pieces; nothing is decided with them.
fn display_triangles(body: &ModelBody) -> Vec<Tri> {
    let mesh = body.mesh();
    let at = |i: u32| mesh.positions.get(i as usize).copied();
    mesh.triangles
        .iter()
        .filter_map(|&[i, j, k]| Some([at(i)?, at(j)?, at(k)?]))
        .filter(|t| t.iter().all(|p| p.x.is_finite() && p.y.is_finite() && p.z.is_finite()))
        .collect()
}

/// The bodies of one version, grouped by name, each measured on its exact faces. `label` names
/// the side in messages.
fn bodies<'a>(models: &'a [ModelBody], label: &str, limited: &mut bool) -> Result<Vec<Body<'a>>, String> {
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
        let tris: Vec<Tri> = models.iter().flat_map(|m| display_triangles(m)).collect();
        if tris.is_empty() {
            continue;
        }
        if used.saturating_add(tris.len()) > MAX_INPUT {
            *limited = true;
            continue;
        }
        used += tris.len();
        let (mut volume, mut area, mut weighted, mut bbox) = (0.0, 0.0, Vec3::ZERO, Aabb3::EMPTY);
        for m in &models {
            let at = solidcraft_kernel::measure_mass(&m.body).map_err(|e| format!("version {label}: body \"{name}\" can't be measured: {e}"))?;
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

/// One B-rep's exact faces, with each face's box grown by how far a point on it may lie from the box.
struct Faces<'a> {
    query: solidcraft_kernel::query::Query<'a>,
    /// `None` when the kernel gives no face boxes.
    boxes: Option<Vec<Aabb3>>,
}

impl Faces<'_> {
    /// Whether one of the faces lies within `tol` of `p`. Planes, cylinders, cones and spheres are
    /// answered in closed form. Projecting onto a face is slow, above all for a point that isn't on
    /// it, so only the faces left undecided are asked that way, and only where their box reaches `p`.
    fn near(&self, p: Vec3, tol: f64) -> bool {
        let (closest, undecided) = self.query.closest_in_ball_known(p, tol, self.query.tolerance().min(tol));
        closest.is_some()
            || undecided.into_iter().any(|f| {
                let reaches = self.boxes.as_ref().and_then(|b| b.get(f)).is_none_or(|b| b.contains(p));
                reaches && self.query.face_contains(f, p, tol)
            })
    }
}

/// The surface the other version's triangles are measured against.
enum Surface<'a> {
    /// A B-rep's exact faces, one set a body of the group, and their box grown by the tolerance.
    Exact(Vec<Faces<'a>>, Aabb3),
    /// A mesh body, whose triangles are its surface.
    Mesh(TriangleTree),
}

impl<'a> Surface<'a> {
    fn of(body: &Body<'a>, tol: f64) -> Surface<'a> {
        if body.models.iter().any(|m| m.body.is_mesh()) {
            return Surface::Mesh(tree(&body.tris));
        }
        let faces = body
            .models
            .iter()
            .map(|&m| {
                let query = solidcraft_kernel::query::Query::of(&m.body);
                // A face takes a point within its vertices' and edges' own tolerances too, which
                // may lie that far outside its box.
                let r = query.record();
                let band = r.vertices.iter().map(|v| v.tolerance).chain(r.edges.iter().map(|e| e.tolerance)).fold(query.tolerance(), f64::max);
                let boxes = m.body.face_boxes().map(|b| b.into_iter().map(|b| b.inflated(tol + band)).collect());
                Faces { query, boxes }
            })
            .collect();
        Surface::Exact(faces, body.bbox.inflated(tol))
    }

    /// Whether `p` lies within `tol` of the surface.
    fn near(&self, p: Vec3, tol: f64) -> bool {
        match self {
            Surface::Exact(faces, reach) => reach.contains(p) && faces.iter().any(|f| f.near(p, tol)),
            Surface::Mesh(tree) => matches!(tree.nearest(p), Some((d, _)) if d <= tol),
        }
    }
}

/// Sorts one side's triangles into unchanged and changed by their distance to `other`.
struct Classifier<'a, 'b> {
    other: &'a Surface<'b>,
    tol: f64,
    subdivide: bool,
    /// Output triangles this side may still add by splitting.
    budget: &'a mut usize,
    limited: &'a mut bool,
    /// The caller stopped the work (its time limit, or a cancel): what is classified is incomplete.
    stopped: bool,
    /// Points already measured: neighbouring triangles share corners and edge midpoints.
    seen: HashMap<[u64; 3], bool>,
}

impl Classifier<'_, '_> {
    fn far(&mut self, p: Vec3) -> bool {
        let (other, tol) = (self.other, self.tol);
        *self.seen.entry(key(p)).or_insert_with(|| !other.near(p, tol))
    }

    fn run(&mut self, tris: &[Tri], same: &mut Vec<Tri>, changed: &mut Vec<Tri>) {
        let mut stack: Vec<(Tri, u8)> = Vec::new();
        let mut steps = 0usize;
        for t in tris {
            stack.push((*t, 0));
            while let Some((t, depth)) = stack.pop() {
                steps = steps.wrapping_add(1);
                if steps.is_multiple_of(ASK_EVERY) && crate::cmd::caller_cancelled() {
                    self.stopped = true;
                    return;
                }
                let [a, b, c] = t;
                let (ab, bc, ca) = ((a + b) * 0.5, (b + c) * 0.5, (c + a) * 0.5);
                let far = [a, b, c, ab, bc, ca, (a + b + c) / 3.0].map(|p| self.far(p));
                let n = far.iter().filter(|f| **f).count();
                if n == 0 {
                    same.push(t);
                    continue;
                }
                if n == far.len() {
                    changed.push(t);
                    continue;
                }
                if self.subdivide && depth < MAX_DEPTH && longest_edge(&t) > 2.0 * self.tol {
                    if *self.budget >= 3 {
                        *self.budget -= 3;
                        let d = depth + 1;
                        stack.extend([([a, ab, ca], d), ([ab, b, bc], d), ([ca, bc, c], d), ([ab, bc, ca], d)]);
                        continue;
                    }
                    *self.limited = true;
                }
                // Too small (or no budget) to split: the centre decides.
                if far[6] { changed.push(t) } else { same.push(t) }
            }
        }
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
    };
    Piece { side, body: body.to_string(), change, mesh }
}

/// Compares two versions' evaluated bodies (bodies with one name are one body). `tolerance`: None
/// = 0.1% of the combined box diagonal, clamped to [0.001, 1.0] mm. Stops with an error when the
/// work it runs under is stopped ([`compare_design_bytes`]'s time limit, or a cancel).
pub fn compare_versions(a: &[ModelBody], b: &[ModelBody], tolerance: Option<f64>) -> Result<VersionCompare, String> {
    let mut limited = false;
    let bodies_a = bodies(a, "A", &mut limited)?;
    let bodies_b = bodies(b, "B", &mut limited)?;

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
            same_a.clone_from(&x.tris);
            same_b.clone_from(&y.tris);
        } else {
            let (surface_a, surface_b) = (Surface::of(x, tol), Surface::of(y, tol));
            for (tris, other, subdivide, budget, same, changed) in [
                (&x.tris, &surface_b, sub_a, &mut budget_a, &mut same_a, &mut changed_a),
                (&y.tris, &surface_a, sub_b, &mut budget_b, &mut same_b, &mut changed_b),
            ] {
                let mut c = Classifier { other, tol, subdivide, budget, limited: &mut limited, stopped: false, seen: HashMap::new() };
                c.run(tris, same, changed);
                if c.stopped {
                    return Err(STOPPED.into());
                }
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
        pieces.push(piece(Side::A, &x.name, Change::Removed, &x.tris));
        rows.push(BodyChange { body: x.name.clone(), change: Change::Removed, volume_a: Some(x.volume), volume_b: None });
    }
    for y in &left_b {
        pieces.push(piece(Side::B, &y.name, Change::Added, &y.tris));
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
    Ok(VersionCompare { pieces, bodies: rows, tolerance: tol, limited, warnings: Vec::new() })
}

/// Compares two design files' bytes (containers or plain JSON designs) with
/// [`compare_versions`], all of it stopped once `time_limit` has passed. Each design is read and
/// evaluated here, with the model its file keeps when that is this design's. Nothing is opened for
/// editing, saved or locked, so a design in an older format, or one open somewhere else, compares
/// as it is. Features that fail to rebuild are named in `warnings`: their bodies are missing from
/// that side. In a browser (wasm32) there is no thread to time the work with, so `time_limit` does
/// nothing there and the comparison runs to its end.
pub fn compare_design_bytes(a: &[u8], b: &[u8], tolerance: Option<f64>, time_limit: Duration) -> Result<VersionCompare, String> {
    let (result, late) = crate::cmd::within_time(time_limit, || {
        let (state_a, mut warnings) = design_state(a, "A")?;
        let (state_b, more) = design_state(b, "B")?;
        warnings.extend(more);
        let mut r = compare_versions(&state_a.bodies, &state_b.bodies, tolerance)?;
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
fn design_state(bytes: &[u8], label: &str) -> Result<(Arc<ModelState>, Vec<String>), String> {
    let read = if crate::io::is_design_container(bytes) {
        crate::io::read_design_with_model(bytes)
    } else {
        crate::io::read_design(bytes).map(|doc| (doc, None))
    };
    let (doc, saved) = read.map_err(|e| format!("version {label}: {e}"))?;
    let s = crate::Session::opened(doc, saved.as_ref());
    if crate::cmd::caller_cancelled() {
        return Err(STOPPED.into());
    }
    let failed: Vec<&str> = s.model.results.iter().filter(|r| r.error.is_some()).map(|r| r.name.as_str()).collect();
    let mut warnings = Vec::new();
    if !failed.is_empty() {
        warnings.push(format!("version {label}: features that don't rebuild here, so their bodies are left out: {}", failed.join(", ")));
    }
    let state = s.world_state().map_err(|e| format!("version {label}: {e}"))?;
    Ok((state, warnings))
}

#[cfg(test)]
#[path = "version_compare_tests.rs"]
mod tests;
