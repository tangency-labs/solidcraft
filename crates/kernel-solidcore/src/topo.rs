//! Topology counts comparable with kernels that use periodic faces and closed edges.
//!
//! A body may hold a surface in several faces (a full cylinder as two half faces, a circle as two
//! arcs). Each face's surface is the record's own ([`crate::offset::surf_of`]: plane, cylinder,
//! sphere, cone, torus; free-form faces by their surface record); adjacent faces on one surface
//! are merged, edges between merged faces disappear, and chains of edges through vertices that
//! only join two pieces of one edge are counted once.

use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::cell::OnceCell;
use std::collections::{BTreeMap, HashMap, HashSet};

use solidcore_record::Vec3;
use solidcore_record::brep::{Brep, Loop};
use solidcraft_geom::{Mesh, UnitVec3};
use solidcraft_kernel_api::{EdgeExact, FaceExact, Queries};

use crate::Result;
use crate::body::Body;
use crate::heal::{edge_points, find, on_split_line};
use crate::history::faces_of;
use crate::offset::{Surf, surf_from, surf_of};
use crate::topology::{BodyTopology, TopoLoop, Topology};

pub use solidcraft_kernel_api::measure::TopoCounts;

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

/// What the queries here read of a body ([`Faces::of`]): the record of a body solidcore holds;
/// for a body another kernel holds, what its kernel gives (its topology, each face's exact
/// surface and side, each edge's exact curve, its vertices' points), so no record is made. The
/// same numbers either way: a kernel's exact surfaces and curves are the ones its record holds.
enum Shape<'a> {
    Record(&'a Brep),
    Held(Held<'a>),
}

/// A body another kernel holds, as [`Shape`] reads it: each item asked of its kernel once.
struct Held<'a> {
    body: &'a Body,
    topology: &'a Topology,
    exact: Vec<OnceCell<Option<FaceExact>>>,
    curves: Vec<OnceCell<Option<EdgeExact>>>,
    points: Vec<OnceCell<Option<Vec3>>>,
    /// Whether its kernel gave no answer for an item it lists (a surface, curve or point that
    /// could not be read): what was worked out from these answers may differ once it gives one.
    missing: std::cell::Cell<bool>,
}

impl Held<'_> {
    fn exact(&self, f: usize) -> Option<&FaceExact> {
        let got = self.exact.get(f)?.get_or_init(|| self.body.face_exact(f)).as_ref();
        self.missing.set(self.missing.get() || got.is_none());
        got
    }

    fn curve(&self, e: usize) -> Option<&EdgeExact> {
        let got = self.curves.get(e)?.get_or_init(|| self.body.edge_exact(e)).as_ref();
        self.missing.set(self.missing.get() || got.is_none());
        got
    }

    /// Which way face `f` faces; no answer marks the table incomplete too, as a missing surface
    /// does: a seam or continuation worked out without it may differ once its kernel gives it
    /// (#30729 review).
    fn sense(&self, f: usize) -> Option<bool> {
        let got = self.body.face_sense(f);
        self.missing.set(self.missing.get() || got.is_none());
        got
    }

    fn point(&self, v: usize) -> Option<Vec3> {
        let got = *self.points.get(v)?.get_or_init(|| self.body.vertex_point(v));
        self.missing.set(self.missing.get() || got.is_none());
        got
    }
}

#[cfg(test)]
std::thread_local! {
    /// [`Faces::same`]'s asks and the surface comparisons they made, on this thread (a test's).
    pub(crate) static SAME_COUNTS: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

/// The faces of a body with their surfaces, for telling which lie on one surface. Each face's
/// surface is read the first time it is asked for.
struct Faces<'a> {
    shape: Shape<'a>,
    surfs: Vec<OnceCell<Option<Surf>>>,
    tol: f64,
    /// The body, for what the kernel is asked of it.
    body: &'a Body,
    /// The vertices where a crease closes ([`crate::blend::crease_closings_read`]), asked the
    /// first time one is; [`crate::blend::CreaseClosings::Interrupted`] leaves the faces
    /// incomplete.
    closings: OnceCell<crate::blend::CreaseClosings>,
    /// [`Faces::same`]'s answer for each pair of faces asked: the walks of a whole edge ask it
    /// again at every end, and for two free-form faces each answer compares their surfaces
    /// and recognises a revolution in each (#7961: 1.6 s of a ball screw's first hover).
    same: std::cell::RefCell<std::collections::HashMap<(usize, usize), bool>>,
}

impl<'a> Faces<'a> {
    fn new(body: &'a Body, record: &'a Brep, tol: f64) -> Faces<'a> {
        let surfs = (0..record.faces.len()).map(|_| OnceCell::new()).collect();
        Faces { shape: Shape::Record(record), surfs, tol, body, closings: OnceCell::new(), same: Default::default() }
    }

    /// Body `b`'s faces: its record's for a body solidcore holds (or another kernel's that gives
    /// no topology: that read is counted), else what its kernel gives.
    #[track_caller]
    fn of(b: &'a Body, tol: f64) -> Faces<'a> {
        if b.held_body().is_none() {
            return Faces::new(b, b.record(), tol);
        }
        match b.topology() {
            BodyTopology::Record(record) => Faces::new(b, record, tol),
            BodyTopology::Held(topology) => {
                let cells = |n: usize| (0..n).map(|_| OnceCell::new()).collect::<Vec<_>>();
                let held = Held {
                    body: b,
                    topology,
                    exact: (0..topology.faces.len()).map(|_| OnceCell::new()).collect(),
                    curves: (0..topology.edges.len()).map(|_| OnceCell::new()).collect(),
                    points: (0..topology.vertices).map(|_| OnceCell::new()).collect(),
                    missing: std::cell::Cell::new(false),
                };
                Faces {
                    shape: Shape::Held(held),
                    surfs: cells(topology.faces.len()),
                    tol,
                    body: b,
                    closings: OnceCell::new(),
                    same: Default::default(),
                }
            }
        }
    }

    /// Whether every item a body another kernel holds was asked for so far was given, and no
    /// crease query was transiently interrupted (`Reentered`, `Cancelled`, `OutOfFuel`).
    fn complete(&self) -> bool {
        let given = match &self.shape {
            Shape::Record(_) => true,
            Shape::Held(h) => !h.missing.get(),
        };
        given && !matches!(self.closings.get(), Some(crate::blend::CreaseClosings::Interrupted))
    }

    fn face_count(&self) -> usize {
        match &self.shape {
            Shape::Record(r) => r.faces.len(),
            Shape::Held(h) => h.topology.faces.len(),
        }
    }

    fn edge_count(&self) -> usize {
        match &self.shape {
            Shape::Record(r) => r.edges.len(),
            Shape::Held(h) => h.topology.edges.len(),
        }
    }

    fn vertex_count(&self) -> usize {
        match &self.shape {
            Shape::Record(r) => r.vertices.len(),
            Shape::Held(h) => h.topology.vertices,
        }
    }

    /// Edge `e`'s start and end vertices.
    fn edge_vertices(&self, e: usize) -> Option<[u32; 2]> {
        match &self.shape {
            Shape::Record(r) => r.edges.get(e).map(|e| e.vertices),
            Shape::Held(h) => h.topology.edges.get(e).map(|e| e.vertices),
        }
    }

    /// How many times loops use edge `e`.
    fn edge_use_count(&self, e: usize) -> usize {
        match &self.shape {
            Shape::Record(r) => r.edges.get(e).map_or(0, |e| e.uses.len()),
            Shape::Held(h) => h.topology.edges.get(e).map_or(0, |e| e.uses.len()),
        }
    }

    /// The faces edge `e` separates ([`faces_of`]).
    fn edge_faces(&self, e: usize) -> Vec<usize> {
        match &self.shape {
            Shape::Record(r) => r.edges.get(e).map(faces_of).unwrap_or_default(),
            Shape::Held(h) => {
                let mut faces: Vec<usize> = Vec::with_capacity(2);
                for u in h.topology.edges.get(e).map(|e| e.uses.as_slice()).unwrap_or_default() {
                    if !faces.contains(&(u.face as usize)) {
                        faces.push(u.face as usize);
                    }
                }
                faces
            }
        }
    }

    /// Vertex `v`'s point.
    fn point(&self, v: u32) -> Option<Vec3> {
        match &self.shape {
            Shape::Record(r) => r.vertices.get(v as usize).map(|v| Vec3::from(v.point)),
            Shape::Held(h) => h.point(v as usize),
        }
    }

    /// Face `f`'s loops in stored order.
    fn loops(&self, f: usize) -> Vec<TopoLoop> {
        match &self.shape {
            Shape::Record(r) => r
                .faces
                .get(f)
                .map(|face| {
                    face.loops
                        .iter()
                        .map(|l| match l {
                            Loop::Edges { edges } => TopoLoop::Edges(edges.iter().map(|u| (u.edge, u.forward)).collect()),
                            Loop::Vertex { vertex } => TopoLoop::Vertex(*vertex),
                        })
                        .collect()
                })
                .unwrap_or_default(),
            Shape::Held(h) => h.topology.faces.get(f).cloned().unwrap_or_default(),
        }
    }

    /// Points along edge `e` ([`edge_points`]).
    fn edge_points(&self, e: usize) -> Vec<Vec3> {
        match &self.shape {
            Shape::Record(r) => u32::try_from(e).map(|e| edge_points(r, e)).unwrap_or_default(),
            Shape::Held(h) => h.curve(e).map(|c| crate::heal::curve_points(c.parameters(), c.interval)).unwrap_or_default(),
        }
    }

    /// The unit direction edge `e` leaves its end vertex `v` in ([`crate::blend::leaving`]).
    fn leaving(&self, e: usize, v: u32) -> Option<Vec3> {
        match &self.shape {
            Shape::Record(r) => crate::blend::leaving(r, e, v),
            Shape::Held(h) => {
                let c = h.curve(e)?;
                crate::blend::leaving_on(h.topology.edges.get(e)?.vertices, c.parameters(), c.interval, v)
            }
        }
    }

    /// The unit tangents of edge `e`'s exact curve at the start and at the end of its interval,
    /// both pointing along the curve, from its start vertex to its end vertex: the way it leaves
    /// its start ([`crate::blend::curve_tangent`]) and the way it arrives at its end. An interval
    /// can end at a knot inside a spline where the curve turns, so the end's tangent is the one
    /// of the span that ends there ([`solidcore_ops::eval_curve::ExactCurve::jet_from`] from
    /// below), or where solidcore gives no jet there, [`crate::blend::curve_tangent`]'s.
    fn end_tangents(&self, e: usize) -> Option<[Vec3; 2]> {
        let (curve, [t0, t1]) = match &self.shape {
            Shape::Record(r) => r.edges.get(e).map(|edge| (edge.parameters(), edge.interval))?,
            Shape::Held(h) => h.curve(e).map(|c| (c.parameters(), c.interval))?,
        };
        let arriving = solidcore_ops::eval_curve::ExactCurve::new(curve).ok().and_then(|c| c.jet_from(t1, true)).map(|j| j.tangent);
        Some([crate::blend::curve_tangent(curve, t0)?, arriving.or_else(|| crate::blend::curve_tangent(curve, t1))?])
    }

    /// Whether a crease closes at vertex `v` ([`crate::blend::crease_closings_read`]). When the
    /// query was refused or interrupted, the crease counts as closing so the pieces stay apart;
    /// only a transient interruption leaves [`Self::complete`] false so the next pick asks again.
    fn closes(&self, v: u32) -> bool {
        match self.closings.get_or_init(|| crate::blend::crease_closings_read(self.body)) {
            crate::blend::CreaseClosings::Known(closings) => closings.binary_search(&(v as usize)).is_ok(),
            crate::blend::CreaseClosings::Refused | crate::blend::CreaseClosings::Interrupted => true,
        }
    }

    fn surf(&self, f: usize) -> Option<&Surf> {
        self.surfs
            .get(f)?
            .get_or_init(|| match &self.shape {
                Shape::Record(r) => surf_of(r, f),
                Shape::Held(h) => {
                    // A free-form face is none, whichever way it faces: its side is not asked.
                    let surface = &h.exact(f)?.surface;
                    surf_from(surface, true)?;
                    surf_from(surface, h.sense(f)?)
                }
            })
            .as_ref()
    }

    fn planar(&self, f: usize) -> bool {
        matches!(self.surf(f), Some(Surf::Plane { .. }))
    }

    /// Do faces `a` and `b` lie on one surface: the same analytic surface, the same surface of
    /// revolution, or the very same free-form surface record (pieces cut from one surface)?
    /// Worked out once per pair ([`Faces::same_uncached`]).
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
            (None, None) => match &self.shape {
                Shape::Record(r) => match (r.faces.get(a), r.faces.get(b)) {
                    (Some(x), Some(y)) => {
                        x.surface == y.surface
                            || matches!(
                                (&x.surface, &y.surface),
                                (
                                    solidcore_record::brep::Surface::PlacedRevolution { .. } | solidcore_record::brep::Surface::RationalSpline { .. },
                                    solidcore_record::brep::Surface::PlacedRevolution { .. } | solidcore_record::brep::Surface::RationalSpline { .. },
                                )
                            ) && match (crate::offset::record_face_sense(r, a), crate::offset::record_face_sense(r, b)) {
                                (Some(sa), Some(sb)) => {
                                    solidcore_ops::face_surface::same_revolution(&x.surface, sa, &y.surface, sb, self.tol).unwrap_or(false)
                                }
                                _ => false,
                            }
                    }
                    _ => false,
                },
                Shape::Held(h) => match (h.exact(a), h.exact(b)) {
                    (Some(x), Some(y)) => {
                        x.surface == y.surface
                            || matches!(
                                (&x.surface, &y.surface),
                                (
                                    solidcore_record::brep::Surface::PlacedRevolution { .. } | solidcore_record::brep::Surface::RationalSpline { .. },
                                    solidcore_record::brep::Surface::PlacedRevolution { .. } | solidcore_record::brep::Surface::RationalSpline { .. },
                                )
                            ) && match (h.sense(a), h.sense(b)) {
                                (Some(sa), Some(sb)) => {
                                    solidcore_ops::face_surface::same_revolution(&x.surface, sa, &y.surface, sb, self.tol).unwrap_or(false)
                                }
                                _ => false,
                            }
                    }
                    _ => false,
                },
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

/// How far apart two faces' surfaces may be and still be one surface, for [`seam_flags`] and
/// [`whole_edge`].
fn surface_tol(b: &Body) -> f64 {
    (b.size() * 1e-4).max(1e-6) * 10.0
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
/// `mesh` is the body's tessellation, whose edges are the record's.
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

/// Most record edges [`whole_edge`] gathers into one edge.
pub(crate) const MAX_PIECES: usize = 4096;

/// The record edges (in `Body::edges` order, sorted, `edge` among them) that are one edge to the
/// user with `edge`: the pieces a seam of a curved surface cuts it into. A sphere cut by a slot
/// ends its seam on the slot's rim, so that rim's arc is two record edges where its mirror image
/// is one (#16122). Two edges are one through a vertex they share when both lie between the same
/// two faces (or pieces of one curved surface, split only by seams), neither is a seam
/// ([`seam_flags`]), every other edge at the vertex is a seam (or there is none), and one runs
/// on into the other there, their exact curves' tangents within [`crate::smooth_edges::ANGLE`]
/// of one line. A real corner, two tangent arcs of different radii and an authored split (a
/// line Split Face made, even across a curved face) leave a non-seam edge or a turn at the
/// vertex, so they stay apart. So do the pieces on either side of a point where the two faces
/// touch but cross along the pieces (a mitre's ellipse between two tubes, where the tubes are
/// tangent): a blend takes each side on its own. Just `edge` for a seam, an index out of range or a mesh body.
/// Reads exact geometry only (the record, or what the kernel holding the body gives), never a
/// mesh; each step scans the body's edges once. A caller asking about many edges of one body
/// (hover, a pick) reads them from [`RunningOn::whole_edge`] instead, worked out once (#7961).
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

/// The record edges (in `Body::edges` order, sorted, `edge` among them) that are one free edge
/// of a sheet to the user with `edge`: the pieces a seam of its curved face cuts its rim into,
/// as [`whole_edge`] gathers the pieces of an edge between two faces. A loft through closed
/// sections has its seam where the first section starts, so a half of it cut off beside the seam
/// has a rim in two record edges where the other half's is one (#27910). Two free edges are one
/// through a vertex they share when both lie on pieces of one curved surface, a seam ends there,
/// every other edge at the vertex is a seam, and one runs on into the other, their exact curves'
/// tangents within [`crate::smooth_edges::ANGLE`] of one line. A corner of the rim, a rim of a
/// flat face and a vertex an authored split ends on stay apart. Just `edge` for an edge that is
/// not free, one that closes on itself, an index out of range or a mesh body. Reads exact
/// geometry only; each step scans the body's edges once.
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

/// The record vertices, sorted, where one piece of an edge runs on into the next as
/// [`whole_edge`] joins them, or a closed edge runs on into itself: inside the one edge the user
/// sees, no corner of it, as where a ball's seam ends on a slot's arc (#18508) or where a hole's
/// rim starts and ends. Picks, vertex markers and an edge's snap points leave them out
/// ([`RunningOn`]), so a point is a vertex everywhere or nowhere. Reads exact geometry only; each
/// vertex is asked about the edges that end on it.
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
        let mut joins = Self { gathers, ends, next, inside: Vec::new(), complete: false };
        joins.inside = (0u32..)
            .zip(&at)
            .filter(|(v, edges)| {
                (edges.len() >= 2 && edges.iter().any(|&a| joins.gathers.get(a).copied().unwrap_or(false) && joins.next_at(a, *v).is_some()))
                    || edges.iter().any(|&a| runs_round(&faces, keep, a, *v, edges.iter().copied()))
            })
            .map(|(v, _)| v)
            .collect();
        // after the closed edges' surfaces and curves were read
        joins.complete = faces.complete();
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

/// Per record edge, which of its ends (`[start, end]`, as `Edge::vertices`) are
/// [`running_on_vertices`]: where a pick or a vertex marker finds no vertex, though two pieces
/// of one edge, or both ends of a closed one, end there. A display edge is the record's edge of
/// its index, its polyline from start to end.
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

    /// Does edge `edge` run on into another piece of one edge, or into itself, at its start
    /// (`end` 0, its polyline's first point) or its end (1, the last)? No for an edge the body
    /// does not have.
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
    // Defensive: in a manifold record the faces round `v` already put both edges between the same
    // two faces when every other edge there is a seam, so no body the kernel builds reaches this;
    // a damaged or imported record might.
    if !same_pair(faces, &fa, &fb) {
        return None;
    }
    // Defensive too: two smooth surfaces crossing each other meet along a smooth curve, so a turn
    // between two pieces of one face pair needs the surfaces to touch there (or a record whose
    // curves leave their surfaces); no body the kernel builds reaches it.
    let (da, db) = (faces.leaving(a, v)?, faces.leaving(b, v)?);
    if da.dot(db) > -crate::smooth_edges::ANGLE.det_cos() {
        return None;
    }
    // Two faces that touch at `v` but cross along the pieces, as two tubes meeting at a mitre are
    // tangent at the ends of its ellipse's minor axis, change there from a convex edge to a
    // concave one (or the crease closes up there): each side is an edge of its own to blend.
    // Only two curved faces can touch so; a plane's pieces are not asked about.
    let curved = fa.iter().all(|&f| !faces.planar(f));
    (rim || !(curved && faces.closes(v))).then_some(b)
}

/// Does closed edge `a`, both of whose ends are vertex `v`, run on into itself there, as
/// [`runs_on`] runs one piece of an edge on into the next? It is no seam, it lies between two
/// faces (or is a free edge of a sheet), every other edge at `v` is a seam, and its exact curve
/// arrives at `v` going the way it left, within [`crate::smooth_edges::ANGLE`]. Then `v` is only
/// where the curve starts, no corner: on a hole's rim, where the side's seam ends. A closed edge
/// another edge ends on, or one with a corner where it closes, keeps `v` as a vertex. Where the
/// faces touch at `v` ([`Faces::closes`]), two pieces stay apart so a blend can take each on its
/// own; a closed edge is one edge either way, so that is not asked. `at_v` holds the edges that
/// end on `v` (more do no harm).
fn runs_round(faces: &Faces, keep: &[Vec<Vec3>], a: usize, v: u32, at_v: impl IntoIterator<Item = usize>) -> bool {
    let fa = faces.edge_faces(a);
    let closed_here = faces.edge_vertices(a) == Some([v, v]);
    // between two faces, or a free edge of a sheet, as a piece of a longer edge lies
    let bounds = fa.len() == 2 || faces.edge_use_count(a) == 1;
    if !(closed_here && bounds) || is_seam(faces, a, &fa) {
        return false;
    }
    let seam = |i: usize| is_seam(faces, i, &faces.edge_faces(i)) && (keep.is_empty() || !on_split_line(&faces.edge_points(i), keep));
    if at_v.into_iter().any(|i| i != a && faces.edge_vertices(i).is_some_and(|ends| ends.contains(&v)) && !seam(i)) {
        return false;
    }
    faces
        .end_tangents(a)
        .is_some_and(|[start, end]| cad_geom::vector::directions_aligned(start.into(), end.into(), crate::smooth_edges::ANGLE.det_cos(), false))
}

/// Do two edges' faces (two each) lie on the same two faces: each the same face, or a piece of
/// the same curved surface (a surface the record holds in several faces, split only by seams)?
/// Two free edges (one face each): do they lie on pieces of one curved surface?
fn same_pair(faces: &Faces, a: &[usize], b: &[usize]) -> bool {
    let one = |x: usize, y: usize| x == y || (!faces.planar(x) && faces.same(x, y));
    match (a, b) {
        ([a0, a1], [b0, b1]) => (one(*a0, *b0) && one(*a1, *b1)) || (one(*a0, *b1) && one(*a1, *b0)),
        ([a0], [b0]) => !faces.planar(*a0) && one(*a0, *b0),
        _ => false,
    }
}

/// The exact area of face `f` (SMLib's integration); infinite when the kernel cannot tell, so
/// such a face is counted rather than dropped.
fn face_area_exact(b: &Body, f: usize) -> f64 {
    // A body another kernel holds: its kernel's integration, so no record of it is made.
    if let Some(given) = b.held_face_area(f, 1e-2) {
        return given.unwrap_or(f64::INFINITY);
    }
    own_face_area(b, f, 1e-2).unwrap_or(f64::INFINITY)
}

/// solidcore's exact area of face `f` of `b` to within `accuracy` (relative); `None` when it
/// cannot tell (a mesh body, a refusal). What the loopback answers for a body it holds.
pub(crate) fn own_face_area(b: &Body, f: usize, accuracy: f64) -> Option<f64> {
    b.ops_body().and_then(|form| form.0.face_area(&form.1, f, accuracy).ok())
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
    // Of a moved part, its record is not made for the counts: that proves the bound of every
    // offset face again, which nothing here reads (#26513).
    let looked_at = b.record.moved_to_look_at();
    let faces = match &looked_at {
        Some(record) => Faces::new(b, record, body_tol),
        None => Faces::of(b, body_tol),
    };
    let nf = faces.face_count();
    let tiny = (body_tol * 1e-3).min(1e-9).det_powi(2);
    // A move keeps every area, so a moved part's faces are measured where it was made.
    let made_at = OnceCell::new();
    let area = |f: usize| face_area_exact(made_at.get_or_init(|| b.before_its_move()).as_ref().unwrap_or(b), f);
    let degenerate: Vec<bool> = (0..nf).map(|f| polygon_area(&faces, f) < tiny && area(f) < tiny).collect();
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

pub use solidcraft_kernel_api::picks::{CylinderFace, CylinderStart};

/// A face's cylinder and whether its canonical axis reverses the surface frame's axis.
fn cylinder_of(faces: &Faces, face: usize) -> Option<(UnitVec3, Vec3, f64, bool, bool)> {
    let Some(Surf::Cylinder { o, a, r, convex }) = faces.surf(face) else { return None };
    let a = a.unit()?;
    let reversed = a.x + a.y * 1e-3 + a.z * 1e-6 < 0.0;
    Some((if reversed { -a } else { a }, *o, *r, !*convex, reversed))
}

/// The cylinder at an indexed face bounded by circular rims normal to its axis.
pub fn cylinder_between_rims(b: &Body, face: usize) -> Option<CylinderFace> {
    let Surf::Cylinder { o, a, r, convex } = *Faces::of(b, 0.0).surf(face)? else { return None };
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

/// Pick a cylinder by exact trimmed-face distance and read its B-rep boundary extent.
pub fn cylinder_face_at(b: &Body, p: Vec3) -> Option<CylinderFace> {
    let size = b.size();
    let tol = (size * 1e-3).max(1e-3);
    let near = b.face_distances_near(p, size * 0.05).ok()?;
    let nearest = near.iter().map(|(_, d)| *d).fold(f64::INFINITY, f64::min);
    if nearest > size * 0.05 {
        return None;
    }
    let faces = Faces::of(b, 0.0);
    let mut best: Option<(f64, Option<CylinderFace>)> = None;
    let eps = (size * 1e-12).max(1e-12);
    for (face, d) in near.into_iter().filter(|(_, d)| *d <= nearest + tol) {
        let cylinder = exact_cylinder(b, &faces, face);
        let off = cylinder.map_or(d, |c| d.min(c.off(p)));
        if best.as_ref().is_none_or(|(bo, best_cyl)| off < *bo - eps || ((off - *bo).abs() <= eps && best_cyl.is_none() && cylinder.is_some())) {
            best = Some((off, cylinder));
        }
    }
    best?.1
}

/// The existing kernel boundary query computes the range; the adapter only maps its frame.
fn exact_cylinder(b: &Body, faces: &Faces<'_>, face: usize) -> Option<CylinderFace> {
    use solidcore_ops::face_pair::{CylinderFace as Frame, axial_range_in};
    let (axis, origin, radius, internal, _) = cylinder_of(faces, face)?;
    let crate::FaceSurface::Cylinder { origin: native_origin, axis: native_axis, .. } = crate::face_surface(b, face)? else { return None };
    let tolerance = b.tolerance();
    // A capped rim still supplies a geometry-derived range; the budget flag does not
    // change the supporting surface from a cylinder into an unsupported face.
    let extent = if let Some(query) = b.held_query() {
        let e = query.cylinder_axial_extent(face, tolerance)?;
        e.range
    } else {
        let e = solidcore_ops::query::Query::new(b.record()).cylinder_axial_extent(face, tolerance)?;
        e.range
    };
    let arr = |v: Vec3| [v.x, v.y, v.z];
    let target = Frame { axis_point: arr(origin), axis: arr(*axis), radius, material_toward_axis: !internal };
    let source = Frame { axis_point: arr(native_origin), axis: arr(*native_axis), ..target };
    let [start, end] = axial_range_in(&target, &source, extent).ok()?;
    Some(CylinderFace { axis_point: origin, axis, radius, start, end, internal })
}

/// Face `face` as a cylinder in its surface frame. The boundary curves give the axial extent
/// and the face sense gives the side. If subdivision reaches its budget, the extent is the
/// range of the boundary points evaluated so far. Returns `None` for a non-cylinder or an
/// unreadable boundary.
pub fn cylinder_face(b: &Body, face: usize) -> Option<CylinderFace> {
    if b.is_mesh() || crate::watch::cancelled() {
        return None;
    }
    // The kernel holding the body names the face's surface: any other surface is the answer, and
    // the record is not read for it.
    let named = b.held_face_surface(face);
    if named.is_some_and(|s| !matches!(s, solidcraft_kernel_api::HeldSurface::Cylinder { .. })) {
        return None;
    }
    let from_held = || {
        let held = b.held_body()?;
        let crate::FaceSurface::Cylinder { origin, axis, radius } = crate::FaceSurface::from_held(named?)? else { return None };
        let internal = !b.face_sense(face)?;
        let tolerance = crate::guard("held cylinder tolerance", || Ok(held.tolerance())).ok().flatten()?;
        let extent = b.held_query()?.cylinder_axial_extent(face, tolerance)?;
        Some((origin, axis, radius, internal, extent.range))
    };
    let (axis_point, axis, radius, internal, [start, end]) = from_held().or_else(|| {
        if crate::watch::cancelled() {
            return None;
        }
        // The exported B-rep uses the body's canonical face index as well.
        let record = b.record();
        let Surf::Cylinder { o, a, r, convex } = surf_of(record, face)? else { return None };
        let axis = a.unit()?;
        let extent = solidcore_ops::query::Query::new(record).cylinder_axial_extent(face, record.tolerance)?;
        Some((o, axis, r, !convex, extent.range))
    })?;
    (start.is_finite() && end.is_finite() && start < end && !crate::watch::cancelled()).then_some(CylinderFace {
        axis_point,
        axis,
        radius,
        start,
        end,
        internal,
    })
}

/// Where a thread on `cyl`, the cylinder `b` has at `p` ([`cylinder_face_at`]), starts: round the
/// axis on the y axis of the frame the cylinder was built on, and along it from the end that
/// frame's axis starts at. A cylinder's record frame has its x axis where the circle it was made
/// from starts, and so its seam: that circle's plane turned by the angle `seam` gives for the face
/// (by its index in `b`), [`crate::SEAM_ANGLE`] for a cylinder primitive, 0 for a circle starting on its
/// plane's x axis. Turned back by it ([`cad_geom::cylinder::y_turned_back`]), it is the frame of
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
    let (_, face, x, y, reversed) = near
        .into_iter()
        .filter_map(|(face, d)| match &b.record().faces.get(face)?.surface {
            solidcore_record::brep::Surface::Cylinder { frame, radius } if (radius - cyl.radius).abs() <= 1e-9 * (1.0 + cyl.radius) => {
                let reversed = cad_geom::cylinder::frame_on_axis(frame.origin, frame.x_axis, frame.y_axis, point, axis, off_axis)?;
                Some((d, face, frame.x_axis, frame.y_axis, reversed))
            }
            _ => None,
        })
        .min_by(|a, c| a.0.total_cmp(&c.0))?;
    let across = cad_geom::cylinder::y_turned_back(x, y, seam(face)?);
    Some(CylinderStart { across: Vec3::from(across), reversed })
}

/// A cylindrical face's extent and side from its exact B-rep, without tessellation.
pub fn exact_cylinder_face(b: &Body, face: usize) -> Option<CylinderFace> {
    if b.is_mesh() {
        return None;
    }
    let query = solidcore_ops::query::Query::new(b.kernel_record());
    let (axis_point, axis, radius, [start, end], internal) = query.cylinder_face(face, b.tolerance())?;
    Some(CylinderFace { axis_point, axis: axis.unit()?, radius, start, end, internal })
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
    let cos_h = half_angle.det_cos();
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
            && let Ok(eval) = solidcore_ops::eval_curve::ExactCurve::read(e.parameters())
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
    let radius = end * half_angle.det_tan();
    (radius.is_finite() && radius > 1e-9).then_some((CylinderFace { axis_point: apex, axis, radius, start, end, internal: !convex }, half_angle))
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
    // Validate the extrusion as usual, but avoid building and importing a probe beyond a
    // free end. Only a conservative solid box can rule out material, never a display mesh.
    let mut plans = crate::build::extrusion_plans(&plane, std::slice::from_ref(&region), 0.0, a1 - a0, None, Ok)?;
    let plan = plans.pop().ok_or_else(|| crate::KernelError::Failed("ring".into()))?;
    // A probe the sweep would refuse (a radius past its largest coordinate) is built, for that
    // refusal, wherever it lies; a stopped probe stops before the body's bounds are measured
    // (a placed copy's first measure imports its source, which no stop interrupts).
    let stopped = || crate::watch::cancelled() || solidcraft_smlib::stop::current().is_some_and(|stop| stop.is_stopped());
    if !b.is_mesh() && plan.within_sweep_limits(&plane) {
        if stopped() {
            return Err(crate::watch::cancelled_error("ring"));
        }
        if let Ok((bb, _)) = b.conservative_bounds() {
            let [lo, hi] = cad_geom::vec_geom::span_along(bb.min, bb.max, plane.origin, plane.normal());
            // Leave more than both tolerance zones (including the ring's 2e-5 mm) and
            // projection roundoff. Close calls, including a touching cap, take the boolean.
            let scale = bb.min.len() + bb.max.len() + plane.origin.len() + r_out + plan.distance;
            let gap = 4.0 * (b.tolerance().abs() + 2e-5) + 128.0 * f64::EPSILON * scale;
            if lo.is_finite() && hi.is_finite() && (hi < -gap || lo > plan.distance + gap) {
                // (a stop while the bounds were measured)
                if stopped() {
                    return Err(crate::watch::cancelled_error("ring"));
                }
                return Ok(false);
            }
        }
    }
    let ring = plan.build(&plane)?;
    Ok(crate::boolean(b, &ring, crate::BoolOp::Intersect)?.is_some())
}

/// The cone a thread's end runs out into ([`solidcraft_kernel_api::EndOpening`]): a cone about the
/// axis through `centre` along `axis` (the way out of the part) that goes all the way round the
/// crest's circle of `radius` at `centre` with one rim, the other rim further out along the axis,
/// wider in a `bore`, narrower on a shaft. The matches are within a millionth of the radius. A
/// cone that covers only part of the circle (the rest milled flat, say) is none. Its outer rim
/// lies on a flat face when it too goes all the way round and the one other face along it is a
/// plane square to the axis facing out along it (with air beyond it); that face stays flat out
/// to the radius of the coaxial circle bounding it further out (a counterbore's wall), or
/// without limit when it has none (the end of the part).
pub fn end_opening(b: &Body, centre: Vec3, axis: Vec3, radius: f64, bore: bool) -> Option<solidcraft_kernel_api::EndOpening> {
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
    let parallel = |a: Vec3| cad_geom::vector::directions_aligned(a.into(), (*k).into(), 1.0 - 1e-9, true);
    let along = |p: Vec3| cad_geom::vector::distance_along(p.into(), centre.into(), (*k).into());
    let on_axis = |p: Vec3| p.dist(centre + *k * along(p)) <= tol;
    // a circle square to the axis about it: how far along it lies, its radius, the angle it spans
    let ring = |e: usize| crate::edge_circle(b, e).filter(|c| parallel(*c.axis) && on_axis(c.center)).map(|c| (along(c.center), c.radius, c.angle));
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
            let mut edges: Vec<usize> = same.iter().flat_map(|&g| crate::face_edge_indices(b, g)).collect();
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
                    let mut beside = (0..b.face_count()).filter(|&g| !same.contains(&g) && crate::face_edge_indices(b, g).contains(&edge));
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
                        && cad_geom::vector::directions_aligned((*normal).into(), (*k).into(), 0.0, false)
                        && (along(point) - rise).abs() <= tol)
                    {
                        return None;
                    }
                    for other in crate::face_edge_indices(b, flat) {
                        if let Some((_, r, _)) = ring(other).filter(|&(u, r, _)| (u - rise).abs() <= tol && r > rim_radius + tol) {
                            reach = reach.min(r);
                        }
                    }
                }
                (!flats.is_empty()).then_some(reach)
            })();
            return Some(solidcraft_kernel_api::EndOpening { rise, rim_radius, slope, flat_to });
        }
    }
    None
}

/// The cylindrical face whose axial end is centred at `p`, the nearest when several are.
/// The ends are the extrema of the face's trimmed boundary projected onto the cylinder axis.
pub fn cylinder_end_at(b: &Body, p: Vec3) -> Option<CylinderFace> {
    if b.is_mesh() || !p.is_finite() || crate::watch::cancelled() {
        return None;
    }
    let tol = (b.size() * 1e-3).max(1e-3);
    // Keep the boundary query's error small relative to the pick tolerance.
    let extent_tol = tol * 1e-3;
    let held = b.held_query();
    let faces = if held.is_some() { Faces::of(b, 0.0) } else { Faces::new(b, b.record(), 0.0) };
    let solidcore = crate::backend::Solidcore;
    let record_query = OnceCell::new();
    let mut best: Option<(f64, CylinderFace)> = None;
    for face in 0..faces.face_count() {
        if crate::watch::cancelled() {
            return None;
        }
        let Some((axis, axis_point, radius, internal, reversed)) = cylinder_of(&faces, face) else { continue };
        let radial = cad_geom::surf::off_cylinder_face(axis_point, *axis, 0.0, [f64::NEG_INFINITY, f64::INFINITY], p);
        if !radial.is_finite() || radial > tol {
            continue;
        }
        let extent = match &faces.shape {
            Shape::Record(record) => solidcore.query_cylinder_axial_extent(record_query.get_or_init(|| solidcore.query(record)), face, extent_tol),
            Shape::Held(_) => held.as_ref().and_then(|query| query.cylinder_axial_extent(face, extent_tol)),
        };
        let Some(extent) = extent.filter(|e| e.within_tolerance) else { continue };
        let [lo, hi] = extent.range;
        if !(lo.is_finite() && hi.is_finite() && lo < hi) {
            continue;
        }
        let [start, end] = if reversed { [-hi, -lo] } else { [lo, hi] };
        let along = cad_geom::affine::distance_along(axis_point.into(), axis.vec().into(), p.into());
        let off = radial + (along - start).abs().min((end - along).abs());
        if off <= tol && best.is_none_or(|(bo, _)| off < bo) {
            best = Some((off, CylinderFace { axis_point, axis, radius, start, end, internal }));
        }
    }
    best.map(|(_, c)| c).filter(|_| !crate::watch::cancelled())
}
