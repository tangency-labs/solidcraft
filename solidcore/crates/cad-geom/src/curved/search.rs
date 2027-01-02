//! The least distance between two parts' boundaries, bracketed: every pair of features (two faces'
//! interiors, an edge and a face's interior, two edges, a vertex and anything) is bounded from
//! below, and the pairs, cells and intervals that may still come nearer than the best real pair
//! found are taken nearest first until none may.
use std::cmp::Ordering;
use std::collections::BinaryHeap;

use cad_values::Vec3;

use crate::det::DetMath;
use crate::prelude::*;
use crate::rigid::Rigid3;

use super::apart::apart;
use super::geom::{Curve, Kind, Profile, Surf, along, in_turn, profile};
use super::special::{Near, Plan, plan};
use super::trim::{NEAR, edge_distance, holds_with};
use super::{Curved, Edge, Face, GAP_EPS, MARGIN, MAX_STEPS};

/// A point of a part's boundary as the search found it: on a face (its surface's parameters), on
/// an edge (its parameter), or one of the part's points (its vertices, then the apexes its cone faces
/// hold).
#[derive(Clone, Copy, Debug)]
pub(crate) enum Spot {
    Face(usize, [f64; 2]),
    Edge(usize, f64),
    Point(usize),
}

/// A part placed in the first part's frame: its surfaces, curves and points moved there.
pub(crate) struct Side<'a> {
    pub body: &'a Curved,
    /// From the first part's frame to this part's own.
    pub to_own: Rigid3,
    pub surfs: Vec<Surf>,
    pub curves: Vec<Curve>,
    /// The vertices, then the apexes of cone faces that hold theirs.
    pub points: Vec<Vec3>,
    pub face_c: Vec<Vec3>,
    pub edge_c: Vec<Vec3>,
    pub center: Vec3,
}

impl<'a> Side<'a> {
    fn new(body: &'a Curved, placed: &Rigid3) -> Self {
        let apexes = body.faces.iter().filter(|f| f.apex).map(|f| f.surf.f.o);
        let points = body
            .vertices
            .iter()
            .map(|v| v.p)
            .chain(apexes)
            .map(|p| placed.point(p))
            .collect();
        Self {
            body,
            to_own: placed.inverse(),
            surfs: body.faces.iter().map(|f| f.surf.moved(placed)).collect(),
            curves: body.edges.iter().map(|e| e.curve.moved(placed)).collect(),
            points,
            face_c: body.faces.iter().map(|f| placed.point(f.center)).collect(),
            edge_c: body.edges.iter().map(|e| placed.point(e.center)).collect(),
            center: placed.point(body.center),
        }
    }

    fn near(&self) -> f64 {
        NEAR * self.body.scale
    }

    /// Its faces: each one's number, surface, centre and what was read of it.
    fn faces(&self) -> impl Iterator<Item = (usize, &Surf, Vec3, &'a Face)> {
        self.surfs
            .iter()
            .zip(&self.face_c)
            .zip(&self.body.faces)
            .enumerate()
            .map(|(i, ((s, c), f))| (i, s, *c, f))
    }

    /// Its edges: each one's number, curve, centre and what was read of it.
    fn edges(&self) -> impl Iterator<Item = (usize, &Curve, Vec3, &'a Edge)> {
        self.curves
            .iter()
            .zip(&self.edge_c)
            .zip(&self.body.edges)
            .enumerate()
            .map(|(i, ((s, c), e))| (i, s, *c, e))
    }

    fn face(&self, f: usize) -> Option<(&Surf, Vec3, &'a Face)> {
        Some((
            self.surfs.get(f)?,
            *self.face_c.get(f)?,
            self.body.faces.get(f)?,
        ))
    }

    fn edge(&self, e: usize) -> Option<(&Curve, &'a Edge)> {
        Some((self.curves.get(e)?, self.body.edges.get(e)?))
    }

    /// Whether `p` (first part's frame), a point of face `f`'s surface, is on the face, and how far
    /// it is from the face's edges.
    pub fn on_face(&self, f: usize, p: Vec3) -> (Option<bool>, f64) {
        let Some(face) = self.body.faces.get(f) else {
            return (None, 0.0);
        };
        let own = self.to_own.point(p);
        // A cone's apex is on the face where the face holds it.
        if let Kind::Cone { .. } = face.surf.kind
            && own.dist(face.surf.f.o) <= self.near()
        {
            return (Some(face.apex), f64::INFINITY);
        }
        let ed = edge_distance(&self.body.edges, face, own);
        (holds_with(self.body.scale, face, own, ed), ed)
    }

    /// Whether every point within `r` of `x` (first part's frame) has its nearest point of face `f`'s
    /// surface near the apex of a cone the face is cut off short of, off the face. The nearest point
    /// of a cone jumps from side to side where its axis is crossed, but how far it is from the apex
    /// changes no faster than the point moves: all of them are in a cap that no edge comes into.
    fn cut_off(&self, f: usize, x: Vec3, r: f64) -> bool {
        let (Some(surf), Some(face)) = (self.surfs.get(f), self.body.faces.get(f)) else {
            return false;
        };
        let Kind::Cone { half } = surf.kind else {
            return false;
        };
        if face.apex {
            return false;
        }
        let ((sn, cs), (z, rho, _)) = (half.det_sin_cos(), surf.f.cyl(x));
        let cap = (rho * sn + z * cs).max(0.0) + r + self.near();
        edge_distance(&self.body.edges, face, face.surf.f.o) > cap
    }

    /// Whether `p`, a point of edge `e`'s line or circle, is on the edge, and how far it is from
    /// the edge's ends.
    fn on_edge(&self, e: usize, p: Vec3) -> (Option<bool>, f64) {
        let Some(c) = self.curves.get(e) else {
            return (None, 0.0);
        };
        let ends = p.dist(c.point(0.0)).min(p.dist(c.point(c.end())));
        let t = c.param_of(p);
        let inside = match *c {
            Curve::Line { len, .. } => t > 0.0 && t < len,
            Curve::Arc { span, .. } => in_turn(t, 0.0, span) > 0.0,
        };
        ((ends > self.near()).then_some(inside), ends)
    }

    /// The point of a spot, where it is one of the boundary's.
    pub fn spot_point(&self, s: Spot) -> Option<Vec3> {
        match s {
            Spot::Face(f, uv) => {
                let p = self.surfs.get(f)?.point(uv[0], uv[1]);
                (self.on_face(f, p).0 == Some(true)).then_some(p)
            }
            Spot::Edge(e, t) => {
                let c = self.curves.get(e)?;
                Some(c.point(t.clamp(0.0, c.end())))
            }
            Spot::Point(i) => self.points.get(i).copied(),
        }
    }
}

/// How the interiors of two faces are searched (`zeros`: only for where the surfaces meet, the
/// stationary pairs having been taken).
#[derive(Clone, Copy)]
enum Job {
    /// Face `x` of side `sx`, searched over its parameters, against face `y` of the other side.
    Faces {
        sx: usize,
        x: usize,
        y: usize,
        zeros: bool,
    },
    /// Edge `e` of side `se` against face `f` of the other side.
    EdgeFace {
        se: usize,
        e: usize,
        f: usize,
        prof: Profile,
    },
    /// Edge `e` of the first part against the line or circle of edge `k` of the second.
    Edges {
        e: usize,
        k: usize,
        carrier: Surf,
        prof: Profile,
    },
}

/// What an edge is measured against: a face, or an edge with its curve.
enum On<'c> {
    Face(usize),
    Edge(usize, &'c Curve),
}

#[derive(Clone, Copy)]
enum Work {
    /// A pair of faces, edges or an edge and a face, not yet opened.
    Open(Kind2, usize, usize, usize),
    Cell {
        job: usize,
        lo: [f64; 2],
        hi: [f64; 2],
    },
    Span {
        job: usize,
        s0: f64,
        s1: f64,
    },
}

/// Which pair `Work::Open` stands for: two faces; an edge of the given side and a face of the
/// other; two edges.
#[derive(Clone, Copy)]
enum Kind2 {
    Faces,
    EdgeFace,
    Edges,
}

struct Item {
    lb: f64,
    work: Work,
}

impl PartialEq for Item {
    fn eq(&self, other: &Self) -> bool {
        self.lb.total_cmp(&other.lb) == Ordering::Equal
    }
}
impl Eq for Item {}
impl PartialOrd for Item {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Item {
    // Least bound first.
    fn cmp(&self, other: &Self) -> Ordering {
        other.lb.total_cmp(&self.lb)
    }
}

/// The two parts, the second placed in the first's frame.
pub(crate) struct Pair<'a> {
    pub sides: [Side<'a>; 2],
}

/// What [`Pair::distance`] found: a lower bound on the least distance between the boundaries
/// (the upper end within [`MARGIN`] of it when `exact`), and the best pairs of points found (on the
/// first part, on the second), best last.
pub(crate) struct Found {
    pub lower: f64,
    pub exact: bool,
    /// Whether the search was through: it had looked at everything that may come nearer than the
    /// best pair found, or stopped at a pair within the touch band. When not (out of steps),
    /// `lower` may be far below the distance.
    pub finished: bool,
    pub seeds: Vec<(Spot, Spot)>,
}

/// Most pairs of points kept for the witness search.
const SEEDS: usize = 8;

struct State {
    ub: f64,
    /// A lower bound for what could not be told exactly (a point within [`NEAR`] of a face's edges).
    floor: f64,
    /// Something asked for was not there ([`State::lost`]).
    lost: bool,
    seeds: Vec<(Spot, Spot)>,
    heap: BinaryHeap<Item>,
    jobs: Vec<Job>,
}

impl State {
    fn new() -> Self {
        Self {
            ub: f64::INFINITY,
            floor: f64::INFINITY,
            lost: false,
            seeds: Vec::new(),
            heap: BinaryHeap::new(),
            jobs: Vec::new(),
        }
    }

    fn offer(&mut self, d: f64, a: Spot, b: Spot) {
        if d < self.ub {
            self.ub = d;
            if self.seeds.len() >= SEEDS {
                self.seeds.remove(0);
            }
            self.seeds.push((a, b));
        }
    }

    /// `a`, `b` given as (on side `s`, on the other side).
    fn offer_from(&mut self, s: usize, d: f64, x: Spot, y: Spot) {
        if s == 0 {
            self.offer(d, x, y);
        } else {
            self.offer(d, y, x);
        }
    }

    /// Something asked for is not there: nothing is known of the distance any more.
    fn lost(&mut self) {
        self.floor = 0.0;
        self.lost = true;
    }

    /// The bound `lb` over a cell or interval within `r` of its middle, to be looked at further; `None`
    /// where it is too small for that, its bound then kept as what cannot be told nearer. (One at the
    /// end of a face, whose points are on neither side, would be halved for ever, and first of all
    /// where its bound is 0.)
    fn settle(&mut self, lb: f64, r: f64) -> Option<f64> {
        if r > 0.1 * GAP_EPS {
            return Some(lb);
        }
        self.floor = self.floor.min(lb);
        None
    }

    fn push(&mut self, lb: Option<f64>, work: Work) {
        if let Some(lb) = lb
            && lb < self.ub - MARGIN
        {
            self.heap.push(Item { lb, work });
        }
    }
}

/// How much the distance from a surface may change along an edge for the edge to be measured at
/// its ends alone (mm).
const FLAT: f64 = 0.25 * GAP_EPS;

/// Whether the distance from `surf` changes by no more than [`FLAT`] all along a curve whose
/// profile is `prof`, over `0..end`: then the curve's ends (its vertices, measured on their own)
/// are as near as any of its points, within that. The distance from a plane is the height; from a
/// surface of revolution a function of the height and the distance from the axis that changes no
/// faster than the point moves in their plane; from a sphere, of the distance from the centre.
fn flat(surf: &Surf, prof: &Profile, end: f64) -> bool {
    let (zr, qr) = (prof.z.range(0.0, end), prof.q.range(0.0, end));
    let dz = zr.hi - zr.lo;
    let (q0, q1) = (qr.lo.max(0.0), qr.hi.max(0.0));
    let root = q0.sqrt() + q1.sqrt();
    let drho = if root > 0.0 { (q1 - q0) / root } else { 0.0 };
    let change = match surf.kind {
        Kind::Plane => dz,
        Kind::Cylinder { .. } | Kind::Sphere { .. } => drho,
        Kind::Cone { .. } | Kind::Torus { .. } => dz.det_hypot(drho),
    };
    change <= FLAT
}

/// Points of `surf` nearest `x`, where `x` is on its axis or at its centre, or on a torus's core
/// circle, and they make a circle: three of them.
pub(crate) fn ring_points(surf: &Surf, x: Vec3) -> Vec<Vec3> {
    let f = &surf.f;
    let (z, _, e) = f.cyl(x);
    let at = |th: f64, rho: f64, h: f64| f.o + f.radial(th) * rho + f.a * h;
    let angles = [0.123, 2.217, 4.311];
    match surf.kind {
        Kind::Cylinder { r } => angles.iter().map(|th| at(*th, r, z)).collect(),
        Kind::Cone { half } if z > 0.0 => {
            let (sn, cs) = half.det_sin_cos();
            let t = z * cs;
            angles.iter().map(|th| at(*th, t * sn, t * cs)).collect()
        }
        Kind::Torus { big, small } => {
            if let Some(e) = e {
                // On the core circle: the circle of the tube about it.
                let tube = f.o + e * big;
                return angles
                    .iter()
                    .map(|ph| tube + (e * ph.det_cos() + f.a * ph.det_sin()) * small)
                    .collect();
            }
            let h = big.det_hypot(z);
            if h <= 0.0 {
                return Vec::new();
            }
            let (rho, zz) = (big - small * big / h, small * z / h);
            angles.iter().map(|th| at(*th, rho, zz)).collect()
        }
        _ => Vec::new(),
    }
}

impl<'a> Pair<'a> {
    pub fn new(a: &'a Curved, b: &'a Curved, b_to_a: &Rigid3) -> Self {
        Self {
            sides: [Side::new(a, &Rigid3::IDENTITY), Side::new(b, b_to_a)],
        }
    }

    /// The least distance between the boundaries, bracketed; the search stops early once two real
    /// points within `touch` of each other are found.
    pub fn distance(&self, touch: f64) -> Found {
        self.distance_within(touch, MAX_STEPS)
    }

    /// [`Self::distance`] in at most `most` steps.
    fn distance_within(&self, touch: f64, most: usize) -> Found {
        let mut st = State::new();
        self.points(&mut st);
        self.open_pairs(&mut st);
        let mut steps = 0usize;
        let mut finished = true;
        let top = loop {
            if st.ub <= touch {
                break st.heap.peek().map_or(f64::INFINITY, |i| i.lb);
            }
            let Some(item) = st.heap.pop() else {
                break f64::INFINITY;
            };
            if item.lb >= st.ub - MARGIN {
                break item.lb;
            }
            steps += 1;
            if steps > most {
                finished = false;
                break item.lb;
            }
            self.work(&mut st, item.work);
        };
        let lower = top.min(st.ub).min(st.floor).max(0.0);
        finished &= !st.lost;
        Found {
            lower,
            exact: finished && st.ub - lower <= MARGIN,
            finished,
            seeds: st.seeds,
        }
    }

    /// The first part (0) or the second.
    pub fn side(&self, s: usize) -> &Side<'a> {
        let [a, b] = &self.sides;
        if s == 0 { a } else { b }
    }

    /// Side `s`, then the other.
    fn facing(&self, s: usize) -> (&Side<'a>, &Side<'a>) {
        (self.side(s), self.side(1 - s))
    }

    /// Each part's points against the other's faces, edges and points, exactly.
    fn points(&self, st: &mut State) {
        for s in 0..2 {
            let (me, other) = self.facing(s);
            for (i, &p) in me.points.iter().enumerate() {
                if p.dist(other.center) - other.body.radius >= st.ub {
                    continue;
                }
                for (f, surf, center, face) in other.faces() {
                    if p.dist(center) - face.radius < st.ub {
                        self.point_face(st, s, (i, p), (f, surf, face));
                    }
                }
                for (e, c, center, edge) in other.edges() {
                    if p.dist(center) - edge.radius < st.ub {
                        let (t, q) = c.nearest(p);
                        st.offer_from(s, p.dist(q), Spot::Point(i), Spot::Edge(e, t));
                    }
                }
                if s == 0 {
                    for (j, &q) in other.points.iter().enumerate() {
                        st.offer(p.dist(q), Spot::Point(i), Spot::Point(j));
                    }
                }
            }
        }
    }

    /// Point `i` of side `s`, at `p`, against face `f` of the other.
    fn point_face(
        &self,
        st: &mut State,
        s: usize,
        (i, p): (usize, Vec3),
        (f, surf, face): (usize, &Surf, &Face),
    ) {
        let other = self.side(1 - s);
        let nr = surf.near(p);
        let g = nr.g.abs();
        if g >= st.ub {
            return;
        }
        if let Some(foot) = nr.foot {
            match other.on_face(f, foot).0 {
                Some(true) => st.offer_from(s, g, Spot::Point(i), Spot::Face(f, surf.param(foot))),
                None => st.floor = st.floor.min(g),
                Some(false) => {}
            }
        } else {
            // On the axis or at the centre (within rounding): the nearest points make a circle
            // (or the sphere). `g` is the exact distance from the whole surface, so the
            // bracket keeps it as its lower end: a ring point a hair off the true nearest one
            // does not raise it.
            let ring = ring_points(surf, p);
            if ring.is_empty() {
                // The sphere's centre: any point of the face is as near.
                match face.cells.iter().find(|c| c.inside) {
                    Some(c) => st.offer_from(
                        s,
                        g,
                        Spot::Point(i),
                        Spot::Face(f, [0.5 * (c.lo[0] + c.hi[0]), 0.5 * (c.lo[1] + c.hi[1])]),
                    ),
                    None => st.floor = st.floor.min(g),
                }
                return;
            }
            let mut unsure = false;
            for q in ring {
                match other.on_face(f, q).0 {
                    Some(true) => {
                        st.offer_from(s, p.dist(q), Spot::Point(i), Spot::Face(f, surf.param(q)));
                        st.floor = st.floor.min(g);
                        return;
                    }
                    None => unsure = true,
                    Some(false) => {}
                }
            }
            if unsure {
                st.floor = st.floor.min(g);
            }
        }
    }

    /// Every pair of faces, of an edge and a face, and of edges, that its spheres do not rule out.
    fn open_pairs(&self, st: &mut State) {
        let [a, b] = &self.sides;
        let sphere = |c1: Vec3, r1: f64, c2: Vec3, r2: f64| (c1.dist(c2) - r1 - r2).max(0.0);
        for (i, _, ca, fa) in a.faces() {
            if sphere(ca, fa.radius, b.center, b.body.radius) >= st.ub {
                continue;
            }
            for (j, _, cb, fb) in b.faces() {
                st.push(
                    Some(sphere(ca, fa.radius, cb, fb.radius)),
                    Work::Open(Kind2::Faces, 0, i, j),
                );
            }
        }
        for s in 0..2 {
            let (me, other) = self.facing(s);
            // A seam is inside its face: the face's own search covers it.
            for (e, _, ce, edge) in me.edges().filter(|e| !e.3.is_seam()) {
                if sphere(ce, edge.radius, other.center, other.body.radius) >= st.ub {
                    continue;
                }
                for (f, _, cf, face) in other.faces() {
                    st.push(
                        Some(sphere(ce, edge.radius, cf, face.radius)),
                        Work::Open(Kind2::EdgeFace, s, e, f),
                    );
                }
                if s == 0 {
                    for (k, _, ck, there) in other.edges().filter(|e| !e.3.is_seam()) {
                        st.push(
                            Some(sphere(ce, edge.radius, ck, there.radius)),
                            Work::Open(Kind2::Edges, 0, e, k),
                        );
                    }
                }
            }
        }
    }

    fn work(&self, st: &mut State, work: Work) {
        match work {
            Work::Open(kind, s, i, j) => self.open(st, kind, s, i, j),
            Work::Cell { job, lo, hi } => {
                let (hu, hv) = (hi[0] - lo[0], hi[1] - lo[1]);
                let surf = match st.jobs.get(job) {
                    Some(Job::Faces { sx, x, .. }) => self.side(*sx).surfs.get(*x),
                    _ => None,
                };
                let Some(surf) = surf else { return st.lost() };
                let sp = surf.spread(lo, hi);
                let halves = if sp.su * hu >= sp.sv * hv {
                    let m = lo[0] + 0.5 * hu;
                    [(lo, [m, hi[1]]), ([m, lo[1]], hi)]
                } else {
                    let m = lo[1] + 0.5 * hv;
                    [(lo, [hi[0], m]), ([lo[0], m], hi)]
                };
                for (l, h) in halves {
                    let lb = self.face_cell(st, job, l, h);
                    st.push(lb, Work::Cell { job, lo: l, hi: h });
                }
            }
            Work::Span { job, s0, s1 } => {
                let m = 0.5 * (s0 + s1);
                for (a, b) in [(s0, m), (m, s1)] {
                    let lb = self.span(st, job, a, b);
                    st.push(lb, Work::Span { job, s0: a, s1: b });
                }
            }
        }
    }

    fn open(&self, st: &mut State, kind: Kind2, s: usize, i: usize, j: usize) {
        match kind {
            Kind2::Faces => {
                let [a, b] = &self.sides;
                let (Some((sa, ca, fa)), Some((sb, cb, fb))) = (a.face(i), b.face(j)) else {
                    return st.lost();
                };
                // How far a point of either face is from its surface's frame origin.
                let reach = (ca.dist(sa.f.o) + fa.radius).max(cb.dist(sb.f.o) + fb.radius);
                let (pairs, zeros) = match plan(sa, sb, Near::new(reach)) {
                    Plan::Skip => return,
                    Plan::Pairs { pairs, zeros } => (pairs, zeros),
                    Plan::Search => (Vec::new(), false),
                };
                let search = pairs.is_empty() && !zeros;
                let zeros = zeros && !apart(sa, fa.levels(), sb, fb.levels());
                for (p, q) in pairs {
                    // Put back on the surfaces: a pair worked out for surfaces taken as sharing an
                    // axis may be a hair off them, and a distance offered is between real points.
                    let (p, q) = (sa.near(p).foot.unwrap_or(p), sb.near(q).foot.unwrap_or(q));
                    let d = p.dist(q);
                    if d >= st.ub {
                        continue;
                    }
                    match (a.on_face(i, p).0, b.on_face(j, q).0) {
                        (Some(true), Some(true)) => {
                            st.offer(d, Spot::Face(i, sa.param(p)), Spot::Face(j, sb.param(q)));
                        }
                        (Some(false), _) | (_, Some(false)) => {}
                        _ => st.floor = st.floor.min(d),
                    }
                }
                if !search && !zeros {
                    return;
                }
                // Search the face with fewer cells, or the one that is not a plane against a plane.
                let sx = match (sa.kind, sb.kind) {
                    (_, Kind::Plane) if !matches!(sa.kind, Kind::Plane) => 0,
                    (Kind::Plane, _) => 1,
                    _ if fa.cells.len() <= fb.cells.len() => 0,
                    _ => 1,
                };
                let (x, y, cells) = if sx == 0 {
                    (i, j, &fa.cells)
                } else {
                    (j, i, &fb.cells)
                };
                let job = st.jobs.len();
                st.jobs.push(Job::Faces {
                    sx,
                    x,
                    y,
                    zeros: !search,
                });
                for c in cells {
                    let lb = self.face_cell(st, job, c.lo, c.hi);
                    st.push(
                        lb,
                        Work::Cell {
                            job,
                            lo: c.lo,
                            hi: c.hi,
                        },
                    );
                }
            }
            Kind2::EdgeFace => {
                let (me, other) = self.facing(s);
                let (Some((curve, edge)), Some(surf)) = (me.edge(i), other.surfs.get(j)) else {
                    return st.lost();
                };
                let prof = profile(curve, surf);
                if flat(surf, &prof, curve.end()) {
                    return;
                }
                let job = st.jobs.len();
                st.jobs.push(Job::EdgeFace {
                    se: s,
                    e: i,
                    f: j,
                    prof,
                });
                for p in &edge.pieces {
                    let lb = self.span(st, job, p.s0, p.s1);
                    st.push(
                        lb,
                        Work::Span {
                            job,
                            s0: p.s0,
                            s1: p.s1,
                        },
                    );
                }
            }
            Kind2::Edges => {
                let [a, b] = &self.sides;
                let (Some((curve, edge)), Some(there)) = (a.edge(i), b.curves.get(j)) else {
                    return st.lost();
                };
                let carrier = there.carrier();
                let prof = profile(curve, &carrier);
                if flat(&carrier, &prof, curve.end()) {
                    return;
                }
                let job = st.jobs.len();
                st.jobs.push(Job::Edges {
                    e: i,
                    k: j,
                    carrier,
                    prof,
                });
                for p in &edge.pieces {
                    let lb = self.span(st, job, p.s0, p.s1);
                    st.push(
                        lb,
                        Work::Span {
                            job,
                            s0: p.s0,
                            s1: p.s1,
                        },
                    );
                }
            }
        }
    }

    /// A cell of a face against another face's surface: `None` where it cannot hold a pair nearer
    /// than the edges or the other pairs give (wholly off its face, wholly over the other face's
    /// outside, no point where the distance is stationary, or, searching for where the surfaces
    /// meet, wholly on one side), else a lower bound on the distance over it. A real pair at its
    /// middle is offered.
    fn face_cell(&self, st: &mut State, job: usize, lo: [f64; 2], hi: [f64; 2]) -> Option<f64> {
        let Some(Job::Faces { sx, x, y, zeros }) = st.jobs.get(job).copied() else {
            st.lost();
            return None;
        };
        let (me, other) = self.facing(sx);
        let (Some(sxf), Some(syf)) = (me.surfs.get(x), other.surfs.get(y)) else {
            st.lost();
            return None;
        };
        let (hu, hv) = (0.5 * (hi[0] - lo[0]), 0.5 * (hi[1] - lo[1]));
        let m = [lo[0] + hu, lo[1] + hv];
        let (p, pu, pv) = sxf.d1(m[0], m[1]);
        let sp = sxf.spread(lo, hi);
        let r = sp.su * hu + sp.sv * hv;
        let (on_x, ex) = me.on_face(x, p);
        if ex > r {
            // No edge comes into the cell: it is all on the face or all off it, and where its middle
            // is not told (its path passes an edge's end) another of its points is asked.
            let side = on_x.or_else(|| {
                [(0.31, 0.47), (-0.43, 0.29), (0.37, -0.61), (-0.53, -0.41)]
                    .iter()
                    .find_map(|(a, b)| me.on_face(x, sxf.point(m[0] + a * hu, m[1] + b * hv)).0)
            });
            if side == Some(false) {
                return None;
            }
        }
        let nr = syf.near(p);
        let g = nr.g.abs();
        let hb = syf.hess_bound(&nr, r);
        if hb.is_none() && other.cut_off(y, p, r) {
            return None;
        }
        if let Some(foot) = nr.foot {
            let (on_y, ey) = other.on_face(y, foot);
            if let Some(hb) = hb
                && on_y == Some(false)
                && ey > (1.0 + (g + r) * hb) * r
            {
                return None;
            }
            if on_x == Some(true) && on_y == Some(true) {
                st.offer_from(sx, g, Spot::Face(x, m), Spot::Face(y, syf.param(foot)));
            }
        }
        // The distance to the other surface over the cell: from the first derivatives at the
        // middle and bounds on the second (the surface's distance is smooth over the ball holding
        // the cell); a bound above 0 also tells the cell is wholly on one side of the surface.
        let mut lb = (g - r).max(0.0);
        let mut stationary = true;
        if let (Some(hb), Some(n)) = (hb, nr.n) {
            let (fu, fv) = (n.dot(pu).abs(), n.dot(pv).abs());
            let kuu = hb * sp.su * sp.su + sp.uu;
            let kuv = hb * sp.su * sp.sv + sp.uv;
            let kvv = hb * sp.sv * sp.sv + sp.vv;
            stationary = fu <= kuu * hu + kuv * hv && fv <= kuv * hu + kvv * hv;
            lb = lb.max(
                g - fu * hu - fv * hv - 0.5 * (kuu * hu * hu + 2.0 * kuv * hu * hv + kvv * hv * hv),
            );
        }
        let one_side = g > r || lb > 0.0;
        if one_side && (zeros || !stationary) {
            return None;
        }
        st.settle(lb, r)
    }

    /// An interval of an edge against a face's surface or another edge's line or circle, the same
    /// way as [`Self::face_cell`].
    fn span(&self, st: &mut State, job: usize, s0: f64, s1: f64) -> Option<f64> {
        let found = st.jobs.get(job).and_then(|job| match *job {
            Job::EdgeFace { se, e, f, prof } => {
                let (me, other) = self.facing(se);
                Some((
                    se,
                    e,
                    me.curves.get(e)?,
                    *other.surfs.get(f)?,
                    prof,
                    On::Face(f),
                ))
            }
            Job::Edges {
                e,
                k,
                carrier,
                prof,
            } => {
                let (me, other) = self.facing(0);
                Some((
                    0,
                    e,
                    me.curves.get(e)?,
                    carrier,
                    prof,
                    On::Edge(k, other.curves.get(k)?),
                ))
            }
            Job::Faces { .. } => None,
        });
        let Some((s, e, c, surf, prof, against)) = found else {
            st.lost();
            return None;
        };
        let other = self.side(1 - s);
        let h = 0.5 * (s1 - s0);
        let m = s0 + h;
        let x = c.point(m);
        let r = c.speed() * h;
        let nr = surf.near(x);
        let g = nr.g.abs();
        let hb = surf.hess_bound(&nr, r);
        if let On::Face(f) = against
            && hb.is_none()
            && other.cut_off(f, x, r)
        {
            return None;
        }
        if let Some(foot) = nr.foot {
            let (on, away, there) = match against {
                On::Face(f) => {
                    let (on, d) = other.on_face(f, foot);
                    (on, d, Spot::Face(f, surf.param(foot)))
                }
                On::Edge(k, curve) => {
                    let (on, d) = other.on_edge(k, foot);
                    (on, d, Spot::Edge(k, curve.param_of(foot)))
                }
            };
            if let Some(hb) = hb
                && on == Some(false)
                && away > (1.0 + (g + r) * hb) * r
            {
                return None;
            }
            if on == Some(true) {
                st.offer_from(s, g, Spot::Edge(e, m), there);
            }
        }
        let mut lb = (g - r).max(0.0);
        let mut stationary = true;
        let al = along(&surf, &prof, s0, s1);
        if let Some(k) = al.k {
            let f1 = al.f1.abs();
            stationary = f1 <= k * h;
            lb = lb.max(g - f1 * h - 0.5 * k * h * h);
        }
        if (g > r || lb > 0.0) && !stationary {
            return None;
        }
        st.settle(lb, r)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{TOUCH, cube};
    use super::*;

    /// Two cubes 0.25 apart. Given its steps the search is through, and exact; with none it ends with a
    /// bound that says so, never above the distance. Within the touch band it stops at the first
    /// pair that near, and that is through.
    #[test]
    fn a_search_out_of_steps_says_so() {
        let cube = cube(5.0);
        let at = |x: f64| Rigid3 {
            shift: Vec3::new(x, 1.0, -2.0),
            ..Rigid3::IDENTITY
        };
        let pair = |x: f64| Pair::new(&cube, &cube, &at(x));
        let through = pair(10.25).distance(TOUCH);
        assert!(through.finished && through.exact);
        assert!((through.lower - 0.25).abs() <= GAP_EPS);
        let cut_short = pair(10.25).distance_within(TOUCH, 0);
        assert!(!cut_short.finished && !cut_short.exact);
        assert!(cut_short.lower <= 0.25, "{}", cut_short.lower);
        let touching = pair(10.0 + 0.5 * TOUCH).distance_within(TOUCH, 0);
        assert!(touching.finished && touching.lower <= 0.5 * TOUCH + GAP_EPS);
    }

    /// Work on what is not there leaves nothing known of the distance, and the state says so.
    #[test]
    fn a_search_that_misses_a_feature_says_so() {
        let cube = cube(5.0);
        let pair = Pair::new(&cube, &cube, &Rigid3::IDENTITY);
        let mut st = State::new();
        pair.open(&mut st, Kind2::Faces, 0, 6, 0);
        assert!(st.lost && st.floor <= 0.0);
    }
}
