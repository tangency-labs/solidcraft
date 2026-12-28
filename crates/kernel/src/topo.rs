//! Topology counts comparable with kernels that use periodic faces and closed edges.
//!
//! A body may hold a surface in several faces (a full cylinder as two half faces, a circle as two
//! arcs). Each face's surface is its own ([`crate::offset::surf_of`]: plane, cylinder, sphere,
//! cone, torus; free-form faces by their exact surface); adjacent faces on one surface
//! are merged, edges between merged faces disappear, and chains of edges through vertices that
//! only join two pieces of one edge are counted once.

use solidcraft_geom::prelude::*;
use solidcraft_math::det::DetMath;
use solidcraft_values::wire::Arr;
use std::cell::OnceCell;
use std::collections::{BTreeMap, HashMap, HashSet};

use serde::Serialize;
use solidcraft_geom::{Mesh, UnitVec3};
use solidcraft_values::Vec3;

use crate::Result;
use crate::body::Body;
use crate::heal::{edge_points, find, on_split_line};
use crate::offset::{Surf, surf_of};
use crate::topology::{BodyTopology, TopoLoop, Topology};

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

/// The faces of a body with their surfaces, for telling which lie on one surface. Each face's
/// surface is read the first time it is asked for.
struct Faces<'a> {
    body: &'a Body,
    brep: Option<&'a scx_brep::Brep>,
    topology: &'a Topology,
    surfs: Vec<OnceCell<Option<Surf>>>,
    points: Vec<OnceCell<Option<Vec3>>>,
    tol: f64,
    /// Whether the kernel gave no answer for an item asked for (a point or a face's exact
    /// surface that could not be read): what was worked out from these answers may differ once
    /// it gives one.
    missing: std::cell::Cell<bool>,
    /// [`Faces::same`]'s answer for each pair of faces asked: the walks of a whole edge ask it
    /// again at every end, and for two free-form faces each answer compares their surfaces
    /// (#7961: 1.6 s of a ball screw's first hover).
    same: std::cell::RefCell<HashMap<(usize, usize), bool>>,
}

#[cfg(test)]
std::thread_local! {
    /// [`Faces::same`]'s asks and the surface comparisons they made, on this thread (a test's).
    pub(crate) static SAME_COUNTS: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

impl<'a> Faces<'a> {
    /// Body `b`'s faces.
    fn of(b: &'a Body, tol: f64) -> Faces<'a> {
        let BodyTopology::Held(topology) = b.topology();
        Faces {
            body: b,
            brep: b.scx().ok(),
            topology,
            surfs: (0..topology.faces.len()).map(|_| OnceCell::new()).collect(),
            points: (0..topology.vertices).map(|_| OnceCell::new()).collect(),
            tol,
            missing: std::cell::Cell::new(false),
            same: Default::default(),
        }
    }

    /// Whether every item asked for so far was given, and the work was not stopped meanwhile
    /// (a pick cancelled mid-way, #30729 review): false once the kernel gave no answer for one.
    fn complete(&self) -> bool {
        !self.missing.get() && !crate::watch::stopped()
    }

    fn face_count(&self) -> usize {
        self.topology.faces.len()
    }

    fn edge_count(&self) -> usize {
        self.topology.edges.len()
    }

    fn vertex_count(&self) -> usize {
        self.topology.vertices
    }

    /// Edge `e`'s start and end vertices.
    fn edge_vertices(&self, e: usize) -> Option<[u32; 2]> {
        self.topology.edges.get(e).map(|e| e.vertices)
    }

    /// How many times loops use edge `e`.
    fn edge_use_count(&self, e: usize) -> usize {
        self.topology.edges.get(e).map_or(0, |e| e.uses.len())
    }

    /// The faces edge `e` separates: each once, in the order of its uses.
    fn edge_faces(&self, e: usize) -> Vec<usize> {
        BodyTopology::Held(self.topology).edge_faces(e)
    }

    /// Vertex `v`'s point.
    fn point(&self, v: u32) -> Option<Vec3> {
        let got = *self.points.get(v as usize)?.get_or_init(|| self.body.vertex_point(v as usize));
        self.missing.set(self.missing.get() || got.is_none());
        got
    }

    /// Face `f`'s loops in stored order.
    fn loops(&self, f: usize) -> Vec<TopoLoop> {
        self.topology.faces.get(f).cloned().unwrap_or_default()
    }

    /// Points along edge `e` ([`edge_points`]).
    fn edge_points(&self, e: usize) -> Vec<Vec3> {
        match (self.brep, self.body.edge_id(e)) {
            (Some(brep), Ok(id)) => edge_points(brep, id),
            _ => Vec::new(),
        }
    }

    /// The unit direction edge `e` leaves its end vertex `v` in ([`crate::blend::leaving`]).
    fn leaving(&self, e: usize, v: u32) -> Option<Vec3> {
        crate::blend::leaving(self.brep?, self.body.edge_id(e).ok()?, self.body.vertex_id(v as usize).ok()?)
    }

    /// The unit normal of face `f` at `p` (a point of it: a vertex or an edge's point), either
    /// way round: no side is asked ([`Body::face_normal_at`]). `None` where the kernel gives no
    /// normal there.
    fn normal_line(&self, f: usize, p: Vec3) -> Option<Vec3> {
        self.body.face_normal_at(f, p).ok().flatten().and_then(|n| n.normalized()).filter(|n| n.is_finite())
    }

    fn surf(&self, f: usize) -> Option<&Surf> {
        self.surfs.get(f)?.get_or_init(|| surf_of(self.body, f)).as_ref()
    }

    fn planar(&self, f: usize) -> bool {
        matches!(self.surf(f), Some(Surf::Plane { .. }))
    }

    /// Do faces `a` and `b` lie on one surface: the same analytic surface, or the very same
    /// free-form surface (pieces cut from one surface)? Worked out once per pair
    /// ([`Faces::same_uncached`]).
    fn same(&self, a: usize, b: usize) -> bool {
        #[cfg(test)]
        SAME_COUNTS.with(|c| c.set((c.get().0 + 1, c.get().1)));
        if let Some(&kept) = self.same.borrow().get(&(a, b)) {
            return kept;
        }
        let answer = self.same_uncached(a, b);
        self.same.borrow_mut().insert((a, b), answer);
        answer
    }

    fn same_uncached(&self, a: usize, b: usize) -> bool {
        #[cfg(test)]
        SAME_COUNTS.with(|c| c.set((c.get().0, c.get().1 + 1)));
        match (self.surf(a), self.surf(b)) {
            (Some(x), Some(y)) => x.same(y, self.tol),
            (None, None) => match (self.body.face_exact(a), self.body.face_exact(b)) {
                (Some(x), Some(y)) => x == y,
                _ => {
                    self.missing.set(true);
                    false
                }
            },
            _ => false,
        }
    }

    /// The vertices on face `f`'s loops.
    fn vertices(&self, f: usize) -> Vec<Vec3> {
        self.loops(f)
            .iter()
            .flat_map(|l| match l {
                TopoLoop::Edges(edges) => edges.iter().filter_map(|&(e, _)| self.edge_vertices(e as usize)).flatten().collect(),
                TopoLoop::Vertex(vertex) => vec![*vertex],
            })
            .filter_map(|v| self.point(v))
            .collect()
    }
}

/// How far apart two faces' surfaces may be and still be one surface, for [`seam_flags`],
/// [`whole_edge`] and [`merged_topology`]: the body's own resolution, so only truly coincident
/// surfaces are one (PF5227: two fillets whose cylinder axes are 0.02 mm apart meet at a real
/// crease, which a tolerance scaled by the body's size took for a seam).
fn surface_tol(b: &Body) -> f64 {
    // Without a kernel body there are no surfaces to compare, so no two faces are one.
    b.scx().map_or(0.0, |brep| brep.resolution().zone().mm())
}

/// Is edge `e` (separating `fs`, [`faces_of`]) a seam of a curved surface: between two pieces of
/// it, or where one face of it meets itself (a whole turn of a cylinder, its seam used twice)?
fn is_seam(faces: &Faces, e: usize, fs: &[usize]) -> bool {
    match *fs {
        [x, y] => !faces.planar(x) && faces.same(x, y),
        [x] => faces.edge_use_count(e) == 2 && !faces.planar(x),
        _ => false,
    }
}

/// Per edge (in `Body::edges` order): is it a seam of a curved surface, between two pieces of it
/// or where one face of it meets itself (a whole turn of a cylinder, its seam used twice)?
/// `mesh` is the body's tessellation, whose edges are the body's.
pub fn seam_flags(b: &Body, _mesh: &Mesh) -> Vec<bool> {
    let faces = Faces::of(b, surface_tol(b));
    (0..faces.edge_count()).map(|e| is_seam(&faces, e, &faces.edge_faces(e))).collect()
}

/// Pairs of distinct faces `(x, y)` that meet along a seam of one curved surface and not along an
/// authored Split Face line ([`Body::split_keep`]): e.g. the two pieces of a split cylinder half
/// that crosses the cylinder's own periodic seam. Reads exact geometry only.
pub fn seam_face_pairs(b: &Body) -> Vec<(usize, usize)> {
    let faces = Faces::of(b, surface_tol(b));
    let keep = b.split_keep();
    let mut pairs = Vec::new();
    for e in 0..faces.edge_count() {
        let fs = faces.edge_faces(e);
        if let [x, y] = fs.as_slice()
            && *x != *y
            && is_seam(&faces, e, &fs)
            && (keep.is_empty() || !on_split_line(&faces.edge_points(e), keep))
        {
            pairs.push((*x, *y));
        }
    }
    pairs
}

/// Most edges [`whole_edge`] gathers into one edge.
pub(crate) const MAX_PIECES: usize = 4096;

/// The edges (in `Body::edges` order, sorted, `edge` among them) that are one edge to the
/// user with `edge`: the pieces a seam of a curved surface cuts it into. A sphere cut by a slot
/// ends its seam on the slot's rim, so that rim's arc is two edges where its mirror image
/// is one (#16122). Two edges are one through a vertex they share when both lie between the same
/// two faces (or pieces of one curved surface, split only by seams), neither is a seam
/// ([`seam_flags`]), every other edge at the vertex is a seam (or there is none), and one runs
/// on into the other there, their exact curves' tangents within [`crate::smooth_edges::ANGLE`]
/// of one line. A real corner, two tangent arcs of different radii and an authored split (a
/// line Split Face made, even across a curved face) leave a non-seam edge or a turn at the
/// vertex, so they stay apart. Just `edge` for a seam, an index out of range or a mesh body.
/// Reads exact geometry only (scx's), never a mesh; each step scans the body's edges once. A
/// caller asking about many edges of one body (hover, a pick) reads them from
/// [`RunningOn::whole_edge`] instead, worked out once (#7961).
pub fn whole_edge(b: &Body, edge: usize) -> Vec<usize> {
    let faces = Faces::of(b, surface_tol(b));
    if edge >= faces.edge_count() {
        return vec![edge];
    }
    let keep = b.split_keep();
    if !gathers(&faces, keep, edge) {
        return vec![edge];
    }
    let f = &faces;
    let at = |v: u32| (0..f.edge_count()).filter(move |&i| f.edge_vertices(i).is_some_and(|vs| vs.contains(&v)));
    walk(edge, |a| faces.edge_vertices(a), |a, v| runs_on(&faces, keep, a, v, at(v), false))
}

/// The edges (in `Body::edges` order, sorted, `edge` among them) that are one free edge of a
/// sheet to the user with `edge`: the pieces a seam of its curved face cuts its rim into, as
/// [`whole_edge`] gathers the pieces of an edge between two faces. A loft through closed sections
/// has its seam where the first section starts, so a half of it cut off beside the seam has a rim
/// in two edges where the other half's is one (#27910). Two free edges are one through a vertex
/// they share when both lie on pieces of one curved surface, a seam ends there, every other edge
/// at the vertex is a seam, and one runs on into the other, their exact curves' tangents within
/// [`crate::smooth_edges::ANGLE`] of one line. A corner of the rim, a rim of a flat face and a
/// vertex an authored split ends on stay apart. Just `edge` for an edge that is not free, one that
/// closes on itself, an index out of range or a mesh body. Reads exact geometry only; each step
/// scans the body's edges once.
pub(crate) fn whole_rim(b: &Body, edge: usize) -> Vec<usize> {
    let faces = Faces::of(b, surface_tol(b));
    if edge >= faces.edge_count() || !is_rim_piece(&faces, edge) {
        return vec![edge];
    }
    let keep = b.split_keep();
    let f = &faces;
    let at = |v: u32| (0..f.edge_count()).filter(move |&i| f.edge_vertices(i).is_some_and(|vs| vs.contains(&v)));
    walk(edge, |a| faces.edge_vertices(a), |a, v| runs_on(&faces, keep, a, v, at(v), true))
}

/// The pieces one edge is to the user, from `edge`: each piece found, through each of its ends
/// (`ends_of`), the piece it runs on into there (`next`), at most [`MAX_PIECES`]; sorted. The walk
/// of [`whole_edge`], [`whole_rim`] and [`RunningOn::whole_edge`].
fn walk(edge: usize, ends_of: impl Fn(usize) -> Option<[u32; 2]>, mut next: impl FnMut(usize, u32) -> Option<usize>) -> Vec<usize> {
    let mut out = vec![edge];
    let mut k = 0;
    while let Some(&a) = out.get(k) {
        k += 1;
        let Some(ends) = ends_of(a) else { continue };
        for v in ends {
            if out.len() >= MAX_PIECES {
                break;
            }
            if let Some(next) = next(a, v)
                && !out.contains(&next)
            {
                out.push(next);
            }
        }
    }
    out.sort_unstable();
    out
}

/// The vertices, sorted, where one piece of an edge runs on into the next as
/// [`whole_edge`] joins them: inside the one edge the user sees, no corner of it, as where a
/// ball's seam ends on a slot's arc (#18508). Picks, vertex markers and an edge's snap points
/// leave them out ([`RunningOn`]), so a point is a vertex everywhere or nowhere. Reads exact
/// geometry only; each vertex is asked about the edges that end on it.
pub fn running_on_vertices(b: &Body) -> Vec<u32> {
    Joins::of(b).inside
}

/// What [`whole_edge`] reads of a body, worked out once for every record edge: whether each
/// gathers other pieces, its ends, and through each end the piece it runs on into
/// ([`runs_on`], asked only of an edge that can be a piece), with the vertices where one does
/// ([`running_on_vertices`]). The same questions [`whole_edge`] asks edge by edge, asked once,
/// so its answers read from here are its own (#7961: on an imported ball screw each hovered edge
/// read the whole record again, 1 to 1.6 s an edge).
#[derive(Clone, Debug, Default)]
struct Joins {
    gathers: Vec<bool>,
    ends: Vec<Option<[u32; 2]>>,
    next: Vec<[Option<usize>; 2]>,
    inside: Vec<u32>,
    /// Whether every item read for it was given ([`Faces::complete`]).
    complete: bool,
}

impl Joins {
    fn of(b: &Body) -> Self {
        let faces = Faces::of(b, surface_tol(b));
        let keep = b.split_keep();
        let n = faces.edge_count();
        let mut at: Vec<Vec<usize>> = vec![Vec::new(); faces.vertex_count()];
        for i in 0..n {
            for v in faces.edge_vertices(i).unwrap_or_default() {
                if let Some(edges) = at.get_mut(v as usize)
                    && !edges.contains(&i)
                {
                    edges.push(i);
                }
            }
        }
        let ends: Vec<Option<[u32; 2]>> = (0..n).map(|a| faces.edge_vertices(a)).collect();
        let gathers: Vec<bool> = (0..n).map(|a| gathers(&faces, keep, a)).collect();
        // the walk leaves only pieces (the edge asked about gathers, and runs_on hands on only
        // pieces), so only pieces are asked
        let next = (0..n)
            .zip(&ends)
            .map(|(a, e)| match *e {
                Some([s, t]) if is_piece(&faces, a, &faces.edge_faces(a)) => {
                    let from = |v: u32| runs_on(&faces, keep, a, v, at.get(v as usize).into_iter().flatten().copied(), false);
                    let first = from(s);
                    [first, if t == s { first } else { from(t) }]
                }
                _ => [None, None],
            })
            .collect();
        let mut joins = Self { gathers, ends, next, inside: Vec::new(), complete: faces.complete() };
        joins.inside = (0u32..)
            .zip(&at)
            .filter(|(v, edges)| {
                edges.len() >= 2 && edges.iter().any(|&a| joins.gathers.get(a).copied().unwrap_or(false) && joins.next_at(a, *v).is_some())
            })
            .map(|(v, _)| v)
            .collect();
        joins
    }

    /// The piece edge `a` runs on into through its end `v`.
    fn next_at(&self, a: usize, v: u32) -> Option<usize> {
        let [s, t] = (*self.ends.get(a)?)?;
        let [from_s, from_t] = *self.next.get(a)?;
        if v == s {
            from_s
        } else if v == t {
            from_t
        } else {
            None
        }
    }
}

/// Per edge, which of its ends (`[start, end]`, as `Edge::vertices`) are
/// [`running_on_vertices`]: where a pick or a vertex marker finds no vertex, though two pieces
/// of one edge end there. A display edge is the body's edge of its index, its polyline from
/// start to end.
#[derive(Clone, Debug, Default)]
pub struct RunningOn {
    ends: Vec<[bool; 2]>,
    joins: Joins,
}

impl RunningOn {
    /// Body `b`'s.
    pub fn of(b: &Body) -> Self {
        let joins = Joins::of(b);
        let topology = b.topology();
        let ends = (0..topology.edge_count()).map(|e| topology.edge_vertices(e).unwrap_or_default());
        Self { ends: ends.map(|vs| vs.map(|v| joins.inside.binary_search(&v).is_ok())).collect(), joins }
    }

    /// [`whole_edge`] of the body this was worked out for: the same pieces, read from the table
    /// instead of the record, so asking about many edges of one body reads it once (#7961).
    pub fn whole_edge(&self, edge: usize) -> Vec<usize> {
        if !self.joins.gathers.get(edge).copied().unwrap_or(false) {
            return vec![edge];
        }
        let ends = |a: usize| self.joins.ends.get(a).copied().flatten();
        walk(edge, ends, |a, v| self.joins.next_at(a, v))
    }

    /// Whether every surface, curve and point it was worked out from was read: false where a
    /// body another kernel holds gave no answer for one, so the table may differ once it does
    /// and is not to be kept (#30729 review).
    pub fn complete(&self) -> bool {
        self.joins.complete
    }

    /// Does edge `edge` run on into another piece of one edge at its start (`end` 0, its
    /// polyline's first point) or its end (1, the last)? No for an edge the body does not have.
    pub fn at(&self, edge: usize, end: usize) -> bool {
        self.ends.get(edge).and_then(|ends| ends.get(end)).copied().unwrap_or(false)
    }
}

/// Does [`whole_edge`] gather edge `a` with other pieces: a piece of a longer edge
/// ([`is_piece`]), not on a line a face was split along on purpose? No past the edges.
fn gathers(faces: &Faces, keep: &[Vec<Vec3>], a: usize) -> bool {
    a < faces.edge_count() && is_piece(faces, a, &faces.edge_faces(a)) && (keep.is_empty() || !on_split_line(&faces.edge_points(a), keep))
}

/// Can edge `e` (separating `fs`) be a piece of a longer edge: between two faces, not a seam?
fn is_piece(faces: &Faces, e: usize, fs: &[usize]) -> bool {
    fs.len() == 2 && faces.edge_vertices(e).is_some_and(|[s, t]| s != t) && !is_seam(faces, e, fs)
}

/// Can edge `e` be a piece of a longer free edge of a sheet: used by one face only, not closed
/// on itself?
fn is_rim_piece(faces: &Faces, e: usize) -> bool {
    faces.edge_use_count(e) == 1 && faces.edge_vertices(e).is_some_and(|[s, t]| s != t)
}

/// The edge that edge `a` runs on into through its end vertex `v`, as [`whole_edge`] joins them,
/// or with `rim` as [`whole_rim`] joins two free edges: only where a seam ends on `v`.
/// `keep` holds the lines faces were split along on purpose ([`Body::split_keep`]): an edge on
/// one is authored, never a seam. `at_v` holds the edges that end on `v` (more do no harm).
fn runs_on(faces: &Faces, keep: &[Vec<Vec3>], a: usize, v: u32, at_v: impl IntoIterator<Item = usize>, rim: bool) -> Option<usize> {
    faces.edge_vertices(a)?;
    let fa = faces.edge_faces(a);
    let mut next: Option<(usize, Vec<usize>)> = None;
    let mut seams = 0;
    for i in at_v {
        let Some(ends) = faces.edge_vertices(i) else { continue };
        if i == a || !ends.contains(&v) {
            continue;
        }
        let fo = faces.edge_faces(i);
        if is_seam(faces, i, &fo) && (keep.is_empty() || !on_split_line(&faces.edge_points(i), keep)) {
            seams += 1;
            continue;
        }
        // A second edge that is not a seam: a corner, a branch or an authored split.
        if next.is_some() || !(if rim { is_rim_piece(faces, i) } else { is_piece(faces, i, &fo) }) {
            return None;
        }
        next = Some((i, fo));
    }
    let (b, fb) = next?;
    // A rim's pieces are one edge only where a seam cut it: two free edges that meet alone are
    // the sides of a corner or two drawn curves.
    if rim && seams == 0 {
        return None;
    }
    // Defensive: in a manifold body the faces round `v` already put both edges between the same
    // two faces when every other edge there is a seam, so no body the kernel builds reaches this;
    // a damaged or imported body might.
    if !same_pair(faces, &fa, &fb) {
        return None;
    }
    // Defensive too: two smooth surfaces crossing each other meet along a smooth curve, so a turn
    // between two pieces of one face pair needs the surfaces to touch there (or a body whose
    // curves leave their surfaces); no body the kernel builds reaches it.
    let (da, db) = (faces.leaving(a, v)?, faces.leaving(b, v)?);
    if da.dot(db) > -crate::smooth_edges::ANGLE.det_cos() {
        return None;
    }
    // Two faces that touch at `v` but cross along the pieces, as two tubes meeting at a mitre are
    // tangent at the ends of its ellipse's minor axis, change there from a convex edge to a
    // concave one (or the crease closes up there): each side is an edge of its own to blend.
    (rim || !touches_only_at(faces, v, (a, fa.as_slice()), (b, fb.as_slice()))).then_some(b)
}

/// Do the faces at vertex `v` touch there (their exact normals within
/// [`crate::smooth_edges::ANGLE`] of one line) while crossing at the middle of edge `a` or of `b`,
/// each between the two faces given with it? No where a normal cannot be found.
fn touches_only_at(faces: &Faces, v: u32, (a, fa): (usize, &[usize]), (b, fb): (usize, &[usize])) -> bool {
    let cos = crate::smooth_edges::ANGLE.det_cos();
    let parallel = |fs: &[usize], p: Vec3| match *fs {
        [f0, f1] => Some(faces.normal_line(f0, p)?.dot(faces.normal_line(f1, p)?).abs() >= cos),
        _ => None,
    };
    let Some(p) = faces.point(v) else { return false };
    if parallel(fa, p) != Some(true) {
        return false;
    }
    let crosses = |e: usize, fs: &[usize]| faces.edge_points(e).get(2).and_then(|&m| parallel(fs, m)) == Some(false);
    crosses(a, fa) || crosses(b, fb)
}

/// Do two edges' faces (two each) lie on the same two faces: each the same face, or a piece of
/// the same curved surface (a surface the body holds in several faces, split only by seams)?
/// Two free edges (one face each): do they lie on pieces of one curved surface?
fn same_pair(faces: &Faces, a: &[usize], b: &[usize]) -> bool {
    let one = |x: usize, y: usize| x == y || (!faces.planar(x) && faces.same(x, y));
    match (a, b) {
        ([a0, a1], [b0, b1]) => (one(*a0, *b0) && one(*a1, *b1)) || (one(*a0, *b1) && one(*a1, *b0)),
        ([a0], [b0]) => !faces.planar(*a0) && one(*a0, *b0),
        _ => false,
    }
}

/// The exact area of face `f` ([`Body::face_area`]); infinite when the kernel cannot tell, so
/// such a face is counted rather than dropped.
fn face_area_exact(b: &Body, f: usize) -> f64 {
    b.face_area(f).ok().flatten().unwrap_or(f64::INFINITY)
}

/// The area of the polygon through face `f`'s vertices: cheap, and a face whose corners span
/// an area is no zero-area face, so only the others need [`face_area_exact`].
fn polygon_area(faces: &Faces, f: usize) -> f64 {
    let mut total = 0.0;
    for lp in faces.loops(f) {
        let TopoLoop::Edges(edges) = lp else { continue };
        let mut pts: Vec<Vec3> = Vec::new();
        for (e, forward) in edges {
            let Some([start, end]) = faces.edge_vertices(e as usize) else { continue };
            if let Some(p) = faces.point(if forward { start } else { end }) {
                pts.push(p);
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
/// Tolerances come from the body's own modelling tolerance (never a fraction of its overall
/// bounding-box size), so small features on large parts keep their faces, edges and vertices
/// (#35280).
pub fn merged_topology(b: &Body) -> Result<TopoCounts> {
    let body_tol = b.tolerance().max(1e-9);
    let faces = Faces::of(b, body_tol);
    let nf = faces.face_count();
    let tiny = (body_tol * 1e-3).min(1e-9).det_powi(2);
    let degenerate: Vec<bool> = (0..nf).map(|f| polygon_area(&faces, f) < tiny && face_area_exact(b, f) < tiny).collect();
    let is_deg = |f: usize| degenerate.get(f).copied().unwrap_or(false);

    // Edge → faces, edge → vertices. Vertices and edges lying on each other count once (two
    // tangent holes touch along a line that both bodies' pieces carry): welded by position,
    // edges by their ends and their middle point. Never weld coarser than a quarter of the
    // shortest open edge, and anchor the grid at a body vertex so parts far from the origin keep
    // precision.
    let mut min_edge = f64::INFINITY;
    let mut origin: Option<Vec3> = None;
    for ei in 0..faces.edge_count() {
        let Some([start, end]) = faces.edge_vertices(ei) else { continue };
        let (Some(ps), Some(pe)) = (faces.point(start), faces.point(end)) else { continue };
        if origin.is_none() && ps.is_finite() {
            origin = Some(ps);
        }
        if start != end {
            let d = ps.dist(pe);
            if d.is_finite() && d > 0.0 && d < min_edge {
                min_edge = d;
            }
        }
    }
    let origin = origin.unwrap_or(Vec3::ZERO);
    let q = body_tol.min(min_edge * 0.25).max(1e-9);
    let cell = |p: Vec3| {
        let d = p - origin;
        ((d.x / q).round() as i64, (d.y / q).round() as i64, (d.z / q).round() as i64)
    };
    let mut weld_v: HashMap<(i64, i64, i64), usize> = HashMap::new();
    let mut vix = |v: u32| -> Option<usize> {
        let p = faces.point(v)?;
        let n = weld_v.len();
        Some(*weld_v.entry(cell(p)).or_insert(n))
    };
    let mut weld_e: HashMap<(usize, usize, (i64, i64, i64)), usize> = HashMap::new();
    let mut welded_faces: Vec<Vec<usize>> = Vec::new();
    let mut welded_ends: Vec<(usize, usize)> = Vec::new();
    // An edge standing for each welded edge (for its points).
    let mut rep: Vec<usize> = Vec::new();
    for ei in 0..faces.edge_count() {
        let between = faces.edge_faces(ei);
        let Some([start, end]) = faces.edge_vertices(ei) else { continue };
        let (Some(a), Some(z)) = (vix(start), vix(end)) else { continue };
        let pts = faces.edge_points(ei);
        let mid = pts.get(2).copied().unwrap_or(Vec3::ZERO);
        let n = weld_e.len();
        let we = *weld_e.entry((a.min(z), a.max(z), cell(mid))).or_insert(n);
        if we == welded_faces.len() {
            welded_faces.push(Vec::new());
            welded_ends.push((a, z));
            rep.push(ei);
        }
        if let Some(fs) = welded_faces.get_mut(we) {
            for f in between {
                if !fs.contains(&f) {
                    fs.push(f);
                }
            }
        }
    }
    let points = |we: usize| rep.get(we).map(|e| faces.edge_points(*e)).unwrap_or_default();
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
            && pts.iter().all(|p| p.dist(*p0) < body_tol)
        {
            if !pinches.iter().any(|q: &Vec3| q.dist(*p0) < body_tol) {
                pinches.push(*p0);
            }
            continue;
        }
        // scx closes an analytic face at a pole or an apex with a zero-length edge there (a
        // sphere's two poles, a cone's apex): no edge to the eye. The pole stays a vertex where
        // the seam reaches it; a cone's apex is counted below.
        if let (Some(g), Some(p0)) = (gs.first(), pts.first())
            && gs.iter().all(|x| x == g)
            && faces.surf(*g).is_some()
            && welded_ends.get(we).is_some_and(|(a, z)| a == z)
            && pts.iter().all(|p| p.dist(*p0) < body_tol)
        {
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
            let reaches = (0..nf).filter(|g| find(&mut fp, *g) == *root).any(|g| faces.vertices(g).iter().any(|p| p.dist(*apex) < body_tol));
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
#[serde_with::serde_as]
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct CylinderFace {
    #[serde_as(as = "Arr")]
    pub axis_point: Vec3,
    pub axis: UnitVec3,
    pub radius: f64,
    pub start: f64,
    pub end: f64,
    pub internal: bool,
}

/// The cone a thread's end already runs out into (a hole's countersink, a shaft's chamfer made by
/// another feature), found from the end's crest circle ([`end_opening`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EndOpening {
    /// How far out along the axis from the end's plane the cone's outer rim lies.
    pub rise: f64,
    /// The outer rim's radius.
    pub rim_radius: f64,
    /// How fast the cone's radius changes along the axis: the tangent of its angle to it.
    pub slope: f64,
    /// Where the outer rim lies on a flat face square to the axis with air beyond it: the radius
    /// that face stays flat out to, by its coaxial circles beyond the rim only (a straight edge or
    /// a step wall nearer the axis is not seen; `f64::INFINITY` for a free end). `None` where it
    /// does not (the part goes on past the rim, the face is slanted or curved, or another cone
    /// follows).
    pub flat_to: Option<f64>,
}

/// Where a thread on a body's cylinder `cyl` ([`cylinder_face_at`]) starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CylinderStart {
    /// Round the axis: the y axis of the frame the cylinder was built on, square to the axis.
    pub across: Vec3,
    /// Along the axis: the frame's own axis, the way the cylinder was built, points against
    /// `cyl.axis`. [`cylinder_face_at`] reads every cylinder with its axis pointing one way, so a
    /// part turned end over end reads its cylinder the other way round.
    pub reversed: bool,
}

/// A face's cylinder (its axis pointing the one way for every face of that cylinder), if it
/// lies on one.
fn cylinder_of(faces: &Faces, face: usize) -> Option<(UnitVec3, Vec3, f64, bool)> {
    let Some(Surf::Cylinder { o, a, r, convex }) = faces.surf(face) else { return None };
    let a = a.unit()?;
    let a = if a.x + a.y * 1e-3 + a.z * 1e-6 < 0.0 { -a } else { a };
    Some((a, *o, *r, !*convex))
}

/// The cylinder at an indexed face bounded by circular rims normal to its axis.
pub fn cylinder_between_rims(b: &Body, face: usize) -> Option<CylinderFace> {
    let Surf::Cylinder { o, a, r, convex } = *Faces::of(b, 0.0).surf(face)? else { return None };
    let axis = a.unit()?;
    let (mut start, mut end) = (f64::INFINITY, f64::NEG_INFINITY);
    for rim in crate::surface_kind::face_edge_indices(b, face).into_iter().filter_map(|edge| crate::surface_kind::edge_circle(b, edge)) {
        if axis.dot(rim.axis).abs() > 1.0 - 1e-9 {
            let along = (rim.center - o).dot(axis);
            start = start.min(along);
            end = end.max(along);
        }
    }
    (end > start).then_some(CylinderFace { axis_point: o, axis, radius: r, start, end, internal: !convex })
}

/// The face of body `b` at point `p` when it lies on a cylinder, as that cylinder: of the faces
/// nearest `p` (each by its exact distance, `None` past a twentieth of the body's size), the one
/// whose own surface `p` lies nearest (a cylinder's within its extent), a cylinder winning a tie.
pub fn cylinder_face_at(b: &Body, p: Vec3) -> Option<CylinderFace> {
    let size = b.size();
    let tol = (size * 1e-3).max(1e-3);
    let reach = size * 0.05;
    let near = b.face_distances_near(p, reach + tol).ok()?;
    let nearest = near.iter().map(|(_, d)| *d).fold(f64::INFINITY, f64::min);
    if nearest > reach {
        return None;
    }
    let faces = Faces::of(b, (size * 1e-4).max(1e-6) * 10.0);
    // A point on a hole's rim is as near the face round the rim as the wall: of the faces within
    // a pick's tolerance of the nearest, the point lies on the one whose own surface it is nearest
    // (a cylinder: within its extent), a cylinder winning a tie.
    let candidates: Vec<(usize, f64)> = near.into_iter().filter(|(_, d)| *d <= nearest + tol).collect();
    let eps = (size * 1e-12).max(1e-12);
    let mut best: Option<(f64, Option<CylinderFace>)> = None;
    for (face, d) in candidates {
        let cylinder = cylinder_of(&faces, face).and_then(|(axis, o, r, internal)| cylinder_extent(b, face, axis, o, r, internal));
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

/// Face `face` of a body as a cylinder in its surface frame: its extent along the axis from its
/// rim's exact curves and its side from the surface's. `None` for a mesh body, when the face is
/// not part of a cylinder or has no rim, and once the work is cancelled.
pub fn cylinder_face(b: &Body, face: usize) -> Option<CylinderFace> {
    if b.is_mesh() || crate::watch::cancelled() {
        return None;
    }
    let crate::FaceSurface::Cylinder { origin, axis, radius } = crate::face_surface(b, face)? else { return None };
    let internal = match surf_of(b, face)? {
        Surf::Cylinder { convex, .. } => !convex,
        _ => return None,
    };
    let c = cylinder_extent(b, face, axis, origin, radius, internal)?;
    (c.start.is_finite() && c.end.is_finite() && c.start < c.end && !crate::watch::cancelled()).then_some(c)
}

/// Where a thread on `cyl`, the cylinder `b` has at `p` ([`cylinder_face_at`]), starts: round the
/// axis on the y axis of the frame the cylinder was built on, and along it from the end that
/// frame's axis starts at. A cylinder's record frame has its x axis where the circle it was made
/// from starts, and so its seam: that circle's plane turned by the angle `seam` gives for the face
/// (by its index in `b`), [`crate::SEAM_ANGLE`] for a cylinder primitive, 0 for a circle starting on its
/// plane's x axis. Turned back by it ([`y_turned_back`]), it is the frame of
/// that plane again, exactly across its y axis when it lies on the world axes. It moves and turns
/// with the body: a thread started from it lands at the same place on the part however the part is
/// placed (#16875). The face is the nearest face of `cyl`'s cylinder (its radius, on its axis) by
/// exact distance, within the reach [`cylinder_face_at`] takes (5 % of the body's size), so
/// another cylinder of the same radius that meets it at an edge is never taken. `None` for a mesh
/// body, where no such cylinder of the record lies (one held as a spline, or by another kernel),
/// or where `seam` does not know the face's.
pub fn cylinder_start_at(b: &Body, p: Vec3, cyl: &CylinderFace, seam: impl Fn(usize) -> Option<f64>) -> Option<CylinderStart> {
    if b.is_mesh() {
        return None;
    }
    let (point, axis) = (<[f64; 3]>::from(cyl.axis_point), <[f64; 3]>::from(*cyl.axis));
    // Off the axis by more than a rounding: another cylinder.
    let off_axis = (b.size() * 1e-6).max(1e-9);
    let near = b.faces_within(p, b.size() * 0.05).ok()?;
    let brep = b.scx().ok()?;
    let (_, face, x, y, reversed) = near
        .into_iter()
        .filter_map(|(face, d)| match brep.face(b.face_id(face).ok()?)?.surface() {
            scx_surface::Surface::Cylinder(c) if (c.radius().mm() - cyl.radius).abs() <= 1e-9 * (1.0 + cyl.radius) => {
                let fr = c.frame();
                let arr = |v: &scx_num::vector3d::Vec3| [v.x, v.y, v.z];
                let (o, fx, fy) = (fr.origin(), arr(&fr.x()), arr(&fr.y()));
                let reversed = frame_on_axis([o.x, o.y, o.z], fx, fy, point, axis, off_axis)?;
                Some((d, face, fx, fy, reversed))
            }
            _ => None,
        })
        .min_by(|a, c| a.0.total_cmp(&c.0))?;
    let across = y_turned_back(x, y, seam(face)?);
    Some(CylinderStart { across: Vec3::from(across), reversed })
}

/// The y axis of the frame that, turned by the angle `u` about its normal, gives the unit frame
/// `x`, `y`: `sin u x + cos u y` (main's `cad_geom::cylinder::y_turned_back`). A frame turned from
/// the axes `a`, `b` is `x = cos u a + sin u b`, `y = -sin u a + cos u b`; turned back with the
/// same `sin u` and `cos u`, the terms that cancel are the same floating-point products, so a frame
/// turned from world axes comes back to them exactly across them, and within a rounding of unit
/// length along them.
fn y_turned_back(x: [f64; 3], y: [f64; 3], u: f64) -> [f64; 3] {
    let (s, c) = solidcraft_math::det::sin_cos(u);
    std::array::from_fn(|i| x[i] * s + y[i] * c)
}

/// Whether the cylinder built on the unit frame `origin`, `x`, `y` (its axis `x × y`) lies on the
/// line through `point` along the unit `axis`, and which way its own axis points along that line:
/// `Some(false)` along `axis`, `Some(true)` against it. `None` when its axis is turned off the
/// line's (by more than about 4.5e-5 rad), or its origin lies further than `off` from the line
/// (main's `cad_geom::cylinder::frame_on_axis`).
fn frame_on_axis(origin: [f64; 3], x: [f64; 3], y: [f64; 3], point: [f64; 3], axis: [f64; 3], off: f64) -> Option<bool> {
    use solidcraft_math::vector::{cross, dot, length_squared};
    let along = dot(cross(x, y), axis);
    let o: [f64; 3] = std::array::from_fn(|i| origin[i] - point[i]);
    let on_axis = dot(o, axis);
    let across: [f64; 3] = std::array::from_fn(|i| o[i] - axis[i] * on_axis);
    // Not finite: not on it.
    let on = along.abs() >= 1.0 - 1e-9 && length_squared(across) <= off * off;
    on.then_some(along < 0.0)
}

/// A cylindrical face's extent and side from its exact B-rep, without tessellation.
pub fn exact_cylinder_face(b: &Body, face: usize) -> Option<CylinderFace> {
    if b.is_mesh() {
        return None;
    }
    let (axis, o, r, internal) = cylinder_of(&Faces::of(b, 0.0), face)?;
    let c = cylinder_extent(b, face, axis, o, r, internal)?;
    (c.start.is_finite() && c.end.is_finite() && c.start < c.end).then_some(c)
}

/// Face `face` of a body as a cone from exact B-rep topology: its apex (`axis_point`), unit axis
/// into the cone (`axis`), extent along the axis (`start`, `end`), larger-end radius (`radius`),
/// side (`internal`), and half-angle in radians. `None` when the face is not a cone, is a mesh
/// body, has a degenerate angle, or has no boundary points.
pub fn cone_face(b: &Body, face: usize) -> Option<(CylinderFace, f64)> {
    if b.is_mesh() {
        return None;
    }
    let Surf::Cone { v: apex, a, half: half_angle, convex } = surf_of(b, face)? else { return None };
    if !(half_angle.is_finite() && half_angle > 1e-6 && half_angle < std::f64::consts::FRAC_PI_2 - 1e-6) {
        return None;
    }
    let axis = a.unit()?;
    let cos_h = half_angle.det_cos();
    let tol = (b.size() * 1e-4).max(1e-3);
    let (mut start, mut end) = (f64::INFINITY, f64::NEG_INFINITY);
    let mut note = |s: f64| {
        if s.is_finite() {
            start = start.min(s);
            end = end.max(s);
        }
    };
    for edge in crate::surface_kind::face_edge_indices(b, face) {
        if let Some(ec) = crate::surface_kind::edge_circle(b, edge) {
            let s = ec.center.dist(apex);
            if (apex + axis * s).dist(ec.center) <= tol {
                note(s);
                continue;
            }
        }
        if let Some(curve) = b.edge_curve(edge) {
            let [t0, t1] = curve.interval();
            for k in 0..=4 {
                let t = t0 + (t1 - t0) * (f64::from(k) / 4.0);
                if let Some(p) = curve.point(t) {
                    note(p.dist(apex) * cos_h);
                }
            }
        }
    }
    let faces = Faces::of(b, 0.0);
    for p in faces.vertices(face) {
        note(p.dist(apex) * cos_h);
    }
    if !(start.is_finite() && end.is_finite() && end > 1e-9) {
        return None;
    }
    let radius = end * half_angle.det_tan();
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
/// are in): the exact intersection of the body with that ring, by an scx boolean.
///
/// A thread asks this past a face's end: a free end has nothing there (a cap, a chamfer the
/// groove runs out through), a shoulder, a head or a blind hole's bottom has.
pub fn material_in_ring(b: &Body, c: &CylinderFace, r_in: f64, r_out: f64, along: (f64, f64)) -> Result<bool> {
    use solidcraft_values::{Loop2, Plane, Region2, Vec2};
    let (a0, a1) = along;
    if !(r_in >= 0.0 && r_out > r_in && a1 > a0 && r_out.is_finite() && a0.is_finite() && a1.is_finite()) {
        return Err(crate::KernelError::Invalid(format!("ring r {r_in}..{r_out} over {a0}..{a1}")));
    }
    let plane = Plane::from_normal(c.axis_point + c.axis * a0, *c.axis).ok_or_else(|| crate::KernelError::Invalid("ring axis".into()))?;
    // Circles started at the primitives' odd seam angle, off the frame's axes (as `cylinder`).
    let seam = crate::build::SEAM_ANGLE;
    let holes = if r_in > 0.0 { vec![Loop2::circle_from(Vec2::ZERO, r_in, seam).reversed()] } else { Vec::new() };
    let region = Region2 { outer: Loop2::circle_from(Vec2::ZERO, r_out, seam), holes };
    let stopped = || crate::watch::cancelled() || crate::stop::current().is_some_and(|stop| stop.is_stopped());
    if stopped() {
        return Err(crate::watch::cancelled_error("ring"));
    }
    // The ring is made first, so one the kernel refuses is refused wherever it lies. Only a
    // conservative solid box can rule out material, never a display mesh.
    let ring = crate::extrude(&plane, &[region], 0.0, a1 - a0)?.pop().ok_or_else(|| crate::KernelError::Failed("ring".into()))?;
    if !b.is_mesh()
        && let Ok((bb, _)) = b.conservative_bounds()
    {
        let [lo, hi] = solidcraft_math::vec_geom::span_along(bb.min, bb.max, plane.origin, plane.normal());
        // Leave more than both tolerance zones (including the ring's 2e-5 mm) and projection
        // roundoff. Close calls, including a touching cap, take the boolean.
        let scale = bb.min.len() + bb.max.len() + plane.origin.len() + r_out + (a1 - a0);
        let gap = 4.0 * (b.tolerance().abs() + 2e-5) + 128.0 * f64::EPSILON * scale;
        if lo.is_finite() && hi.is_finite() && (hi < -gap || lo > a1 - a0 + gap) {
            return Ok(false);
        }
    }
    Ok(crate::boolean(b, &ring, crate::BoolOp::Intersect)?.is_some())
}

/// The cone a thread's end runs out into ([`EndOpening`]): a cone about the
/// axis through `centre` along `axis` (the way out of the part) that goes all the way round the
/// crest's circle of `radius` at `centre` with one rim, the other rim further out along the axis,
/// wider in a `bore`, narrower on a shaft. The matches are within a millionth of the radius. A
/// cone that covers only part of the circle (the rest milled flat, say) is none. Its outer rim
/// lies on a flat face when it too goes all the way round and the one other face along it is a
/// plane square to the axis facing out along it (with air beyond it); that face stays flat out
/// to the radius of the coaxial circle bounding it further out (a counterbore's wall), or
/// without limit when it has none (the end of the part).
pub fn end_opening(b: &Body, centre: Vec3, axis: Vec3, radius: f64, bore: bool) -> Option<EndOpening> {
    use std::f64::consts::TAU;
    if b.is_mesh() || !(centre.is_finite() && axis.is_finite() && radius.is_finite() && radius > 0.0) || crate::watch::cancelled() {
        return None;
    }
    let k = axis.unit()?;
    // How far a rim's circles may lie off it: the body's own tolerance, or the fit of the pieces a
    // boolean leaves a rim in (a seam can leave one a few 1e-5 mm off its circle), by the face's
    // radius and not the part's size.
    let tol = b.tolerance().max(radius * 1e-4).max(1e-6);
    // whether circle pieces of radius `r` span the whole way round. An arc of up to 4 `tol` may be
    // missing (about 0.001 mm on an M5 hole), so on a coarse imported body (`tol` 0.05 mm) a slot
    // narrower than about 0.2 mm through the cone still counts as the whole way round.
    let full = |spans: f64, r: f64| spans >= TAU - 1e-6 - 4.0 * tol / r;
    let parallel = |a: Vec3| solidcraft_math::vector::directions_aligned(a.into(), (*k).into(), 1.0 - 1e-9, true);
    let along = |p: Vec3| solidcraft_math::vector::distance_along(p.into(), centre.into(), (*k).into());
    let on_axis = |p: Vec3| p.dist(centre + *k * along(p)) <= tol;
    // a circle square to the axis about it: how far along it lies, its radius, the angle it spans
    let ring = |e: usize| {
        crate::surface_kind::edge_circle(b, e).filter(|c| parallel(*c.axis) && on_axis(c.center)).map(|c| (along(c.center), c.radius, c.angle))
    };
    // the angle the edges `of` span in the circle `at` along the axis of `r` radius, and the edges
    let circle_at = |of: &[usize], at: f64, r: f64| -> (f64, Vec<usize>) {
        let found: Vec<(usize, f64)> = of
            .iter()
            .filter_map(|&e| ring(e).filter(|&(u, rr, _)| (u - at).abs() <= tol && (rr - r).abs() <= tol).map(|(_, _, angle)| (e, angle)))
            .collect();
        (found.iter().map(|f| f.1).sum(), found.into_iter().map(|f| f.0).collect())
    };
    for face in 0..b.face_count() {
        // cheap first: only a cone about this axis is read further
        let Some(crate::FaceSurface::Cone { apex, axis: cone_axis, half_angle }) = crate::face_surface(b, face) else { continue };
        if !parallel(*cone_axis) || !on_axis(apex) {
            continue;
        }
        let Some((cone, half)) = crate::cone_face(b, face) else { continue };
        let rim = |s: f64| (along(cone.axis_point + *cone.axis * s), s * half.det_tan());
        let rims = [rim(cone.start), rim(cone.end)];
        for (here, far) in [(rims[0], rims[1]), (rims[1], rims[0])] {
            let opens = if bore { far.1 > here.1 + tol } else { far.1 < here.1 - tol };
            if here.0.abs() > tol || (here.1 - radius).abs() > tol || far.0 <= tol || !opens {
                continue;
            }
            // the faces of this one cone (a cone may be held as several faces, split along its
            // seam), and their edges
            let same: Vec<usize> = (0..b.face_count())
                .filter(|&g| {
                    matches!(crate::face_surface(b, g), Some(crate::FaceSurface::Cone { apex: a, axis: x, half_angle: h })
                        if parallel(*x) && on_axis(a) && (h - half_angle).abs() < 1e-9 && (along(a) - along(apex)).abs() <= tol)
                })
                .collect();
            let mut edges: Vec<usize> = same.iter().flat_map(|&g| crate::surface_kind::face_edge_indices(b, g)).collect();
            edges.sort_unstable();
            edges.dedup();
            // the whole way round the crest's circle
            if !full(circle_at(&edges, here.0, here.1).0, here.1) {
                continue;
            }
            let (rise, rim_radius) = far;
            let slope = (far.1 - here.1).abs() / rise;
            // the outer rim's edges, and the faces other than the cone's along them
            let flat_to = (|| {
                let (spans, outer) = circle_at(&edges, rise, rim_radius);
                if !full(spans, rim_radius) {
                    return None;
                }
                let mut flats: Vec<usize> = Vec::new();
                for &edge in &outer {
                    let mut beside =
                        (0..b.face_count()).filter(|&g| !same.contains(&g) && crate::surface_kind::face_edge_indices(b, g).contains(&edge));
                    let g = beside.next().filter(|_| beside.next().is_none())?;
                    if !flats.contains(&g) {
                        flats.push(g);
                    }
                }
                // out to the coaxial circle bounding them further out, if any
                let mut reach = f64::INFINITY;
                for &flat in &flats {
                    let crate::FaceSurface::Plane { normal, point } = crate::face_surface(b, flat)? else { return None };
                    if !(parallel(*normal)
                        && solidcraft_math::vector::directions_aligned((*normal).into(), (*k).into(), 0.0, false)
                        && (along(point) - rise).abs() <= tol)
                    {
                        return None;
                    }
                    for other in crate::surface_kind::face_edge_indices(b, flat) {
                        if let Some((_, r, _)) = ring(other).filter(|&(u, r, _)| (u - rise).abs() <= tol && r > rim_radius + tol) {
                            reach = reach.min(r);
                        }
                    }
                }
                (!flats.is_empty()).then_some(reach)
            })();
            return Some(EndOpening { rise, rim_radius, slope, flat_to });
        }
    }
    None
}

/// The cylindrical face whose axial end is centred at `p`, the nearest when several are.
/// The ends are the extrema of the face's trimmed boundary projected onto the cylinder axis.
/// `None` once the work is cancelled.
pub fn cylinder_end_at(b: &Body, p: Vec3) -> Option<CylinderFace> {
    if b.is_mesh() || !p.is_finite() || crate::watch::cancelled() {
        return None;
    }
    let size = b.size();
    let tol = (size * 1e-3).max(1e-3);
    let faces = Faces::of(b, (size * 1e-4).max(1e-6) * 10.0);
    let mut best: Option<(f64, CylinderFace)> = None;
    for face in 0..faces.face_count() {
        if crate::watch::cancelled() {
            return None;
        }
        let Some((axis, o, r, internal)) = cylinder_of(&faces, face) else { continue };
        let Some(c) = cylinder_extent(b, face, axis, o, r, internal) else { continue };
        let v = p - c.axis_point;
        let along = v.dot(c.axis);
        let off = (v - c.axis * along).len() + (along - c.start).abs().min((c.end - along).abs());
        if off <= tol && best.is_none_or(|(bo, _)| off < bo) {
            best = Some((off, c));
        }
    }
    best.map(|(_, c)| c).filter(|_| !crate::watch::cancelled())
}

/// Face `face` of `b`, on the cylinder about `axis` through `ap` of radius `r`, as that cylinder:
/// its extent along the axis is its boundary's, read by `scx_bodyq::cylinder_extent` on the
/// exact curves to within the body's resolution (the pin's certified `cylinder_face`; scx
/// PF4754, TPX1), measured here from `ap` along `axis`. A face with material on both sides or
/// neither (a sheet's), which scx refuses as having no material side, is read at points on its
/// rim edges' exact curves, a hundredth of the display chord apart, as before. `None` for a
/// face with no extent.
fn cylinder_extent(b: &Body, face: usize, axis: UnitVec3, ap: Vec3, r: f64, internal: bool) -> Option<CylinderFace> {
    let brep = b.scx().ok()?;
    let id = b.face_id(face).ok()?;
    let tol = scx_num::units::Length::from_mm(brep.resolution().zone().mm());
    // A point's height above `ap` along `axis`.
    let height = |q: Vec3| (q - ap).dot(axis);
    let (lo, hi) = match scx_bodyq::cylinder_extent(brep, id, tol) {
        Ok(e) => {
            // scx's axis is unit (`CylinderExtent`): its heights are lengths along it.
            let at = |h: scx_num::units::Length| {
                let q = e.cylinder.axis_point + e.cylinder.axis * h.mm();
                height(Vec3::new(q.x, q.y, q.z))
            };
            let (a, c) = (at(e.range[0]), at(e.range[1]));
            (a.min(c), a.max(c))
        }
        Err(scx_bodyq::BodyqError::Refused(scx_bodyq::BodyqRefusal::NoMaterialSide { .. })) => {
            // The face's rim edges' exact curves, every vertex among them, a hundredth of the
            // display chord apart.
            let chord = (b.size() * 1e-5).max(1e-6);
            let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for edge in crate::surface_kind::face_edge_indices(b, face) {
                for q in b.edge_polyline(edge, chord).ok().flatten().unwrap_or_default() {
                    lo = lo.min(height(q));
                    hi = hi.max(height(q));
                }
            }
            (lo, hi)
        }
        Err(_) => return None,
    };
    (lo.is_finite() && hi.is_finite()).then_some(CylinderFace { axis_point: ap, axis, radius: r, start: lo, end: hi, internal })
}

#[cfg(test)]
mod frame_tests {
    use super::{frame_on_axis, y_turned_back};
    use solidcraft_math::vector::scaled;

    fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|i| a[i] + b[i])
    }

    const Z: [f64; 3] = [0.0, 0.0, 1.0];

    #[test]
    fn a_frame_turned_from_world_axes_turns_back_onto_them_exactly() {
        let u = 0.6131;
        let (s, c) = solidcraft_math::det::sin_cos(u);
        // the plane's axes `a`, `b`, and the frame turned by `u` from them, as a cylinder's frame
        // is built: y comes back with no rounding across it
        for (a, b) in [
            ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
            ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
            ([1.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
        ] {
            let x = add(scaled(a, c), scaled(b, s));
            let y = add(scaled(a, -s), scaled(b, c));
            let back = y_turned_back(x, y, u);
            for (got, want) in back.into_iter().zip(b) {
                if want == 0.0 {
                    assert_eq!(got, 0.0, "{a:?} {b:?}: {back:?}");
                } else {
                    assert!((got - want).abs() <= f64::EPSILON, "{a:?} {b:?}: {back:?}");
                }
            }
        }
        // a frame off the world axes turns back within a rounding of its plane's y
        let (a, b) = ([0.6, 0.8, 0.0], [0.0, 0.0, 1.0]);
        let back = y_turned_back(add(scaled(a, c), scaled(b, s)), add(scaled(a, -s), scaled(b, c)), u);
        assert!(back.into_iter().zip(b).all(|(p, q)| (p - q).abs() <= 1e-15), "{back:?}");
    }

    #[test]
    fn a_frame_on_the_axis_says_which_way_its_own_axis_points() {
        let (x, y) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let point = [2.0, 3.0, -7.0];
        // on the line through `point` along z: its axis x × y along z, y × x against it
        assert_eq!(frame_on_axis([2.0, 3.0, 5.0], x, y, point, Z, 1e-9), Some(false));
        assert_eq!(frame_on_axis([2.0, 3.0, 5.0], y, x, point, Z, 1e-9), Some(true));
        // beside the line, or its axis (z × y = -x) square to it
        assert_eq!(frame_on_axis([2.0, 3.1, 5.0], x, y, point, Z, 1e-9), None);
        assert_eq!(frame_on_axis([2.0, 3.0, 5.0], Z, y, point, Z, 1e-9), None);
        // within `off` of the line
        assert_eq!(frame_on_axis([2.0, 3.0 + 1e-7, 5.0], x, y, point, Z, 1e-6), Some(false));
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod merged_tests {
    use crate::measure;
    use solidcraft_values::Vec3;

    /// #35280: `merged_topology` (which feeds `inspect.measure` top-level counts and `face_types`)
    /// must not drop small real features or weld their distinct vertices because the rest of the
    /// body is large. Repro 1: a 0.05 mm cube boss on a 60000 x 40000 x 25000 mm block must count
    /// 11 faces (plane: 11), 24 edges, 16 vertices. Repro 2: a 30 mm square lofted to a 0.00004 mm
    /// square 20 mm above it must count 6 faces (plane: 6), 12 edges, 8 vertices.
    #[test]
    fn small_features_on_large_parts_keep_their_merged_topology_counts() {
        use solidcraft_values::{Loop2, Plane, Vec2};

        // Repro 1: 0.05 mm boss on a 60 m block vs on a 60 mm block.
        for (len, wid, ht, bx, by) in [(60_000.0, 40_000.0, 25_000.0, 30_000.0, 20_000.0), (60.0, 40.0, 25.0, 30.0, 20.0)] {
            let base = crate::box_solid(Vec3::ZERO, Vec3::new(len, wid, ht)).unwrap();
            let boss = crate::box_solid(Vec3::new(bx, by, ht), Vec3::new(bx + 0.05, by + 0.05, ht + 0.05)).unwrap();
            let joined = crate::boolean(&base, &boss, crate::BoolOp::Union).unwrap().unwrap();
            let m = measure(&joined).unwrap();
            assert_eq!((m.faces, m.edges, m.vertices), (11, 24, 16), "raw counts at scale {len}");
            assert_eq!((m.merged.faces, m.merged.edges, m.merged.vertices), (11, 24, 16), "merged counts at scale {len}: {:?}", m.merged);
            assert_eq!(m.merged.face_types.get("plane").copied(), Some(11), "plane count at scale {len}: {:?}", m.merged.face_types);
        }

        // Repro 2: 30 mm square lofted to a 0.00004 mm square 20 mm above it.
        let square =
            |x0: f64, y0: f64, x1: f64, y1: f64| Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]);
        let xy = Plane::named("XY").unwrap();
        let bot = (xy, square(0.0, 0.0, 30.0, 30.0));
        let top = (Plane { origin: Vec3::new(0.0, 0.0, 20.0), ..xy }, square(14.99998, 14.99998, 15.00002, 15.00002));
        let frustum = crate::loft(&[bot, top]).unwrap();
        let m = measure(&frustum).unwrap();
        assert_eq!((m.faces, m.edges, m.vertices), (6, 12, 8), "raw loft counts");
        assert_eq!((m.merged.faces, m.merged.edges, m.merged.vertices), (6, 12, 8), "merged loft counts: {:?}", m.merged);
        assert_eq!(m.merged.face_types.get("plane").copied(), Some(6), "loft plane count: {:?}", m.merged.face_types);
    }
}
