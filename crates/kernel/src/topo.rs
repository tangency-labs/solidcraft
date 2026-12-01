//! Topology counts comparable with kernels that use periodic faces and closed edges.
//!
//! A body may hold a surface in several faces (a full cylinder as two half faces, a circle as two
//! arcs). Each face's surface is the record's own ([`crate::offset::surf_of`]: plane, cylinder,
//! sphere, cone, torus; free-form faces by their surface record); adjacent faces on one surface
//! are merged, edges between merged faces disappear, and chains of edges through vertices that
//! only join two pieces of one edge are counted once.

use solidcraft_geom::prelude::*;
use std::cell::OnceCell;
use std::collections::{BTreeMap, HashMap, HashSet};

use serde::Serialize;
use solidcore_record::Vec3;
use solidcore_record::brep::{Brep, Edge, Loop};
use solidcraft_geom::{Mesh, UnitVec3};

use crate::Result;
use crate::body::Body;
use crate::heal::{edge_points, find, on_split_line};
use crate::history::{edge_faces, faces_of};
use crate::offset::{Surf, surf_of};

#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct TopoCounts {
    pub faces: usize,
    pub edges: usize,
    pub vertices: usize,
    pub face_types: BTreeMap<String, usize>,
}

/// The kind of a face's surface, as counted.
fn name(s: Option<&Surf>) -> &'static str {
    match s {
        Some(Surf::Plane { .. }) => "plane",
        Some(Surf::Cylinder { .. }) => "cylinder",
        Some(Surf::Sphere { .. }) => "sphere",
        Some(Surf::Cone { .. }) => "cone",
        Some(Surf::Torus { .. }) | None => "other",
    }
}

/// The faces of a record with their surfaces, for telling which lie on one surface. Each face's
/// surface is read the first time it is asked for.
struct Faces<'a> {
    record: &'a Brep,
    surfs: Vec<OnceCell<Option<Surf>>>,
    tol: f64,
}

impl<'a> Faces<'a> {
    fn new(record: &'a Brep, tol: f64) -> Faces<'a> {
        Faces { record, surfs: (0..record.faces.len()).map(|_| OnceCell::new()).collect(), tol }
    }

    fn surf(&self, f: usize) -> Option<&Surf> {
        self.surfs.get(f)?.get_or_init(|| surf_of(self.record, f)).as_ref()
    }

    fn planar(&self, f: usize) -> bool {
        matches!(self.surf(f), Some(Surf::Plane { .. }))
    }

    /// Do faces `a` and `b` lie on one surface: the same analytic surface, or the very same
    /// free-form surface record (pieces cut from one surface)?
    fn same(&self, a: usize, b: usize) -> bool {
        match (self.surf(a), self.surf(b)) {
            (Some(x), Some(y)) => x.same(y, self.tol),
            (None, None) => match (self.record.faces.get(a), self.record.faces.get(b)) {
                (Some(x), Some(y)) => x.surface == y.surface,
                _ => false,
            },
            _ => false,
        }
    }

    /// The record vertices on face `f`'s loops.
    fn vertices(&self, f: usize) -> Vec<Vec3> {
        let Some(face) = self.record.faces.get(f) else { return Vec::new() };
        face.loops
            .iter()
            .flat_map(|l| match l {
                Loop::Edges { edges } => edges.iter().filter_map(|u| self.record.edges.get(u.edge as usize)).flat_map(|e| e.vertices).collect(),
                Loop::Vertex { vertex } => vec![*vertex],
            })
            .filter_map(|v| self.record.vertices.get(v as usize).map(|v| Vec3::from(v.point)))
            .collect()
    }
}

/// How far apart two faces' surfaces may be and still be one surface, for [`seam_flags`] and
/// [`whole_edge`].
fn surface_tol(b: &Body) -> f64 {
    (b.size() * 1e-4).max(1e-6) * 10.0
}

/// Is edge `e` (separating `fs`, [`faces_of`]) a seam of a curved surface: between two pieces of
/// it, or where one face of it meets itself (a whole turn of a cylinder, its seam used twice)?
fn is_seam(faces: &Faces, e: &Edge, fs: &[usize]) -> bool {
    match *fs {
        [x, y] => !faces.planar(x) && faces.same(x, y),
        [x] => e.uses.len() == 2 && !faces.planar(x),
        _ => false,
    }
}

/// Per edge (in `Body::edges` order): is it a seam of a curved surface, between two pieces of it
/// or where one face of it meets itself (a whole turn of a cylinder, its seam used twice)?
/// `mesh` is the body's tessellation, whose edges are the record's.
pub fn seam_flags(b: &Body, _mesh: &Mesh) -> Vec<bool> {
    let record = b.record();
    let faces = Faces::new(record, surface_tol(b));
    record.edges.iter().zip(edge_faces(record)).map(|(e, fs)| is_seam(&faces, e, &fs)).collect()
}

/// Most record edges [`whole_edge`] gathers into one edge.
const MAX_PIECES: usize = 4096;

/// The record edges (in `Body::edges` order, sorted, `edge` among them) that are one edge to the
/// user with `edge`: the pieces a seam of a curved surface cuts it into. A sphere cut by a slot
/// ends its seam on the slot's rim, so that rim's arc is two record edges where its mirror image
/// is one (#16122). Two edges are one through a vertex they share when both lie between the same
/// two faces (or pieces of one curved surface, split only by seams), neither is a seam
/// ([`seam_flags`]), every other edge at the vertex is a seam (or there is none), and one runs
/// on into the other there, their exact curves' tangents within [`crate::smooth_edges::ANGLE`]
/// of one line. A real corner, two tangent arcs of different radii and an authored split (a
/// line Split Face made, even across a curved face) leave a non-seam edge or a turn at the
/// vertex, so they stay apart. Just `edge` for a seam, an index out of range or a mesh body.
/// Reads the record only, never a mesh; each step scans the record's edges once.
pub fn whole_edge(b: &Body, edge: usize) -> Vec<usize> {
    let record = b.record();
    let Some(e) = record.edges.get(edge) else { return vec![edge] };
    let faces = Faces::new(record, surface_tol(b));
    let keep = b.split_keep();
    if !gathers(&faces, keep, edge, e) {
        return vec![edge];
    }
    let mut out = vec![edge];
    let mut k = 0;
    while let Some(&a) = out.get(k) {
        k += 1;
        let Some(ea) = record.edges.get(a) else { continue };
        for v in ea.vertices {
            if out.len() >= MAX_PIECES {
                break;
            }
            let at_v = record.edges.iter().enumerate().filter(|(_, other)| other.vertices.contains(&v)).map(|(i, _)| i);
            if let Some(next) = runs_on(&faces, keep, a, v, at_v)
                && !out.contains(&next)
            {
                out.push(next);
            }
        }
    }
    out.sort_unstable();
    out
}

/// The record vertices, sorted, where one piece of an edge runs on into the next as
/// [`whole_edge`] joins them: inside the one edge the user sees, no corner of it, as where a
/// ball's seam ends on a slot's arc (#18508). Picks, vertex markers and an edge's snap points
/// leave them out ([`RunningOn`]), so a point is a vertex everywhere or nowhere. Reads the
/// record only; each vertex is asked about the edges that end on it.
pub fn running_on_vertices(b: &Body) -> Vec<u32> {
    let record = b.record();
    let faces = Faces::new(record, surface_tol(b));
    let keep = b.split_keep();
    let mut at: Vec<Vec<usize>> = vec![Vec::new(); record.vertices.len()];
    for (i, e) in record.edges.iter().enumerate() {
        for v in e.vertices {
            if let Some(edges) = at.get_mut(v as usize)
                && !edges.contains(&i)
            {
                edges.push(i);
            }
        }
    }
    let mut out = Vec::new();
    for (v, edges) in (0u32..).zip(&at) {
        let joins = |a: usize| {
            record.edges.get(a).is_some_and(|e| gathers(&faces, keep, a, e)) && runs_on(&faces, keep, a, v, edges.iter().copied()).is_some()
        };
        if edges.len() >= 2 && edges.iter().any(|&a| joins(a)) {
            out.push(v);
        }
    }
    out
}

/// Per record edge, which of its ends (`[start, end]`, as `Edge::vertices`) are
/// [`running_on_vertices`]: where a pick or a vertex marker finds no vertex, though two pieces
/// of one edge end there. A display edge is the record's edge of its index, its polyline from
/// start to end.
#[derive(Clone, Debug, Default)]
pub struct RunningOn(Vec<[bool; 2]>);

impl RunningOn {
    /// Body `b`'s.
    pub fn of(b: &Body) -> Self {
        let inside = running_on_vertices(b);
        Self(b.record().edges.iter().map(|e| e.vertices.map(|v| inside.binary_search(&v).is_ok())).collect())
    }

    /// Does edge `edge` run on into another piece of one edge at its start (`end` 0, its
    /// polyline's first point) or its end (1, the last)? No for an edge the body does not have.
    pub fn at(&self, edge: usize, end: usize) -> bool {
        self.0.get(edge).and_then(|ends| ends.get(end)).copied().unwrap_or(false)
    }
}

/// Does [`whole_edge`] gather edge `a` (`e`) with other pieces: a piece of a longer edge
/// ([`is_piece`]), not on a line a face was split along on purpose?
fn gathers(faces: &Faces, keep: &[Vec<Vec3>], a: usize, e: &Edge) -> bool {
    is_piece(faces, e, &faces_of(e)) && (keep.is_empty() || !on_split_line(&edge_points(faces.record, a as u32), keep))
}

/// Can edge `e` (separating `fs`) be a piece of a longer edge: between two faces, not a seam?
fn is_piece(faces: &Faces, e: &Edge, fs: &[usize]) -> bool {
    fs.len() == 2 && e.vertices[0] != e.vertices[1] && !is_seam(faces, e, fs)
}

/// The edge that edge `a` runs on into through its end vertex `v`, as [`whole_edge`] joins them.
/// `keep` holds the lines faces were split along on purpose ([`Body::split_keep`]): an edge on
/// one is authored, never a seam. `at_v` holds the edges that end on `v` (more do no harm).
fn runs_on(faces: &Faces, keep: &[Vec<Vec3>], a: usize, v: u32, at_v: impl IntoIterator<Item = usize>) -> Option<usize> {
    let record = faces.record;
    let fa = faces_of(record.edges.get(a)?);
    let mut next: Option<(usize, Vec<usize>)> = None;
    for i in at_v {
        let Some(other) = record.edges.get(i) else { continue };
        if i == a || !other.vertices.contains(&v) {
            continue;
        }
        let fo = faces_of(other);
        if is_seam(faces, other, &fo) && (keep.is_empty() || !on_split_line(&edge_points(record, i as u32), keep)) {
            continue;
        }
        // A second edge that is not a seam: a corner, a branch or an authored split.
        if next.is_some() || !is_piece(faces, other, &fo) {
            return None;
        }
        next = Some((i, fo));
    }
    let (b, fb) = next?;
    // Defensive: in a manifold record the faces round `v` already put both edges between the same
    // two faces when every other edge there is a seam, so no body the kernel builds reaches this;
    // a damaged or imported record might.
    if !same_pair(faces, &fa, &fb) {
        return None;
    }
    // Defensive too: two smooth surfaces crossing each other meet along a smooth curve, so a turn
    // between two pieces of one face pair needs the surfaces to touch there (or a record whose
    // curves leave their surfaces); no body the kernel builds reaches it.
    let (da, db) = (crate::blend::leaving(record, a, v)?, crate::blend::leaving(record, b, v)?);
    (da.dot(db) <= -crate::smooth_edges::ANGLE.cos()).then_some(b)
}

/// Do two edges' faces (two each) lie on the same two faces: each the same face, or a piece of
/// the same curved surface (a surface the record holds in several faces, split only by seams)?
fn same_pair(faces: &Faces, a: &[usize], b: &[usize]) -> bool {
    let one = |x: usize, y: usize| x == y || (!faces.planar(x) && faces.same(x, y));
    match (a, b) {
        ([a0, a1], [b0, b1]) => (one(*a0, *b0) && one(*a1, *b1)) || (one(*a0, *b1) && one(*a1, *b0)),
        _ => false,
    }
}

/// The exact area of face `f` (SMLib's integration); infinite when the kernel cannot tell, so
/// such a face is counted rather than dropped.
fn face_area_exact(b: &Body, f: usize) -> f64 {
    b.ops_body().and_then(|form| form.0.face_area(&form.1, f, 1e-2).ok()).unwrap_or(f64::INFINITY)
}

/// The area of the polygon through face `f`'s record vertices: cheap, and a face whose corners
/// span an area is no zero-area face, so only the others need [`face_area_exact`].
fn polygon_area(b: &Body, f: usize) -> f64 {
    let rec = b.record();
    let Some(face) = rec.faces.get(f) else { return 0.0 };
    let mut total = 0.0;
    for lp in &face.loops {
        let Loop::Edges { edges } = lp else { continue };
        let mut pts: Vec<Vec3> = Vec::new();
        for u in edges {
            let Some(edge) = rec.edges.get(u.edge as usize) else { continue };
            let Some(&v_idx) = (if u.forward { edge.vertices.first() } else { edge.vertices.get(1) }) else { continue };
            if let Some(v) = rec.vertices.get(v_idx as usize) {
                pts.push(Vec3::from(v.point));
            }
        }
        if let Some(&p0) = pts.first() {
            let sum = pts.windows(2).skip(1).fold(Vec3::ZERO, |acc, w| match w {
                [a, c] => acc + (*a - p0).cross(*c - p0),
                _ => acc,
            });
            total += sum.len() * 0.5;
        }
    }
    total
}

/// Merged face/edge/vertex counts (see module docs). Faces of zero area don't count.
pub fn merged_topology(b: &Body) -> Result<TopoCounts> {
    let record = b.record();
    let nf = record.faces.len();
    let tol = (b.size() * 1e-4).max(1e-6);
    let faces = Faces::new(record, tol * 10.0);
    let tiny = (b.size() * 1e-6).powi(2);
    let degenerate: Vec<bool> = (0..nf).map(|f| polygon_area(b, f) < tiny && face_area_exact(b, f) < tiny).collect();
    let is_deg = |f: usize| degenerate.get(f).copied().unwrap_or(false);

    // Edge → faces, edge → vertices. Vertices and edges lying on each other count once (two
    // tangent holes touch along a line that both bodies' pieces carry): welded by position,
    // edges by their ends and their middle point.
    let q = (b.size() * 1e-6).max(1e-9);
    let cell = |p: Vec3| ((p.x / q).round() as i64, (p.y / q).round() as i64, (p.z / q).round() as i64);
    let mut weld_v: HashMap<(i64, i64, i64), usize> = HashMap::new();
    let mut vix = |v: u32| -> Option<usize> {
        let p = Vec3::from(record.vertices.get(v as usize)?.point);
        let n = weld_v.len();
        Some(*weld_v.entry(cell(p)).or_insert(n))
    };
    let mut weld_e: HashMap<(usize, usize, (i64, i64, i64)), usize> = HashMap::new();
    let mut welded_faces: Vec<Vec<usize>> = Vec::new();
    let mut welded_ends: Vec<(usize, usize)> = Vec::new();
    // A record edge standing for each welded edge (for its points).
    let mut rep: Vec<u32> = Vec::new();
    for (ei, (e, between)) in record.edges.iter().zip(edge_faces(record)).enumerate() {
        let (Some(a), Some(z)) = (vix(e.vertices[0]), vix(e.vertices[1])) else { continue };
        let pts = edge_points(record, ei as u32);
        let mid = pts.get(2).copied().unwrap_or(Vec3::ZERO);
        let n = weld_e.len();
        let we = *weld_e.entry((a.min(z), a.max(z), cell(mid))).or_insert(n);
        if we == welded_faces.len() {
            welded_faces.push(Vec::new());
            welded_ends.push((a, z));
            rep.push(ei as u32);
        }
        if let Some(fs) = welded_faces.get_mut(we) {
            for f in between {
                if !fs.contains(&f) {
                    fs.push(f);
                }
            }
        }
    }
    let points = |we: usize| rep.get(we).map(|e| edge_points(record, *e)).unwrap_or_default();
    // Pieces of a face split on purpose count apart.
    let keep = b.split_keep();
    let split = |we: usize| !keep.is_empty() && on_split_line(&points(we), keep);
    let mut fp: Vec<usize> = (0..nf).collect();
    let union = |fp: &mut Vec<usize>, a: usize, b: usize| {
        let (ra, rb) = (find(fp, a), find(fp, b));
        if let Some(s) = fp.get_mut(ra) {
            *s = rb;
        }
    };
    for (we, fs) in welded_faces.iter().enumerate() {
        if split(we) {
            continue;
        }
        match fs[..] {
            [a, b] if faces.same(a, b) => union(&mut fp, a, b),
            // Two tangent holes touch along a line that both carry: there four faces meet, two
            // on each hole's surface. Each surface's two pieces are one face.
            _ if fs.len() > 2 && fs.len() <= 8 => {
                for (i, &a) in fs.iter().enumerate() {
                    for &b in fs.iter().skip(i + 1) {
                        if faces.surf(a).is_some() && faces.same(a, b) {
                            union(&mut fp, a, b);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let mut groups: BTreeMap<usize, usize> = BTreeMap::new();
    let mut face_types: BTreeMap<String, usize> = BTreeMap::new();
    for f in 0..nf {
        if is_deg(f) {
            continue;
        }
        let r = find(&mut fp, f);
        if groups.insert(r, f).is_none() {
            *face_types.entry(name(faces.surf(f)).into()).or_insert(0) += 1;
        }
    }
    // Remaining edges, keyed by merged face pair.
    let mut remaining: Vec<((usize, usize), (usize, usize))> = Vec::new(); // (verts, face pair)
    let mut pinches: Vec<Vec3> = Vec::new();
    for (we, fs) in welded_faces.iter().enumerate() {
        if fs.iter().any(|f| is_deg(*f)) {
            continue;
        }
        let gs: Vec<usize> = fs.iter().map(|f| find(&mut fp, *f)).collect();
        // A free-form face pinched to a point (a horn torus at its axis): a zero-length edge
        // inside one face. A degenerate loop is kept there (two edges and a vertex).
        let pts = points(we);
        if let (Some(g), Some(p0)) = (gs.first(), pts.first())
            && gs.iter().all(|x| x == g)
            && faces.surf(*g).is_none()
            && pts.iter().all(|p| p.dist(*p0) < tol * 10.0)
        {
            if !pinches.iter().any(|q: &Vec3| q.dist(*p0) < tol * 10.0) {
                pinches.push(*p0);
            }
            continue;
        }
        let pair = match gs[..] {
            [a, b] if a == b => continue,
            [a, b] => (a.min(b), a.max(b)),
            [a] => (a, a),
            _ => (usize::MAX, usize::MAX),
        };
        if let Some(v) = welded_ends.get(we) {
            remaining.push((*v, pair));
        }
    }
    // Vertex degree among remaining edges.
    let mut deg: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, ((a, b), _)) in remaining.iter().enumerate() {
        deg.entry(*a).or_default().push(i);
        if b != a {
            deg.entry(*b).or_default().push(i);
        }
    }
    let mut ep: Vec<usize> = (0..remaining.len()).collect();
    let mut merge_vertex: HashSet<usize> = HashSet::new();
    for (v, es) in &deg {
        if let [i, j] = es[..]
            && let (Some(a), Some(b)) = (remaining.get(i), remaining.get(j))
            && a.1 == b.1
        {
            union(&mut ep, i, j);
            merge_vertex.insert(*v);
        }
    }
    let mut edge_groups: BTreeMap<usize, bool> = BTreeMap::new(); // root → has a real end vertex
    for (i, ((a, b), _)) in remaining.iter().enumerate() {
        let r = find(&mut ep, i);
        *edge_groups.entry(r).or_insert(false) |= !merge_vertex.contains(a) || !merge_vertex.contains(b);
    }
    let real_vertices = deg.keys().filter(|v| !merge_vertex.contains(v)).count();
    let closed_loops = edge_groups.values().filter(|r| !**r).count();
    // A cone that reaches its apex has a degenerate edge and a vertex there (as other kernels
    // count them).
    let mut apexes = 0;
    for (root, f) in &groups {
        if let Some(Surf::Cone { v: apex, .. }) = faces.surf(*f) {
            let reaches = (0..nf).filter(|g| find(&mut fp, *g) == *root).any(|g| faces.vertices(g).iter().any(|p| p.dist(*apex) < tol * 10.0));
            if reaches {
                apexes += 1;
            }
        }
    }
    let pinch = pinches.len();
    Ok(TopoCounts {
        faces: groups.len(),
        edges: edge_groups.len() + apexes + 2 * pinch,
        vertices: real_vertices + closed_loops + apexes + pinch,
        face_types,
    })
}

/// A cylindrical face of a body near a point: where its axis is, which way, its radius, the
/// extent of the face along the axis (from the axis point), and whether it is a hole (the
/// material outside the cylinder).
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct CylinderFace {
    pub axis_point: Vec3,
    pub axis: UnitVec3,
    pub radius: f64,
    pub start: f64,
    pub end: f64,
    pub internal: bool,
}

/// A face's cylinder (its axis pointing the one way for every face of that cylinder), if it
/// lies on one.
fn cylinder_of(faces: &Faces, face: usize) -> Option<(UnitVec3, Vec3, f64, bool)> {
    let Some(Surf::Cylinder { o, a, r, convex }) = faces.surf(face) else { return None };
    let a = a.unit()?;
    let a = if a.x + a.y * 1e-3 + a.z * 1e-6 < 0.0 { -a } else { a };
    Some((a, *o, *r, !*convex))
}

/// Face `face` of a body another kernel holds as a cylinder, as [`cylinder_of`] reads a record's
/// (the same axis direction): the cylinder its kernel gives, its extent and side read from
/// `mesh`. `None` when the face is not a cylinder.
fn held_cylinder(b: &Body, mesh: &Mesh, face: u32) -> Option<CylinderFace> {
    let crate::FaceSurface::Cylinder { origin, axis, radius } = crate::face_surface(b, face as usize)? else { return None };
    let a = axis.vec();
    let axis = if a.x + a.y * 1e-3 + a.z * 1e-6 < 0.0 { (-a).unit()? } else { axis };
    Some(cylinder_extent(mesh, face, axis, origin, radius))
}

/// The cylinder at an indexed face bounded by circular rims normal to its axis.
pub fn cylinder_between_rims(b: &Body, face: usize) -> Option<CylinderFace> {
    let Surf::Cylinder { o, a, r, convex } = surf_of(b.record(), face)? else { return None };
    let axis = a.unit()?;
    let (mut start, mut end) = (f64::INFINITY, f64::NEG_INFINITY);
    for rim in crate::face_edge_indices(b, face).into_iter().filter_map(|edge| crate::edge_circle(b, edge)) {
        if axis.dot(rim.axis).abs() > 1.0 - 1e-9 {
            let along = (rim.center - o).dot(axis);
            start = start.min(along);
            end = end.max(along);
        }
    }
    (end > start).then_some(CylinderFace { axis_point: o, axis, radius: r, start, end, internal: !convex })
}

pub fn cylinder_face_at(b: &Body, p: Vec3) -> Option<CylinderFace> {
    let size = b.size();
    let tol = (size * 1e-3).max(1e-3);
    let mesh = b.mesh(&crate::display_tolerance(size)).ok()?;
    // Each face's distance from the point (its nearest triangle).
    let mut near: HashMap<u32, f64> = HashMap::new();
    for (t, f) in mesh.triangles.iter().zip(&mesh.tri_face) {
        let Some([a, bb, c]) = mesh.tri(t) else { continue };
        let d = solidcraft_geom::compare::closest_on_triangle(p, a, bb, c).dist(p);
        near.entry(*f).and_modify(|x| *x = x.min(d)).or_insert(d);
    }
    let nearest = near.values().copied().fold(f64::INFINITY, f64::min);
    if nearest > size * 0.05 {
        return None;
    }
    // A body another kernel holds: each face's cylinder as its kernel gives it, its side read
    // from the mesh's normals (`cylinder_extent`), reading no record.
    let held = b.held_body().is_some();
    let faces = (!held).then(|| Faces::new(b.record(), (size * 1e-4).max(1e-6) * 10.0));
    // The facets of a curved face lie off it by up to the mesh's tolerance, so the triangle
    // nearest a point on a hole's wall can be one of the face round its rim (they share the
    // rim's points; in a thin plate the wall is a few long facets). Of the faces within that
    // tolerance of the nearest, the point lies on the one whose own surface it is nearest (a
    // cylinder: within its extent; a planar face's triangles are already exact, so never score it
    // against its unbounded infinite plane).
    let mut candidates: Vec<(u32, f64)> = near.into_iter().filter(|(_, d)| *d <= nearest + tol).collect();
    candidates.sort_by_key(|(f, _)| *f);
    let eps = (size * 1e-12).max(1e-12);
    let mut best: Option<(f64, Option<CylinderFace>)> = None;
    for (face, d) in candidates {
        let cylinder = match &faces {
            Some(faces) => {
                cylinder_of(faces, face as usize).map(|(axis, o, r, internal)| CylinderFace { internal, ..cylinder_extent(&mesh, face, axis, o, r) })
            }
            None => held_cylinder(b, &mesh, face),
        };
        let (off, cyl) = match cylinder {
            Some(c) => (d.min(c.off(p)), Some(c)),
            None => (d, None),
        };
        if best.as_ref().is_none_or(|(bo, best_cyl)| off < *bo - eps || ((off - *bo).abs() <= eps && best_cyl.is_none() && cyl.is_some())) {
            best = Some((off, cyl));
        }
    }
    best?.1
}

/// Face `face` of a body as a cylinder: the axis and radius of its own surface, and its extent
/// along the axis and side read from `mesh` (the body's tessellation, whose faces are the
/// body's). `None` when the face is not part of a cylinder, or has no triangles.
pub fn cylinder_face(b: &Body, mesh: &Mesh, face: usize) -> Option<CylinderFace> {
    let crate::FaceSurface::Cylinder { origin, axis, radius } = crate::face_surface(b, face)? else { return None };
    let c = cylinder_extent(mesh, u32::try_from(face).ok()?, axis, origin, radius);
    (c.start.is_finite() && c.end.is_finite()).then_some(c)
}

/// Face `face` of a body as a cone from exact B-rep topology: its apex (`axis_point`), unit axis
/// into the cone (`axis`), extent along the axis (`start`, `end`), larger-end radius (`radius`),
/// side (`internal`), and half-angle in radians. `None` when the face is not a cone, is a mesh
/// body, has a degenerate angle, or has no boundary points.
pub fn cone_face(b: &Body, face: usize) -> Option<(CylinderFace, f64)> {
    if b.is_mesh() {
        return None;
    }
    let record = b.record();
    let Surf::Cone { v: apex, a, half: half_angle, convex } = surf_of(record, face)? else { return None };
    if !(half_angle.is_finite() && half_angle > 1e-6 && half_angle < std::f64::consts::FRAC_PI_2 - 1e-6) {
        return None;
    }
    let axis = a.unit()?;
    let cos_h = half_angle.cos();
    let tol = (b.size() * 1e-4).max(1e-3);
    let (mut start, mut end) = (f64::INFINITY, f64::NEG_INFINITY);
    let mut note = |s: f64| {
        if s.is_finite() {
            start = start.min(s);
            end = end.max(s);
        }
    };
    for edge in crate::face_edge_indices(b, face) {
        if let Some(ec) = crate::edge_circle(b, edge) {
            let s = ec.center.dist(apex);
            if (apex + axis * s).dist(ec.center) <= tol {
                note(s);
                continue;
            }
        }
        if let Some(e) = record.edges.get(edge)
            && let Ok(eval) = solidcraft_geom::brep::eval::CurveEval::new(e.parameters())
        {
            let [t0, t1] = e.interval;
            for k in 0..=4 {
                let t = t0 + (t1 - t0) * (f64::from(k) / 4.0);
                if let Some(p) = eval.point(t) {
                    note(p.dist(apex) * cos_h);
                }
            }
        }
    }
    if let Some(f) = record.faces.get(face) {
        for lp in &f.loops {
            match lp {
                Loop::Vertex { vertex } => {
                    if let Some(v) = record.vertices.get(*vertex as usize) {
                        note(Vec3::from(v.point).dist(apex) * cos_h);
                    }
                }
                Loop::Edges { edges } => {
                    for u in edges {
                        let Some(e) = record.edges.get(u.edge as usize) else { continue };
                        for v in e.vertices {
                            if let Some(v) = record.vertices.get(v as usize) {
                                note(Vec3::from(v.point).dist(apex) * cos_h);
                            }
                        }
                    }
                }
            }
        }
    }
    if !(start.is_finite() && end.is_finite() && end > 1e-9) {
        return None;
    }
    let radius = end * half_angle.tan();
    (radius.is_finite() && radius > 1e-9).then_some((CylinderFace { axis_point: apex, axis, radius, start, end, internal: !convex }, half_angle))
}

impl CylinderFace {
    /// How far `p` is from the face: off its cylinder, and past its ends along the axis.
    pub fn off(&self, p: Vec3) -> f64 {
        let v = p - self.axis_point;
        let along = v.dot(self.axis);
        ((v - self.axis * along).len() - self.radius).abs() + (self.start - along).max(along - self.end).max(0.0)
    }
}

/// Whether any of `b`'s material lies in the ring between radii `r_in` and `r_out` about the
/// face's axis, over `along` (an interval of the axis coordinate the face's `start` and `end`
/// are in): the exact intersection of the body with that ring, by an SMLib boolean.
///
/// A thread asks this past a face's end: a free end has nothing there (a cap, a chamfer the
/// groove runs out through), a shoulder, a head or a blind hole's bottom has.
pub fn material_in_ring(b: &Body, c: &CylinderFace, r_in: f64, r_out: f64, along: (f64, f64)) -> Result<bool> {
    use solidcore_record::{Loop2, Plane, Region2, Vec2};
    let (a0, a1) = along;
    if !(r_in >= 0.0 && r_out > r_in && a1 > a0 && r_out.is_finite() && a0.is_finite() && a1.is_finite()) {
        return Err(crate::KernelError::Invalid(format!("ring r {r_in}..{r_out} over {a0}..{a1}")));
    }
    let plane = Plane::from_normal(c.axis_point + c.axis * a0, *c.axis).ok_or_else(|| crate::KernelError::Invalid("ring axis".into()))?;
    // Circles started at the primitives' odd seam angle, off the frame's axes (as `cylinder`).
    let seam = crate::build::SEAM_ANGLE;
    let holes = if r_in > 0.0 { vec![Loop2::circle_from(Vec2::ZERO, r_in, seam).reversed()] } else { Vec::new() };
    let region = Region2 { outer: Loop2::circle_from(Vec2::ZERO, r_out, seam), holes };
    let ring = crate::extrude(&plane, &[region], 0.0, a1 - a0)?.pop().ok_or_else(|| crate::KernelError::Failed("ring".into()))?;
    Ok(crate::boolean(b, &ring, crate::BoolOp::Intersect)?.is_some())
}

/// The cylindrical face one of whose end circles is centred at `p` (a circle given by its
/// centre, where no face lies), the nearest when several are.
pub fn cylinder_end_at(b: &Body, p: Vec3) -> Option<CylinderFace> {
    let size = b.size();
    let tol = (size * 1e-3).max(1e-3);
    let mesh = b.mesh(&crate::MeshTolerance::chord(tol)).ok()?;
    let faces = Faces::new(b.record(), (size * 1e-4).max(1e-6) * 10.0);
    let mut best: Option<(f64, CylinderFace)> = None;
    for face in 0..b.record().faces.len() {
        let Some((axis, o, r, internal)) = cylinder_of(&faces, face) else { continue };
        let c = CylinderFace { internal, ..cylinder_extent(&mesh, u32::try_from(face).ok()?, axis, o, r) };
        let v = p - c.axis_point;
        let along = v.dot(c.axis);
        let off = (v - c.axis * along).len() + (along - c.start).abs().min((c.end - along).abs());
        if off <= tol && best.is_none_or(|(bo, _)| off < bo) {
            best = Some((off, c));
        }
    }
    best.map(|(_, c)| c)
}

/// The extent along its axis of a cylindrical face of a tessellated body, and its side as the
/// mesh's normals have it.
fn cylinder_extent(mesh: &Mesh, face: u32, axis: UnitVec3, ap: Vec3, r: f64) -> CylinderFace {
    let mut lo = f64::INFINITY;
    let mut hi = f64::NEG_INFINITY;
    let mut inward = 0.0;
    for (t, f) in mesh.triangles.iter().zip(&mesh.tri_face) {
        if *f != face {
            continue;
        }
        for k in t {
            let (Some(q), Some(n)) = (mesh.positions.get(*k as usize), mesh.normals.get(*k as usize)) else { continue };
            let s = (*q - ap).dot(axis);
            lo = lo.min(s);
            hi = hi.max(s);
            let radial = *q - ap - axis * s;
            inward += n.dot(radial);
        }
    }
    CylinderFace { axis_point: ap, axis, radius: r, start: lo, end: hi, internal: inward < 0.0 }
}
