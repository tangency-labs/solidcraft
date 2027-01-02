//! Continuity-driven bridging surfaces: one B-spline face that leaves one surface and arrives at
//! another with a requested continuity (G0 up to G3, [`Construction::Bridge`]). This is the core the Blend, Boundary and
//! Match surfaces are built on.
//!
//! A bridge is a tensor product. Across it (v) every station's cross-section is a Bézier whose
//! leading control points reproduce the support surface's derivatives — the Hermite rows — so the
//! finished face carries the requested continuity by construction: one control row per condition
//! (position, tangent, curvature, change of curvature). Along it (u) those cross-sections are
//! interpolated by a cubic, so the face passes through every station exactly. Every condition is
//! stated against the support surface's own derivatives measured along the direction the bridge
//! leaves in, which makes G2 the curvature vector and G3 the way that curvature vector changes
//! along that direction (its normal part: what a surface-to-surface match can hold).
//!
//! The support surface's parameter line leaves each station at unit speed in the leave
//! direction. Its derivatives give the curvature vector and the arc-length derivative of
//! curvature. Open spline spans supply these derivatives directly, including at corners. Where a
//! face's boundary runs along a knot of its spline, the span on the face's side of it does.
//! Other supports and interior knots use the five-point stencils on the support.

use cad_geom::det::DetMath;
use cad_geom::rim_pairing;
use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::eval_surface::{ExactSurface, line_derivatives};
use solidcore_ops::query::Query;
use solidcore_record::Vec3;
use solidcore_record::brep::{Brep, Loop};
use solidcraft_geom::bspline::{CurveN, HPoint, NurbsSurface};
use solidcraft_geom::prelude::*;
use solidcraft_kernel_api::modelling::BLEND_FIT;

use crate::body::Body;
use crate::continuity_order::Construction;
pub use crate::continuity_order::Continuity;
use crate::surfaces::Chain;
use crate::validation::Candidate;
use crate::{KernelError, Result};

pub use solidcraft_kernel_api::op_values::Frame;

/// The edges of `body` picked by points on them, chained: each runs on from the last, and the
/// chain may close. Each is an edge of the body's record (its index) with whether the chain runs
/// along it. Used with [`frames`], whose chain must be a chain of one face's own edges.
pub fn chain(body: &Body, at: &[Vec3]) -> Result<Chain> {
    chain_picked(body, at).map(|(chain, _)| chain)
}

/// [`chain`], with the edge each point picked (its index in the body's edge order), one per point
/// in `at`: what a caller that names an edge by its pick finds in the chain.
pub fn chain_picked(body: &Body, at: &[Vec3]) -> Result<(Chain, Vec<usize>)> {
    body.require_brep("blend")?;
    if at.is_empty() || at.len() > 10_000 || at.iter().any(|p| !p.is_finite()) {
        return Err(KernelError::Invalid("pick 1 to 10000 points on the edges of a chain".into()));
    }
    let r = body.record();
    let mut picked: Vec<usize> = Vec::with_capacity(at.len());
    let mut pool: Vec<usize> = Vec::new();
    // Each picked edge's number in the pick (from 1, its first pick), for a refusal to name it.
    let mut number: Vec<usize> = Vec::new();
    for (k, e) in crate::surfaces::edges_picked(body, at).into_iter().enumerate() {
        let e = e.ok_or_else(|| KernelError::Invalid("no edge near a picked point".to_string()))?;
        picked.push(e);
        if !pool.contains(&e) {
            pool.push(e);
            number.push(k + 1);
        }
    }
    // Each edge once, as the chain is made of them; `picked` stays one per point.
    let distinct = pool.clone();
    let numbered = |e: usize| distinct.iter().position(|x| *x == e).and_then(|i| number.get(i).copied()).unwrap_or(0);
    let ends = |e: usize| r.edges.get(e).map(|x| x.vertices).ok_or_else(|| KernelError::Invalid("an edge reference".into()));
    let first = pool.remove(0);
    let mut chain = vec![(first, true)];
    // The picks need not be given in order: run forward from the first edge, then backwards.
    let mut end = ends(first)?[1];
    while let Some(k) = pool.iter().position(|e| ends(*e).is_ok_and(|v| v.contains(&end))) {
        let e = pool.remove(k);
        let [a, z] = ends(e)?;
        let forward = a == end;
        end = if forward { z } else { a };
        chain.push((e, forward));
    }
    let mut start = ends(first)?[0];
    while let Some(k) = pool.iter().position(|e| ends(*e).is_ok_and(|v| v.contains(&start))) {
        let e = pool.remove(k);
        let [a, z] = ends(e)?;
        let forward = z == start;
        start = if forward { a } else { z };
        chain.insert(0, (e, forward));
    }
    if !pool.is_empty() {
        return Err(KernelError::Invalid(not_running_on(r, &chain, [start, end], &pool, &distinct, numbered)));
    }
    Ok((chain, picked))
}

/// The open loop edge `edge` of `body` (the record's edge index, which is the display's) lies on
/// (the open-loop pick): when `edge` bounds one face (an edge
/// of a sheet's boundary, or of a hole in it), every edge that bounds one face and runs on from it,
/// vertex by vertex, round to it again, `edge` first and then in order round the loop. `None` when
/// `edge` bounds two faces or none, when the open edges at a vertex on the way branch (more than
/// two meet) or end (the loop does not close), and for a mesh body: the pick is then the edge
/// alone. Read from the record's topology alone (each edge's uses and end vertices).
pub fn open_loop_of_edge(body: &Body, edge: usize) -> Option<Vec<usize>> {
    if body.is_mesh() {
        return None;
    }
    let r = body.record();
    if r.edges.get(edge).is_none_or(|x| x.uses.len() != 1) {
        return None;
    }
    // Each vertex's open edges: an edge closed on one vertex is listed there twice.
    let mut at: std::collections::BTreeMap<u32, Vec<usize>> = std::collections::BTreeMap::new();
    for (e, x) in r.edges.iter().enumerate().filter(|(_, x)| x.uses.len() == 1) {
        for v in x.vertices {
            at.entry(v).or_default().push(e);
        }
    }
    let [start, mut v] = r.edges.get(edge)?.vertices;
    // The walk checks each vertex it passes; the one it starts and ends at is checked here.
    if at.get(&start).is_none_or(|x| x.len() != 2) {
        return None;
    }
    let mut out = vec![edge];
    let mut prev = edge;
    // Each step takes a new edge, so the walk ends within the edge count.
    while v != start {
        let next = match at.get(&v).map(Vec::as_slice) {
            Some(&[a, b]) if a == prev => b,
            Some(&[a, b]) if b == prev => a,
            _ => return None,
        };
        if out.contains(&next) || out.len() >= r.edges.len() {
            return None;
        }
        out.push(next);
        let [p, q] = r.edges.get(next)?.vertices;
        v = if p == v { q } else { p };
        prev = next;
    }
    Some(out)
}

/// The refusal of picked edges that do not run on from one another (#35276): which two picked
/// edges (numbered from 1 in the order picked) stop short of each other, how far apart their ends
/// are, and, when unpicked edges of the body join them across that gap, that picking those joins
/// them. A left-over edge that meets the run at one of its corners is named as a fork instead.
fn not_running_on(r: &Brep, chain: &Chain, ends: [u32; 2], rest: &[usize], picked: &[usize], numbered: impl Fn(usize) -> usize) -> String {
    const PLAIN: &str = "the picked edges do not run on from one another";
    // A left-over edge that starts at a corner the run already passes through is a fork, not a
    // gap: the nearest run end is then a whole edge away, and no edge between them is missing.
    let on_run = |v: u32| chain.iter().any(|(e, _)| r.edges.get(*e).is_some_and(|x| x.vertices.contains(&v)));
    if let Some(&fork) = rest.iter().find(|e| r.edges.get(**e).is_some_and(|x| x.vertices.iter().any(|v| on_run(*v)))) {
        return format!(
            "{PLAIN}: picked edge {} (numbered from 1 in the order picked) forks off at a corner where two of the others already meet",
            numbered(fork)
        );
    }
    let Ok(Some(gap)) = solidcore_ops::pick::chain_gap(r, ends, rest, picked) else { return PLAIN.into() };
    let run_end = if gap.end == 0 { chain.first() } else { chain.last() };
    let Some(&(near, _)) = run_end else { return PLAIN.into() };
    let (mut a, mut b) = (numbered(near), numbered(gap.edge));
    if a > b {
        std::mem::swap(&mut a, &mut b);
    }
    let mut text = format!("{PLAIN}: picked edges {a} and {b} (numbered from 1 in the order picked) end {} mm apart", mm(gap.distance));
    match gap.between.len() {
        0 => {}
        1 => text.push_str("; the body's edge between them is not picked: pick it too to join them"),
        n => text.push_str(&format!("; the body's {n} edges between them are not picked: pick them too to join them")),
    }
    text
}

/// A length in mm for a message: to the thousandth, or in two significant figures below that.
fn mm(v: f64) -> String {
    if v >= 0.001 { format!("{v:.3}") } else { format!("{v:.1e}") }
}

/// The edges of `body` a path, rail or boundary pick of edges `edges` (the record's edge indices,
/// which are the display's) stands for with its curve chain: the picked edges (each once, in
/// order), then every edge that continues one of them within `angle` radians at a shared vertex,
/// and so on, stopping at a branch (`solidcore_ops::tangent::curve_chain_ordered`). Unlike a
/// blend's chain ([`crate::tangent_chain_edges`]) the faces play no part.
pub fn curve_chain_of_edges(body: &Body, edges: &[usize], angle: f64) -> Result<Vec<usize>> {
    body.require_brep("an edge chain")?;
    let count = body.record().edges.len();
    if edges.is_empty() || edges.len() > 10_000 || edges.iter().any(|&e| e >= count) {
        return Err(KernelError::Invalid("pick 1 to 10000 edges of the body".into()));
    }
    let form = body.ops_body().ok_or_else(|| KernelError::Failed("an edge chain: the body is no SMLib body".into()))?;
    let (ops, order) = &*form;
    solidcore_ops::tangent::curve_chain_ordered(ops, order, edges, angle)
        .map(|chain| chain.members)
        .map_err(|e| KernelError::Failed(format!("an edge chain: {e}")))
}

/// The faces of `body` a pick of faces `faces` (the record's face indices, which are the
/// display's) stands for with its tangent ring: the picked faces (each once, in order), then every
/// face joined to one of them across a smooth edge (its two faces meeting within `angle` radians
/// all along it), and so on (`solidcore_ops::tangent::tangent_face_chain_ordered`): a part's side
/// of flats and rounds tangent to each other, from any one of them.
pub fn tangent_face_chain_of_faces(body: &Body, faces: &[usize], angle: f64) -> Result<Vec<usize>> {
    tangent_face_chain_and_undecided(body, faces, angle).map(|(members, _)| members)
}

/// [`tangent_face_chain_of_faces`] with the edges it stopped at undecided: the edges (the record's
/// indices, which are the display's) where the kernel could not tell whether the two faces meet
/// within `angle`. They joined nothing, so the chain may be short of the faces across them.
pub fn tangent_face_chain_and_undecided(body: &Body, faces: &[usize], angle: f64) -> Result<(Vec<usize>, Vec<usize>)> {
    body.require_brep("a face chain")?;
    let count = body.record().faces.len();
    if faces.is_empty() || faces.len() > 10_000 || faces.iter().any(|&f| f >= count) {
        return Err(KernelError::Invalid("pick 1 to 10000 faces of the body".into()));
    }
    let form = body.ops_body().ok_or_else(|| KernelError::Failed("a face chain: the body is no SMLib body".into()))?;
    let (ops, order) = &*form;
    solidcore_ops::tangent::tangent_face_chain_ordered(ops, order, faces, angle)
        .map(|chain| (chain.members, chain.undecided))
        .map_err(|e| KernelError::Failed(format!("a face chain: {e}")))
}

/// Whether a chain of `body`'s edges closes back on itself.
pub fn chain_closes(body: &Body, chain: &Chain) -> bool {
    closes(body.record(), chain)
}

fn closes(r: &Brep, chain: &Chain) -> bool {
    let end = |(e, forward): (usize, bool), head: bool| r.edges.get(e).map(|x| if forward == head { x.vertices[1] } else { x.vertices[0] });
    let (Some(first), Some(last)) = (chain.first(), chain.last()) else { return false };
    end(*first, false).is_some() && end(*first, false) == end(*last, true)
}

/// A point of a [`ChainLine`]'s polyline: where it is, its arclength along the chain, the chain
/// edge (its index in the chain) the segment from it runs along, and that edge's curve parameter
/// there.
#[derive(Clone, Copy)]
struct Sample {
    p: Vec3,
    s: f64,
    edge: usize,
    t: f64,
}

/// A point on a [`ChainLine`] read on its edge's own curve: where it is, the chain edge (its index
/// in the chain) it is on, and that edge's curve parameter there.
#[derive(Clone, Copy, Debug)]
struct Station {
    p: Vec3,
    edge: usize,
    t: f64,
}

/// A chain of edges measured by arclength through a fine polyline on it, so that a station is read
/// on the edge's own curve, not on a chord. A chain that closes ends back on its first point. Each
/// edge's curve is walked the way the chain runs along it.
struct ChainLine {
    curves: Vec<(ExactCurve, [f64; 2])>,
    samples: Vec<Sample>,
    closed: bool,
}

impl ChainLine {
    fn of(body: &Body, chain: &Chain) -> Result<ChainLine> {
        /// Samples per edge used for the length table.
        const PER_EDGE: usize = 64;
        let r = body.record();
        let mut samples: Vec<Sample> = Vec::with_capacity(chain.len() * (PER_EDGE + 1) + 1);
        let mut curves = Vec::with_capacity(chain.len());
        let push = |samples: &mut Vec<Sample>, p: Vec3, edge: usize, t: f64| {
            let s = samples.last().map_or(0.0, |last| last.s + last.p.dist(p));
            samples.push(Sample { p, s, edge, t });
        };
        let fail = || KernelError::Failed("bridge: an edge has no point".into());
        for (i, &(e, forward)) in chain.iter().enumerate() {
            let edge = r.edges.get(e).ok_or_else(|| KernelError::Invalid("an edge reference".into()))?;
            let c = ExactCurve::read(edge.parameters()).map_err(|err| KernelError::Failed(format!("bridge: {err}")))?;
            let [t0, t1] = edge.interval;
            let (a, z) = if forward { (t0, t1) } else { (t1, t0) };
            for k in 0..=PER_EDGE {
                // The segment that starts at this point: along this edge, or the zero-length join
                // to the next edge.
                let t = a + (z - a) * k as f64 / PER_EDGE as f64;
                push(&mut samples, c.point(t).ok_or_else(fail)?, i, t);
            }
            curves.push((c, [a, z]));
        }
        let closed = closes(r, chain);
        if closed && let (Some(first), Some(last)) = (samples.first().copied(), samples.last().copied()) {
            push(&mut samples, first.p, last.edge, last.t);
        }
        let line = ChainLine { curves, samples, closed };
        let total = line.length();
        if !(total > 1e-9) || !total.is_finite() {
            return Err(KernelError::Invalid("the edge chain has no length".into()));
        }
        Ok(line)
    }

    fn length(&self) -> f64 {
        self.samples.last().map_or(0.0, |x| x.s)
    }

    fn point(&self, edge: usize, t: f64) -> Result<Vec3> {
        self.curves.get(edge).and_then(|(c, _)| c.point(t)).ok_or_else(|| KernelError::Failed("bridge: sample".into()))
    }

    /// The station at arclength `s` (wrapped round a closed chain, clamped on an open one).
    fn at(&self, s: f64) -> Result<Station> {
        let total = self.length();
        let s = if self.closed { s.rem_euclid(total) } else { s.clamp(0.0, total) };
        let hi = self.samples.partition_point(|x| x.s < s).clamp(1, self.samples.len().saturating_sub(1));
        let fail = || KernelError::Failed("bridge: sample".into());
        let (lo, hi) = (self.samples.get(hi - 1).ok_or_else(fail)?, self.samples.get(hi).ok_or_else(fail)?);
        let span = hi.s - lo.s;
        // The zero-length join between two edges: the end of the edge it belongs to.
        let t = if span > 1e-12 && lo.edge == hi.edge { lo.t + (hi.t - lo.t) * ((s - lo.s) / span).clamp(0.0, 1.0) } else { lo.t };
        Ok(Station { p: self.point(lo.edge, t)?, edge: lo.edge, t })
    }

    /// `count` stations evenly along the chain, from arclength `start` (a closed chain's seam; an
    /// open chain always runs end to end), forwards or backwards. A closed chain's last station is
    /// back on its first.
    fn stations(&self, count: usize, start: f64, backwards: bool) -> Result<Vec<Station>> {
        let total = self.length();
        let start = if self.closed {
            start
        } else if backwards {
            total
        } else {
            0.0
        };
        let sign = if backwards { -1.0 } else { 1.0 };
        (0..count).map(|i| self.at(start + sign * total * i as f64 / (count.max(2) - 1) as f64)).collect()
    }

    /// The stations of an open chain at `fractions` of its length, run from its start or, with
    /// `backwards`, from its end.
    fn stations_at(&self, fractions: &[f64], backwards: bool) -> Result<Vec<Station>> {
        let total = self.length();
        fractions.iter().map(|f| self.at(if backwards { total * (1.0 - f) } else { total * f })).collect()
    }

    /// Where the chain passes from one edge to the next, as fractions of its length from its start
    /// (from its end when run `backwards`).
    fn joints(&self, backwards: bool) -> Vec<f64> {
        let total = self.length();
        self.samples
            .windows(2)
            .filter_map(|w| w.first().zip(w.get(1)))
            .filter(|(a, b)| a.edge != b.edge)
            .map(|(_, b)| if backwards { 1.0 - b.s / total } else { b.s / total })
            .collect()
    }

    /// The arclength of the one vertex of a closed chain of a single edge (a circle's rim), when
    /// arclength `s` lies within `reach` of it round the chain. `None` for a chain of several edges.
    fn only_vertex_near(&self, s: f64, reach: f64) -> Option<f64> {
        // the edge's first sample is the vertex it starts at
        let first = self.samples.first().filter(|_| self.curves.len() == 1)?;
        let total = self.length();
        let round = (s - first.s).rem_euclid(total);
        (round.min(total - round) <= reach).then_some(first.s)
    }

    /// The chain edges `p` (a station on chain edge `edge`) lies on: that edge, and the edge before
    /// or after it when `p` is on the vertex they share.
    fn edges_at(&self, p: Vec3, edge: usize) -> [Option<usize>; 3] {
        let count = self.curves.len();
        let tol = self.length() * 1e-9 + 1e-12;
        let Some((curve, [a, z])) = self.curves.get(edge) else { return [Some(edge), None, None] };
        let at = |t: f64| curve.point(t).is_some_and(|q| q.dist(p) <= tol);
        let before = at(*a).then(|| edge.checked_sub(1).or(self.closed.then(|| count.saturating_sub(1)))).flatten();
        let after = at(*z).then(|| Some(edge + 1).filter(|e| *e < count).or(self.closed.then_some(0))).flatten();
        [Some(edge), before, after]
    }

    /// Where stations start from `seam` (a point on the chain), and whether they run backwards: a
    /// closed chain starts at it, an open one runs from the end it is nearer.
    fn start_at_seam(&self, seam: Vec3) -> (f64, bool) {
        let s = self.nearest(seam);
        if self.closed { (s, false) } else { (0.0, s > self.length() / 2.0) }
    }

    /// The arclength of the chain's point nearest `p`, and how far `p` is from the chain: the
    /// nearest point of the fine polyline, then refined on that edge's own curve between the
    /// samples either side (golden-section search).
    fn nearest_with_distance(&self, p: Vec3) -> (f64, Option<f64>) {
        let closing_idx = self.closed.then(|| self.samples.len().saturating_sub(2));
        let mut best = (f64::INFINITY, 0.0, 0usize, 0.0, 0.0, false);
        for (idx, w) in self.samples.windows(2).enumerate() {
            let (Some(a), Some(b)) = (w.first(), w.get(1)) else { continue };
            let len = a.p.dist(b.p);
            let f = if len > 1e-12 { ((p - a.p).dot(b.p - a.p) / (len * len)).clamp(0.0, 1.0) } else { 0.0 };
            let d = p.dist(a.p + (b.p - a.p) * f);
            if d < best.0 && a.edge == b.edge {
                best = (d, a.s + len * f, a.edge, a.t, b.t, closing_idx == Some(idx));
            }
        }
        let (chord, s, edge, ta, tb, at_closing) = best;
        if !chord.is_finite() {
            return (s, None);
        }
        let on_curve = self.curves.get(edge).and_then(|(c, [start, end])| {
            let d = |t: f64| c.point(t).map_or(f64::INFINITY, |q| q.dist(p));
            let (mut lo, mut hi) = (ta.min(tb).max(start.min(*end)), ta.max(tb).min(start.max(*end)));
            if lo > hi {
                return None;
            }
            let ends = d(lo).min(d(hi));
            let g = 0.5 * (5f64.sqrt() - 1.0);
            for _ in 0..80 {
                let (x, y) = (hi - g * (hi - lo), lo + g * (hi - lo));
                if d(x) < d(y) {
                    hi = y;
                } else {
                    lo = x;
                }
            }
            Some(ends.min(d(0.5 * (lo + hi)))).filter(|x| x.is_finite())
        });
        let on_curve = if at_closing {
            let seam_start = self.samples.first().and_then(|first| self.point(first.edge, first.t).ok()).map(|q| q.dist(p)).filter(|x| x.is_finite());
            match (on_curve, seam_start) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            }
        } else {
            on_curve
        };
        // The chord locates a candidate interval. Only a point on the trimmed curve measures the gap.
        (s, on_curve)
    }

    /// The arclength of the chain's point nearest `p`.
    fn nearest(&self, p: Vec3) -> f64 {
        self.nearest_with_distance(p).0
    }

    /// The middle of the chain: a closed chain's centroid (what it surrounds), an open chain's
    /// point halfway along.
    fn middle(&self) -> Result<Vec3> {
        if !self.closed {
            return Ok(self.at(self.length() / 2.0)?.p);
        }
        let mut sum = Vec3::ZERO;
        let mut weight = 0.0;
        for w in self.samples.windows(2) {
            let (Some(a), Some(b)) = (w.first(), w.get(1)) else { continue };
            let len = a.p.dist(b.p);
            sum += (a.p + b.p) * (0.5 * len);
            weight += len;
        }
        Ok(sum * (1.0 / weight.max(1e-300)))
    }

    /// The way the edge `station` is on runs there, of any length: its curve's first derivative,
    /// from the edge's start to its end whichever way the chain runs along it.
    fn tangent(&self, station: &Station) -> Result<Vec3> {
        self.curves
            .get(station.edge)
            .and_then(|(c, _)| c.derivs(station.t))
            .map(|(_, d1)| d1)
            .ok_or_else(|| KernelError::Failed("bridge: the chain has no direction at a station".into()))
    }

    /// `station` as a point of chain edge `edge`: itself on its own edge, on another edge the end
    /// of that edge it is at ([`ChainLine::edges_at`]).
    fn on_edge(&self, station: &Station, edge: usize) -> Option<Station> {
        if edge == station.edge {
            return Some(*station);
        }
        let (curve, ends) = self.curves.get(edge)?;
        let off = |t: f64| curve.point(t).map_or(f64::INFINITY, |q| q.dist(station.p));
        let t = ends.iter().copied().min_by(|a, b| off(*a).total_cmp(&off(*b)))?;
        Some(Station { p: station.p, edge, t })
    }
}

/// Whether the boundary of face `face` runs along its edge `edge` (`Some(true)`) or against it.
/// `None` unless the face uses the edge just once: a seam has the face on both sides.
pub(crate) fn boundary_runs_along(r: &Brep, face: usize, edge: usize) -> Option<bool> {
    let mut uses = r
        .faces
        .get(face)?
        .loops
        .iter()
        .filter_map(|l| match l {
            Loop::Edges { edges } => Some(edges),
            Loop::Vertex { .. } => None,
        })
        .flatten()
        .filter(|u| u.edge as usize == edge);
    let first = uses.next()?;
    uses.next().is_none().then_some(first.forward)
}

/// How a side of a bridge leaves its chain at each station.
#[derive(Clone, Copy, Debug)]
enum Leave<'a> {
    /// Along the direction, projected into the tangent plane.
    Along(Vec3),
    /// Square to the chain in the tangent plane: away from the face where the side says which
    /// way its loop runs, else on the side the direction points to.
    Across(Vec3),
    /// Along each station's own direction, projected as [`Leave::Along`]'s.
    Each(&'a [Vec3]),
}

/// The face a side of a blend continues from along one chain edge, and whether that face's loop
/// runs along the edge from its start (`None`: not read, for a side that leaves on the side of a
/// direction or along it). Loops run counter-clockwise about the surface's natural normal, so
/// past the edge lies along the loop × that normal.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Side {
    face: usize,
    forward: Option<bool>,
    /// How the face's boundary runs along the edge ([`boundary_runs_along`]): at a knot along it
    /// the surface is read on the side the face keeps. `None` reads neither side first.
    run: Option<bool>,
}

/// What a side of a bridge goes on from along its chain.
#[derive(Clone, Copy, Debug)]
pub enum Beside {
    /// The body's face of this number.
    Face(usize),
    /// A mirror plane the chain lies in, left square to it in this unit direction.
    Mirror(Vec3),
}

/// The frame of a side that leaves a mirror plane square at `p`, in the unit direction `leave`: as
/// one that goes on from a flat face.
fn square_frame(p: Vec3, leave: Vec3) -> Frame {
    Frame { p, leave, bend: Vec3::ZERO, bend_change: Vec3::ZERO }
}

/// [`frames`] along a `chain` of `body`'s edges in a mirror plane, which the bridge leaves square
/// in the unit direction `leave`.
pub fn frames_square(body: &Body, chain: &Chain, leave: Vec3, count: usize) -> Result<Vec<Frame>> {
    if !(2..=4097).contains(&count) {
        return Err(KernelError::Invalid("a bridge needs 2 to 4097 stations".into()));
    }
    let stations = ChainLine::of(body, chain)?.stations(count, 0.0, false)?;
    Ok(stations.into_iter().map(|s| square_frame(s.p, leave)).collect())
}

/// The support surface's frames along `chain` (a chain of edges of `body`'s face `face`), for a
/// bridge that leaves in direction `leave` (projected into the tangent plane at each station).
/// Along an edge only this face uses, a knot is read on the side the face keeps. Along an edge it
/// shares, both faces read a knot alike, so two pieces of one surface agree there.
pub fn frames(body: &Body, face: usize, chain: &Chain, leave: Vec3, count: usize) -> Result<Vec<Frame>> {
    if !(2..=4097).contains(&count) {
        return Err(KernelError::Invalid("a bridge needs 2 to 4097 stations".into()));
    }
    let line = ChainLine::of(body, chain)?;
    let stations = line.stations(count, 0.0, false)?;
    let r = body.record();
    frames_on(r, &free_sides(r, face, chain), &stations, &line, Leave::Along(leave), &[])
}

/// Face `face` as the side of each edge of `chain`. Where only this face uses the edge, a knot
/// there is read on the side the face keeps; along an edge it shares, on neither
/// ([`Side::run`]).
fn free_sides(r: &Brep, face: usize, chain: &Chain) -> Vec<Side> {
    let free = |e: usize| r.edges.get(e).is_some_and(|x| x.uses.len() == 1);
    chain.iter().map(|&(e, _)| Side { face, forward: None, run: boundary_runs_along(r, face, e).filter(|_| free(e)) }).collect()
}

/// The frames at `stations` (on `line`), each read on the support face of its own edge (`sides`,
/// one per chain edge), at a knot on the side that edge's [`Side::run`] tells: a
/// chain may run along the boundaries of several faces, a tube's rim along the halves of its wall.
/// A station on the vertex where two of those faces meet sits at a corner of one face's
/// parameters, where the shape may not be readable along the leave direction; it is then read on
/// the other face, which holds the same point. A station with a section (`sections`, by index:
/// the normal of its section plane and the way to the other side) leaves within the plane
/// through it ([`rim_pairing::section_leave`]), else as `leave` says.
fn frames_on(r: &Brep, sides: &[Side], stations: &[Station], line: &ChainLine, leave: Leave<'_>, sections: &[(Vec3, Vec3)]) -> Result<Vec<Frame>> {
    let unit = |direction: Vec3| {
        direction.normalized().filter(|l| l.is_finite()).ok_or_else(|| KernelError::Invalid("the leave direction must be a finite vector".into()))
    };
    let directions = match leave {
        Leave::Along(direction) | Leave::Across(direction) => vec![unit(direction)?; stations.len()],
        Leave::Each(directions) if directions.len() == stations.len() => directions.iter().copied().map(unit).collect::<Result<_>>()?,
        Leave::Each(_) => return Err(KernelError::Failed("bridge: a station has no leave direction".into())),
    };
    let projected = |direction: Vec3, n: Vec3| -> Result<Vec3> {
        (direction - n * direction.dot(n))
            .normalized()
            .ok_or_else(|| KernelError::Invalid("the leave direction is normal to the support surface: it has no tangent plane there".to_string()))
    };
    let length = line.length();
    // One support per distinct face, each with its own walk (a parameter hint means nothing on
    // another surface).
    let mut supports: Vec<(usize, Support, Walk)> = Vec::new();
    let mut out = Vec::with_capacity(stations.len());
    'stations: for (k, (station, &direction)) in stations.iter().zip(&directions).enumerate() {
        let Station { p, edge, .. } = station;
        let section = sections.get(k).copied();
        let tangent = match leave {
            Leave::Along(_) | Leave::Each(_) => None,
            Leave::Across(_) => Some(line.tangent(station)?),
        };
        let along = |n: Vec3, forward: Option<bool>| -> Result<Vec3> {
            let Some(t) = tangent else { return projected(direction, n) };
            if let Some(w) = section.and_then(|(normal, other)| rim_pairing::section_leave(n, normal, t, other)) {
                return Ok(w);
            }
            let across = n
                .cross(t)
                .normalized()
                .ok_or_else(|| KernelError::Invalid("the chain runs along the support surface's normal: it has no direction across".to_string()))?;
            Ok(match forward {
                Some(true) => across * -1.0,
                Some(false) => across,
                None => rim_pairing::side_towards(across, direction),
            })
        };
        let mut tried: Vec<usize> = Vec::with_capacity(2);
        let mut refusal: Option<KernelError> = None;
        for e in line.edges_at(*p, *edge).into_iter().flatten() {
            let Some(&Side { face, forward, run }) = sides.get(e) else { continue };
            if tried.contains(&face) {
                continue;
            }
            tried.push(face);
            let k = match supports.iter().position(|(f, _, _)| *f == face) {
                Some(k) => k,
                None => {
                    supports.push((face, Support::of(r, face, length)?, Walk::new(length)));
                    supports.len() - 1
                }
            };
            let Some((_, support, walk)) = supports.get_mut(k) else { continue };
            let run = run.and_then(|forward| {
                let tangent = line.tangent(&line.on_edge(station, e)?).ok()?;
                Some(if forward { tangent } else { -tangent })
            });
            match support.station(*p, &|n| along(n, forward), run, walk, true) {
                Ok((frame, _)) => {
                    out.push(frame);
                    continue 'stations;
                }
                // The station's own face's refusal is the one reported when the other cannot read
                // it either.
                Err(err) => {
                    refusal.get_or_insert(err);
                }
            }
        }
        return Err(refusal.unwrap_or_else(|| KernelError::Failed("bridge: a station's edge has no support face".into())));
    }
    Ok(out)
}

/// The frames of `body`'s face `face` at stations on its own boundary, each leaving the face
/// straight across that boundary: `stations` are points on the boundary with the boundary's
/// direction there *as the face's own boundary runs* (counter-clockwise about its outward normal),
/// and the leave direction is that direction × the face's outward normal — in the face's tangent
/// plane, at right angles to the boundary, away from the face. `length` is the size of the boundary
/// the stations are on (it sets how closely a station must lie on the surface and the step the
/// shape is read with). Each frame comes with the face's outward unit normal there. With `shape`
/// false only the leave direction and the normal are read (`bend` and `bend_change` are zero),
/// which needs no room on the surface beside the station.
pub fn frames_across(body: &Body, face: usize, stations: &[(Vec3, Vec3)], length: f64, shape: bool) -> Result<Vec<(Frame, Vec3)>> {
    if stations.len() > 1 << 16 || !(length.is_finite() && length > 0.0) {
        return Err(KernelError::Invalid("frames across a boundary need at most 65536 stations on a boundary of finite size".into()));
    }
    let r = body.record();
    let support = Support::of(r, face, length)?;
    let outward = if support.forward { 1.0 } else { -1.0 };
    let mut walk = Walk::new(length);
    let mut out = Vec::with_capacity(stations.len());
    for (p, tangent) in stations {
        if !p.is_finite() || !tangent.is_finite() {
            return Err(KernelError::Invalid("a boundary station must be finite".into()));
        }
        let away = |n: Vec3| -> Result<Vec3> {
            tangent.cross(n * outward).normalized().ok_or_else(|| KernelError::Invalid("the boundary runs along the face's normal".to_string()))
        };
        let (frame, normal) = support.station(*p, &away, Some(*tangent * outward), &mut walk, shape)?;
        out.push((frame, normal * outward));
    }
    Ok(out)
}

/// How much of a unit direction a tangent plane must hold for its projection to be a direction
/// there and not the rounding of the points it was read from ([`frames_round`]).
const SQUARE: f64 = 1e-3;

/// The frames of two closed chains that a surface is built between station by station, `a`'s and
/// `b`'s (each a body, what the surface goes on from there and a chain of its edges). Two rims start wherever their
/// edges do, so neither start decides anything here: `b`'s stations run from its own, `a`'s from
/// where they pair best with them, the same way round ([`pair_with`]) (at `a`'s own start where
/// that pairs as closely), and each frame leaves towards its partner, projected into its face's
/// tangent plane, or square to its mirror plane. `None` where that says nothing: either chain is open, or a frame's partner
/// stands square to its face (within [`SQUARE`]), or beside the face, so no direction in the
/// tangent plane leads there.
pub fn frames_round(a: (&Body, Beside, &Chain), b: (&Body, Beside, &Chain), count: usize) -> Result<Option<[Vec<Frame>; 2]>> {
    if !(2..=4097).contains(&count) {
        return Err(KernelError::Invalid("a bridge needs 2 to 4097 stations".into()));
    }
    if !(chain_closes(a.0, a.2) && chain_closes(b.0, b.2)) {
        return Ok(None);
    }
    let (line_a, line_b) = (ChainLine::of(a.0, a.2)?, ChainLine::of(b.0, b.2)?);
    let stations_b = line_b.stations(count, 0.0, false)?;
    let cost = |stations: &[Station]| -> f64 { stations.iter().zip(&stations_b).map(|(p, q)| p.p.dist(q.p)).sum() };
    let (start_a, backwards_a) = pair_with(&stations_b, &line_a, None)?;
    let mut stations_a = line_a.stations(count, start_a, backwards_a)?;
    let least = cost(&stations_a);
    // The search for the start ends a hair beside a vertex the least lies on: where the chain's
    // own start pairs as closely, to the rounding of the cost, it is the start (see `pair_with`).
    let sizes: f64 = stations_a.iter().zip(&stations_b).map(|(p, q)| p.p.len() + q.p.len()).sum();
    for backwards in [false, true] {
        let own = line_a.stations(count, 0.0, backwards)?;
        let c = cost(&own);
        if c - least <= 8.0 * f64::EPSILON * (c + sizes) {
            stations_a = own;
            break;
        }
    }
    let read = |(body, beside, chain): (&Body, Beside, &Chain),
                line: &ChainLine,
                stations: &[Station],
                partners: &[Station]|
     -> Result<Option<Vec<Frame>>> {
        let towards: Vec<Vec3> = stations.iter().zip(partners).map(|(p, q)| q.p - p.p).collect();
        let r = body.record();
        let frames = match beside {
            Beside::Mirror(leave) => stations.iter().map(|s| square_frame(s.p, leave)).collect(),
            Beside::Face(face) => match frames_on(r, &free_sides(r, face, chain), stations, line, Leave::Each(&towards), &[]) {
                Err(e) if crate::surface_extend::halts(&e) || matches!(e, KernelError::Stopped(_)) => return Err(e),
                Err(_) => return Ok(None),
                Ok(frames) => frames,
            },
        };
        let square = towards.iter().zip(&frames).any(|(&t, f)| cad_geom::axis_geom::is_square_to(t, f.leave, SQUARE * t.len()));
        Ok((!square).then_some(frames))
    };
    let Some(from_a) = read(a, &line_a, &stations_a, &stations_b)? else { return Ok(None) };
    Ok(read(b, &line_b, &stations_b, &stations_a)?.map(|from_b| [from_a, from_b]))
}

/// A support surface read at stations: the surface, where its parameters run (a periodic
/// direction without bound), whether its face is used along its natural normal, and how close a
/// station must lie to it.
struct Support {
    surf: ExactSurface,
    range: [(f64, f64); 2],
    forward: bool,
    tol: f64,
}

/// What reading one station hands on to the next: the station's parameters (the hint for the
/// next projection, which keeps the search on the same side of a periodic or split surface) and
/// the initial finite-difference step.
struct Walk {
    hint: Option<[f64; 2]>,
    step: f64,
}

impl Walk {
    fn new(length: f64) -> Walk {
        // Finite-difference step: a thousandth of the chain, so curvature over the chain is read
        // locally but round-off stays far below the geometry.
        Walk { hint: None, step: (length * 1e-3).clamp(1e-6, 0.5) }
    }
}

impl Support {
    fn of(r: &Brep, face: usize, length: f64) -> Result<Support> {
        let f = r.faces.get(face).ok_or_else(|| KernelError::Invalid("no such face".into()))?;
        let surf = ExactSurface::new(f.parameters()).map_err(|e| KernelError::Failed(format!("bridge: {e}")))?;
        let dom = surf.domain();
        let range = [0, 1].map(|d| match (dom.period[d], dom.range[d]) {
            (None, Some(r)) => r,
            _ => (f64::NEG_INFINITY, f64::INFINITY),
        });
        let forward = r
            .shells
            .iter()
            .find_map(|s| match s {
                solidcore_record::brep::Shell::Faces { faces, .. } => faces.iter().find(|o| o.face as usize == face).map(|o| o.forward),
                _ => None,
            })
            .unwrap_or(true);
        // A face's own edges may sit a fit tolerance off its surface, so the projection is only
        // asked to be close, not exact.
        let tol = (length * 1e-4).max(1e-6);
        Ok(Support { surf, range, forward, tol })
    }

    /// The frame at `p`, leaving in `leave(n)` (`n` the surface's natural unit normal there), and
    /// that normal. `run` is the way the face's boundary runs through `p`, the face on its left
    /// seen from `n`: where it runs along a knot, the surface is read on the face's side only.
    /// `None` where the face is not on one side of `p`. Without `read_shape`, the frame's shape is
    /// left at zero.
    fn station(&self, p: Vec3, leave: &dyn Fn(Vec3) -> Result<Vec3>, run: Option<Vec3>, walk: &mut Walk, read_shape: bool) -> Result<(Frame, Vec3)> {
        let (surf, [range_u, range_v], tol) = (&self.surf, self.range, self.tol);
        // The station before this one is the hint where it lands close; a chain that wraps the
        // surface (or a periodic one) falls back to a free search.
        let Some([u, v]) = surf.project(p, walk.hint, tol).or_else(|| surf.project(p, None, tol)) else {
            return Err(KernelError::Invalid("a picked edge is not on the support surface".into()));
        };
        walk.hint = Some([u, v]);
        let fail = || KernelError::Failed("bridge: the support surface has no point there".into());
        let (_, su, sv) = surf.derivs(u, v).ok_or_else(fail)?;
        let normal =
            |su: Vec3, sv: Vec3| su.cross(sv).normalized().ok_or_else(|| KernelError::Failed("bridge: the support surface has no normal".into()));
        let n = normal(su, sv)?;
        let w = leave(n)?;
        // At a knot along the boundary, the span the face kept, where it has a frame of its own.
        let kept = run.and_then(|run| surf.partials_kept([u, v], run, w)).and_then(|d| {
            let (su, sv) = (d[1][0], d[0][1]);
            let n = normal(su, sv).ok()?;
            Some((d, (su, sv, n, leave(n).ok()?)))
        });
        let (su, sv, n, w) = kept.as_ref().map_or((su, sv, n, w), |(_, own)| *own);
        if !read_shape {
            return Ok((Frame { p, leave: w, bend: Vec3::ZERO, bend_change: Vec3::ZERO }, n));
        }
        // Parameter-space direction that leaves in `w` at unit 3D speed: S_u·du + S_v·dv = w.
        let (a, b, c) = (su.dot(su), su.dot(sv), sv.dot(sv));
        let det = a * c - b * b;
        let scale = a.max(c).max(1e-30);
        if !(det.abs() > 1e-12 * scale * scale) {
            return Err(KernelError::Failed("bridge: the support surface is singular at the boundary".into()));
        }
        let du = (c * w.dot(su) - b * w.dot(sv)) / det;
        let dv = (a * w.dot(sv) - b * w.dot(su)) / det;
        // At a spline corner the parameter line can run outside the box in both directions.
        // Derivatives of the boundary span still give the shape at exactly the projected UV.
        // At a knot along the boundary they are those of the span the face kept.
        let line = match &kept {
            Some((d, _)) => line_derivatives(d, [du, dv]),
            None => surf.spline_line_derivatives([u, v], [du, dv]),
        };
        if let Some([d1, d2, d3]) = line {
            let (_, bend, bend_change) = shape(d1, d2, d3)?;
            return Ok((Frame { p, leave: w, bend, bend_change }, n));
        }
        // The samples of the parameter line. A station sits on the support surface's own
        // boundary, so the line usually leaves the face: the shape is then read from the samples
        // of the one side that is still on the surface, which is the surface's own extension past
        // that boundary (exact for a plane and a cylinder, what a blend continues from).
        let slack = 1e-9;
        let on = |t: f64, h: f64| {
            let (x, y) = (u + t * h * du, v + t * h * dv);
            x >= range_u.0 - slack && x <= range_u.1 + slack && y >= range_v.0 - slack && y <= range_v.1 + slack
        };
        let central = [-2.0, -1.0, 0.0, 1.0, 2.0];
        let forward = [0.0, 1.0, 2.0, 3.0, 4.0];
        let backward = [0.0, -1.0, -2.0, -3.0, -4.0];
        let pick = |h: f64| -> Option<[f64; 5]> {
            if central.iter().all(|t| on(*t, h)) {
                Some(central)
            } else if forward.iter().all(|t| on(*t, h)) {
                Some(forward)
            } else if backward.iter().all(|t| on(*t, h)) {
                Some(backward)
            } else {
                None
            }
        };
        let mut h = walk.step;
        let mut chosen = pick(h);
        for _ in 0..8 {
            if chosen.is_some() {
                break;
            }
            h *= 0.25;
            chosen = pick(h);
        }
        let Some(offsets) = chosen else {
            return Err(KernelError::Invalid("the support surface is too small around a picked edge to read its shape".into()));
        };
        let q: Vec<Vec3> = offsets.iter().map(|t| surf.point([u + t * h * du, v + t * h * dv]).ok_or_else(fail)).collect::<Result<_>>()?;
        let (Some(&f0), Some(&f1), Some(&f2), Some(&f3), Some(&f4)) = (q.first(), q.get(1), q.get(2), q.get(3), q.get(4)) else {
            return Err(KernelError::Failed("bridge: samples".into()));
        };
        // Central samples read the line both ways; one-sided samples read it one way only from the
        // station, backwards down it in the second case (the odd derivatives then change sign).
        let (d1, d2, d3) = if offsets[0] == 0.0 && offsets[1] < 0.0 {
            let d1 = (f0 * -25.0 + f1 * 48.0 + f2 * -36.0 + f3 * 16.0 + f4 * -3.0) * (-1.0 / (12.0 * h));
            let d2 = (f0 * 35.0 + f1 * -104.0 + f2 * 114.0 + f3 * -56.0 + f4 * 11.0) * (1.0 / (12.0 * h * h));
            let d3 = (f0 * -5.0 + f1 * 18.0 + f2 * -24.0 + f3 * 14.0 + f4 * -3.0) * (-1.0 / (2.0 * h * h * h));
            (d1, d2, d3)
        } else if offsets[0] == 0.0 {
            let d1 = (f0 * -25.0 + f1 * 48.0 + f2 * -36.0 + f3 * 16.0 + f4 * -3.0) * (1.0 / (12.0 * h));
            let d2 = (f0 * 35.0 + f1 * -104.0 + f2 * 114.0 + f3 * -56.0 + f4 * 11.0) * (1.0 / (12.0 * h * h));
            let d3 = (f0 * -5.0 + f1 * 18.0 + f2 * -24.0 + f3 * 14.0 + f4 * -3.0) * (1.0 / (2.0 * h * h * h));
            (d1, d2, d3)
        } else {
            // Five-point central differences at the middle sample f2.
            let d1 = (f0 + f1 * -8.0 + f3 * 8.0 + f4 * -1.0) * (1.0 / (12.0 * h));
            let d2 = (f0 * -1.0 + f1 * 16.0 + f2 * -30.0 + f3 * 16.0 + f4 * -1.0) * (1.0 / (12.0 * h * h));
            let d3 = (f0 * -1.0 + f1 * 2.0 + f3 * -2.0 + f4) * (1.0 / (2.0 * h * h * h));
            (d1, d2, d3)
        };
        let (t, bend, bend_change) = shape(d1, d2, d3)?;
        // Read the same curve the other way when the surface's own parameter direction runs
        // against the leave direction: the curvature vector is the same either way, the change of
        // curvature turns round with the direction of travel.
        let bend_change = if t.dot(w) < 0.0 { -bend_change } else { bend_change };
        Ok((Frame { p, leave: w, bend, bend_change }, n))
    }
}

/// The geometric shape of a surface curve at a point from its first three derivatives along the
/// curve: the unit tangent, the curvature vector and the arclength derivative of that curvature
/// vector. All three are what a surface-to-surface continuity condition is stated with.
fn shape(d1: Vec3, d2: Vec3, d3: Vec3) -> Result<(Vec3, Vec3, Vec3)> {
    let sigma = d1.len();
    if !(sigma > 1e-12) || !sigma.is_finite() {
        return Err(KernelError::Failed("bridge: the support surface's parameter line does not move".into()));
    }
    let t = d1 * (1.0 / sigma);
    let tp = d2 * (1.0 / sigma) - d1 * (d1.dot(d2) / (sigma * sigma * sigma));
    let nn = d2 - t * d2.dot(t);
    let np = d3 - t * d3.dot(t) - tp * d2.dot(t) - t * d2.dot(tp);
    let kappa = np * (sigma * sigma) - nn * (2.0 * d1.dot(d2));
    let bend_change = kappa * (1.0 / (sigma * sigma * sigma * sigma * sigma));
    if ![t, nn, bend_change].into_iter().all(Vec3::is_finite) {
        return Err(KernelError::Failed("bridge: the support surface's shape is not finite at the boundary".into()));
    }
    Ok((t, nn * (1.0 / (sigma * sigma)), bend_change))
}

/// The third derivative a curve needs at a boundary so that the arclength derivative of its
/// curvature vector is `target`, from its first two derivatives there. Only the normal-plane
/// part of the third derivative can hold that condition; the rest is a reparameterisation of the
/// cross-section and is left at zero.
fn third_derivative(d1: Vec3, d2: Vec3, target: Vec3) -> Result<Vec3> {
    let sigma = d1.len();
    if !(sigma > 1e-12) || !sigma.is_finite() {
        return Err(KernelError::Failed("bridge: no room for the curvature condition".into()));
    }
    let t = d1 * (1.0 / sigma);
    let tp = d2 * (1.0 / sigma) - d1 * (d1.dot(d2) / (sigma * sigma * sigma));
    let nn = d2 - t * d2.dot(t);
    let r = tp * (-d2.dot(t)) - t * d2.dot(tp);
    let x = (target * (sigma.det_powi(5)) - r * (sigma * sigma) + nn * (2.0 * d1.dot(d2))) * (1.0 / (sigma * sigma));
    if !x.is_finite() {
        return Err(KernelError::Failed("bridge: the curvature condition is not finite".into()));
    }
    Ok(x - t * x.dot(t))
}

/// One station's cross-section: a Bézier whose leading control points hold the conditions of
/// each side. `speed` is how fast the cross-section leaves each boundary (any positive value; it
/// shapes the middle without touching the conditions).
fn section(a: &Frame, b: &Frame, orders: [Continuity; 2], n: usize, speed: [f64; 2]) -> Result<Vec<Vec3>> {
    let (Some(speed_a), Some(speed_b)) = (speed.first().copied(), speed.get(1).copied()) else {
        return Err(KernelError::Failed("bridge: speed".into()));
    };
    let (ka, kb) = (orders[0].conditions(), orders[1].conditions());
    if ka + kb - 1 != n {
        return Err(KernelError::Failed("bridge: degree".into()));
    }
    let mut c = vec![Vec3::ZERO; n + 1];
    if let Some(slot) = c.get_mut(0) {
        *slot = a.p;
    }
    if let Some(slot) = c.get_mut(n) {
        *slot = b.p;
    }
    let k = n as f64;
    // The first end: one control point per condition.
    if ka >= 2 {
        let p1 = a.p + a.leave * (speed_a / k);
        if let Some(slot) = c.get_mut(1) {
            *slot = p1;
        }
        if ka >= 3 {
            if n < 2 {
                return Err(KernelError::Failed("bridge: degree".into()));
            }
            let p2 = a.bend * (speed_a * speed_a / (k * (k - 1.0))) + p1 * 2.0 - a.p;
            if let Some(slot) = c.get_mut(2) {
                *slot = p2;
            }
            if ka >= 4 {
                if n < 3 {
                    return Err(KernelError::Failed("bridge: degree".into()));
                }
                let d1 = (p1 - a.p) * k;
                let d2 = (a.p - p1 * 2.0 + p2) * (k * (k - 1.0));
                let a3 = third_derivative(d1, d2, a.bend_change)?;
                if let Some(slot) = c.get_mut(3) {
                    *slot = a3 * (1.0 / (k * (k - 1.0) * (k - 2.0))) + p2 * 3.0 - p1 * 3.0 + a.p;
                }
            }
        }
    }
    // The second end, from its own conditions read backwards.
    if kb >= 2 {
        let q1 = b.p + b.leave * (speed_b / k);
        if let Some(slot) = c.get_mut(n - 1) {
            *slot = q1;
        }
        if kb >= 3 {
            if n < 2 {
                return Err(KernelError::Failed("bridge: degree".into()));
            }
            let q2 = b.bend * (speed_b * speed_b / (k * (k - 1.0))) + q1 * 2.0 - b.p;
            if let Some(slot) = c.get_mut(n - 2) {
                *slot = q2;
            }
            if kb >= 4 {
                if n < 3 {
                    return Err(KernelError::Failed("bridge: degree".into()));
                }
                let d1 = (q1 - b.p) * k;
                let d2 = (b.p - q1 * 2.0 + q2) * (k * (k - 1.0));
                let q3 = third_derivative(d1, d2, b.bend_change)?;
                if let Some(slot) = c.get_mut(n - 3) {
                    *slot = q3 * (1.0 / (k * (k - 1.0) * (k - 2.0))) + q2 * 3.0 - q1 * 3.0 + b.p;
                }
            }
        }
    }
    if c.iter().any(|p| !p.is_finite()) {
        return Err(KernelError::Failed("bridge: the cross-section is not finite".into()));
    }
    Ok(c)
}

/// The bridge surface between two boundaries of `stations` frames each: one B-spline face
/// leaving `a` and arriving at `b` with the requested continuity. `crown` scales how fast the
/// cross-sections leave each boundary (0: the plain bridge, up to 3: fuller, down to -0.9:
/// flatter), which shapes the middle without touching the conditions at either end.
pub fn bridge(a: &[Frame], b: &[Frame], orders: [Continuity; 2], crown: [f64; 2]) -> Result<Body> {
    bridge_round(a, b, orders, crown, false, &even(a.len()), &[])
}

/// [`bridge`], `closed` between two closed chains: each side's last station is its first
/// again, and the face runs on across that seam without a crease. Station `i` lies at `params[i]`
/// (rising from 0 to 1) along the face; along an open bridge the face may change how it bends at
/// the stations `breaks` ([`piecewise_cubic`]).
fn bridge_round(a: &[Frame], b: &[Frame], orders: [Continuity; 2], crown: [f64; 2], closed: bool, params: &[f64], breaks: &[usize]) -> Result<Body> {
    let (Some(&crown_a), Some(&crown_b)) = (crown.first(), crown.get(1)) else { return Err(KernelError::Failed("bridge: crown".into())) };
    if a.len() != b.len() || a.len() < 2 || a.len() > 4097 || params.len() != a.len() {
        return Err(KernelError::Invalid("a bridge needs 2 to 4097 stations, the same on both sides".into()));
    }
    for c in [crown_a, crown_b] {
        if !c.is_finite() || !(-0.9..=3.0).contains(&c) {
            return Err(KernelError::Invalid("a bridge's crown must be between -0.9 and 3".into()));
        }
    }
    for g in orders {
        crate::continuity_order::built_by(g, Construction::Bridge)?;
    }
    let stations = a.len();
    let n = orders[0].conditions() + orders[1].conditions() - 1;
    if n == 0 || n > solidcraft_geom::bspline::MAX_SPLINE_DEGREE {
        return Err(KernelError::Failed("bridge: degree".into()));
    }
    let mut layers: Vec<Vec<Vec3>> = vec![Vec::with_capacity(stations); n + 1];
    for (fa, fb) in a.iter().zip(b) {
        if !fa.p.is_finite() || !fb.p.is_finite() || !fa.leave.is_finite() || !fb.leave.is_finite() {
            return Err(KernelError::Invalid("a bridge station must be finite".into()));
        }
        let chord = fa.p.dist(fb.p);
        if !(chord > 1e-9) {
            return Err(KernelError::Invalid("the two boundaries meet: there is no room for a bridge".into()));
        }
        let speed = [chord / 3.0 * (1.0 + crown_a), chord / 3.0 * (1.0 + crown_b)];
        let controls = section(fa, fb, orders, n, speed)?;
        for (layer, c) in layers.iter_mut().zip(controls) {
            layer.push(c);
        }
    }
    // Along the bridge: a cubic through the stations' cross-sections, so the face passes through
    // each of them exactly. Round two closed chains it is the closed cubic, back on the first
    // station at the last: an open one leaves and returns at different slopes, a crease along
    // the seam (1.2e-3 rad between rims of radius 15 and 25, which a 3 mm shell's offset opens
    // into a gap of 3.7e-3 mm, tangency-labs/solidcore#3458).
    let degree = if closed { 3 } else { 3.min(stations - 1) };
    let curves = layers
        .iter()
        .map(|layer| {
            let points: Vec<[f64; 3]> = layer.iter().map(|p| [p.x, p.y, p.z]).collect();
            let curve = if closed {
                CurveN::<3>::interpolate_closed(params, points.get(..stations - 1).unwrap_or_default(), degree)
            } else if !breaks.is_empty() {
                return piecewise_cubic(params, &points, breaks);
            } else {
                CurveN::<3>::interpolate(params, &points, degree)
            };
            curve.map_err(|e| KernelError::Failed(format!("bridge: {e}")))
        })
        .collect::<Result<Vec<_>>>()?;
    let first = curves.first().ok_or_else(|| KernelError::Failed("bridge: knots".into()))?;
    let (degree, knots_u, along) = (first.degree, first.knots.clone(), first.ctrl.len());
    let mut ctrl = Vec::with_capacity((n + 1) * along);
    for curve in &curves {
        if curve.ctrl.len() != along || curve.knots != knots_u {
            return Err(KernelError::Failed("bridge: the cross-sections' curves disagree".into()));
        }
        ctrl.extend(curve.ctrl.iter().map(|c| Vec3::new(c[0], c[1], c[2])));
    }
    let mut knots_v = vec![0.0; n + 1];
    knots_v.extend(std::iter::repeat_n(1.0, n + 1));
    let points: Vec<HPoint> = ctrl.iter().map(|p| HPoint::weighted(*p, 1.0)).collect();
    let nurbs = NurbsSurface::from_homogeneous([degree, n], [knots_u, knots_v], points).map_err(|e| KernelError::Failed(format!("bridge: {e}")))?;
    crate::surfaces::tensor_sheet(&nurbs)
}

/// The one face of a bridge body: its surface and its parameter box.
pub(crate) fn the_face(body: &Body) -> Result<(ExactSurface, [[f64; 2]; 2])> {
    let r = body.record();
    let face = r.faces.first().ok_or_else(|| KernelError::Failed("bridge: no face".into()))?;
    let surf = ExactSurface::new(face.parameters()).map_err(|e| KernelError::Failed(format!("bridge: {e}")))?;
    Ok((surf, face.domain))
}

/// The surface of a bridge face as a grid of points over its parameter box, for callers that
/// measure the result.
pub fn sample_grid(body: &Body, along: usize, across: usize) -> Result<Vec<Vec<Vec3>>> {
    if !(2..=1025).contains(&along) || !(2..=1025).contains(&across) {
        return Err(KernelError::Invalid("a grid needs 2 to 1025 samples each way".into()));
    }
    let (surf, [[u0, u1], [v0, v1]]) = the_face(body)?;
    let fail = || KernelError::Failed("bridge: the surface has no point there".into());
    (0..along)
        .map(|i| {
            let u = u0 + (u1 - u0) * i as f64 / (along - 1) as f64;
            (0..across).map(|j| surf.point([u, v0 + (v1 - v0) * j as f64 / (across - 1) as f64]).ok_or_else(fail)).collect()
        })
        .collect()
}

/// The slope at `params[at]` of the cubic through four of `points`: `at` and the three after it,
/// or the three before it when `before`.
fn end_slope(params: &[f64], points: &[[f64; 3]], at: usize, before: bool) -> Option<[f64; 3]> {
    let lo = if before { at.checked_sub(3)? } else { at };
    let (xs, ys) = (params.get(lo..lo + 4)?, points.get(lo..lo + 4)?);
    let e = at - lo;
    let x = *xs.get(e)?;
    let mut d = [0.0; 3];
    for (k, (&xk, yk)) in xs.iter().zip(ys).enumerate() {
        let w = if k == e {
            xs.iter().enumerate().filter(|(m, _)| *m != e).map(|(_, &xm)| 1.0 / (x - xm)).sum::<f64>()
        } else {
            let above: f64 = xs.iter().enumerate().filter(|(m, _)| *m != k && *m != e).map(|(_, &xm)| x - xm).product();
            let below: f64 = xs.iter().enumerate().filter(|(m, _)| *m != k).map(|(_, &xm)| xk - xm).product();
            above / below
        };
        for (di, yi) in d.iter_mut().zip(yk) {
            *di += w * yi;
        }
    }
    d.iter().all(|v| v.is_finite()).then_some(d)
}

/// The cubic B-spline basis functions not zero at `x` in knot span `span` of `knots` (The NURBS
/// Book A2.2).
fn cubic_basis(knots: &[f64], span: usize, x: f64) -> Option<[f64; 4]> {
    let (mut n, mut left, mut right) = ([1.0, 0.0, 0.0, 0.0], [0.0; 4], [0.0; 4]);
    for j in 1..=3 {
        left[j] = x - knots.get((span + 1).checked_sub(j)?)?;
        right[j] = knots.get(span + j)? - x;
        let mut saved = 0.0;
        for r in 0..j {
            let den = right[r + 1] + left[j - r];
            let t = if den.abs() > 0.0 { n[r] / den } else { 0.0 };
            n[r] = saved + right[r + 1] * t;
            saved = left[j - r] * t;
        }
        n[j] = saved;
    }
    Some(n)
}

/// The clamped cubic through `points` at `params` (at least four, rising) leaving the first at
/// slope `d0` and arriving at the last at slope `d1`: its knots (the parameters, the ends four
/// times) and control points.
fn clamped_cubic(params: &[f64], points: &[[f64; 3]], d0: [f64; 3], d1: [f64; 3]) -> Option<(Vec<f64>, Vec<[f64; 3]>)> {
    let n = params.len().checked_sub(1).filter(|n| *n >= 3 && points.len() == n + 1)?;
    let (u0, un) = (*params.first()?, *params.last()?);
    let mut knots = vec![u0; 4];
    knots.extend(params.get(1..n)?);
    knots.extend([un; 4]);
    let along = |p: [f64; 3], d: [f64; 3], h: f64| [p[0] + h * d[0], p[1] + h * d[1], p[2] + h * d[2]];
    let (q0, qn) = (*points.first()?, *points.last()?);
    let p1 = along(q0, d0, (params.get(1)? - u0) / 3.0);
    let pn1 = along(qn, d1, -(un - params.get(n - 1)?) / 3.0);
    // Row k (k = 1..n-1): a P_k + b P_k+1 + c P_k+2 = Q_k, P_1 and P_n+1 known: a tridiagonal
    // system in P_2..P_n, swept forward then back.
    let mut rows: Vec<(f64, [f64; 3])> = Vec::with_capacity(n - 1);
    for k in 1..n {
        let [a, b, c, _] = cubic_basis(&knots, k + 3, *params.get(k)?)?;
        let mut rhs = *points.get(k)?;
        if k == 1 {
            rhs = [0, 1, 2].map(|i| rhs[i] - a * p1[i]);
        }
        if k == n - 1 {
            rhs = [0, 1, 2].map(|i| rhs[i] - c * pn1[i]);
        }
        let (a, c) = (if k == 1 { 0.0 } else { a }, if k == n - 1 { 0.0 } else { c });
        let (pc, pd) = rows.last().copied().unwrap_or((0.0, [0.0; 3]));
        let m = b - a * pc;
        rows.push((c / m, [0, 1, 2].map(|i| (rhs[i] - a * pd[i]) / m)));
    }
    let mut inner = vec![[0.0; 3]; n - 1];
    let mut next = [0.0; 3];
    for (slot, (cp, dp)) in inner.iter_mut().zip(&rows).rev() {
        next = [0, 1, 2].map(|i| dp[i] - cp * next[i]);
        *slot = next;
    }
    let mut ctrl = vec![q0, p1];
    ctrl.extend(inner);
    ctrl.extend([pn1, qn]);
    ctrl.iter().flatten().all(|v| v.is_finite()).then_some((knots, ctrl))
}

/// The cubic through `points` at `params` (rising), free to change how it bends at the points
/// `breaks` (indices, each stretch between them and the ends spanning at least three intervals):
/// a clamped cubic on each stretch, its slope at each end read off the four points there (at a
/// break the mean of the two sides' readings), so the stretches meet at one slope. They join at
/// knots of multiplicity three.
fn piecewise_cubic(params: &[f64], points: &[[f64; 3]], breaks: &[usize]) -> Result<CurveN<3>> {
    let fail = || KernelError::Failed("bridge: a stretch between breaks is too short".into());
    let last = points.len().checked_sub(1).ok_or_else(fail)?;
    let ends: Vec<usize> = std::iter::once(0).chain(breaks.iter().copied()).chain(std::iter::once(last)).collect();
    if params.len() != points.len() || ends.windows(2).any(|w| w.first().zip(w.get(1)).is_none_or(|(a, b)| b < &(a + 3))) {
        return Err(fail());
    }
    let slope = |i: usize| -> Option<[f64; 3]> {
        match (i == 0, i == last) {
            (true, _) => end_slope(params, points, i, false),
            (_, true) => end_slope(params, points, i, true),
            _ => {
                let (l, r) = (end_slope(params, points, i, true)?, end_slope(params, points, i, false)?);
                Some([0, 1, 2].map(|k| 0.5 * (l[k] + r[k])))
            }
        }
    };
    let (mut knots, mut ctrl): (Vec<f64>, Vec<[f64; 3]>) = (Vec::new(), Vec::new());
    for w in ends.windows(2) {
        let (Some(&i0), Some(&i1)) = (w.first(), w.get(1)) else { return Err(fail()) };
        let (k, c) = clamped_cubic(
            params.get(i0..=i1).ok_or_else(fail)?,
            points.get(i0..=i1).ok_or_else(fail)?,
            slope(i0).ok_or_else(fail)?,
            slope(i1).ok_or_else(fail)?,
        )
        .ok_or_else(fail)?;
        if ctrl.is_empty() {
            knots.extend(k.get(..k.len() - 1).unwrap_or_default());
            ctrl.extend(c);
        } else {
            knots.extend(k.get(4..k.len() - 1).unwrap_or_default());
            ctrl.extend(c.get(1..).unwrap_or_default());
        }
    }
    knots.extend(params.last());
    Ok(CurveN { degree: 3, knots, ctrl })
}

/// `fractions` (rising from 0 to 1) with a station on each of `breaks` (the fractions where a
/// chain passes from one edge to the next). A break within a quarter of the even
/// spacing of an end or of another break is dropped. The station nearest each break moves onto
/// it, and the stations between two that moved stretch evenly with them, so the spacing changes
/// as gradually as before; a stretch between breaks gets at least four stations.
/// Returns the stations and the indices of the breaks among them.
fn with_breaks(fractions: &[f64], breaks: &[f64]) -> (Vec<f64>, Vec<usize>) {
    let close = 0.25 / (fractions.len().max(2) - 1) as f64;
    let mut sorted: Vec<f64> = breaks.iter().copied().filter(|b| b.is_finite() && *b > close && *b < 1.0 - close).collect();
    sorted.sort_by(f64::total_cmp);
    let mut kept: Vec<f64> = Vec::with_capacity(sorted.len());
    for b in sorted {
        if kept.last().is_none_or(|k| b - k > close) {
            kept.push(b);
        }
    }
    let last = fractions.len().saturating_sub(1);
    if kept.is_empty() || last < 1 {
        return (fractions.to_vec(), Vec::new());
    }
    let ends: Vec<f64> = kept.iter().copied().chain(std::iter::once(1.0)).collect();
    let (mut out, mut marks) = (vec![0.0], Vec::with_capacity(kept.len()));
    // The stretch so far ends on input station `from`, moved to `lo`.
    let (mut from, mut lo) = (0, 0.0);
    for &hi in &ends {
        let to = if hi < 1.0 {
            let j = fractions.partition_point(|f| *f < hi);
            [j.saturating_sub(1), j].into_iter().filter(|i| *i > from && *i < last).min_by(|x, y| {
                fractions.get(*x).map_or(f64::INFINITY, |f| (f - hi).abs()).total_cmp(&fractions.get(*y).map_or(f64::INFINITY, |f| (f - hi).abs()))
            })
        } else {
            Some(last)
        };
        let stretched: Option<Vec<f64>> = to.filter(|t| *t >= from + 3).and_then(|t| {
            let (&f0, &f1) = (fractions.get(from)?, fractions.get(t)?);
            (f1 > f0).then(|| fractions.get(from + 1..t).unwrap_or_default().iter().map(|f| lo + (f - f0) * (hi - lo) / (f1 - f0)).collect())
        });
        out.extend(stretched.unwrap_or_else(|| (1..3).map(|i| lo + (hi - lo) * f64::from(i) / 3.0).collect()));
        out.push(hi);
        if hi < 1.0 {
            marks.push(out.len() - 1);
        }
        if let Some(t) = to {
            from = t;
        }
        lo = hi;
    }
    (out, marks)
}

/// The most stations a blend is rebuilt on.
const MAX_REFINED_STATIONS: usize = 641;
/// The equal steps of their pairing two open chains are read in to find where they turn.
const TURN_INTERVALS: usize = 1024;
/// The share of a refined blend's stations spread evenly along the chains; the rest follow their
/// turning.
const EVEN_SHARE: f64 = 0.5;
/// How fast the spacing of a refined blend's stations may change, per unit of length along the
/// pairing: neighbouring gaps differ by about this share at most.
const STATION_GROWTH: f64 = 0.15;

/// `count` fractions evenly from 0 to 1.
fn even(count: usize) -> Vec<f64> {
    (0..count).map(|i| i as f64 / (count.max(2) - 1) as f64).collect()
}

/// `count` fractions (0 to 1, rising) of the pairing of two open chains for a blend's stations:
/// [`EVEN_SHARE`] of them spread evenly, the rest in proportion to `turn` (how far the chains turn
/// in each of equal steps of the pairing, smoothed over an even station spacing either side), so
/// the stations bunch where the chains or their faces turn and stay sparse along straight runs.
/// The spacing then changes by at most [`STATION_GROWTH`] per unit of length, so the stations thin
/// out gradually either side of a bend, and no gap is more than twice the even one.
fn station_fractions(turn: &[f64], count: usize) -> Vec<f64> {
    let m = turn.len();
    let count = count.max(2);
    let half = (m / (count - 1)).max(1);
    let smoothed: Vec<f64> = (0..m)
        .map(|j| {
            let near = turn.iter().enumerate().skip(j.saturating_sub(half)).take(2 * half + 1);
            near.map(|(k, t)| if t.is_finite() { t.max(0.0) * (1.0 - j.abs_diff(k) as f64 / (half + 1) as f64) } else { 0.0 }).sum::<f64>()
        })
        .collect();
    let total: f64 = smoothed.iter().sum();
    if m == 0 || !(total > 1e-12) {
        return even(count);
    }
    let (cell, intervals) = (1.0 / m as f64, (count - 1) as f64);
    // The spacing in each cell (a fraction of the whole) were the stations spread by turning alone.
    let spacing: Vec<f64> = smoothed.iter().map(|t| 1.0 / ((EVEN_SHARE + (1.0 - EVEN_SHARE) * t * m as f64 / total) * intervals)).collect();
    let (widest, rise) = (2.0 / intervals, STATION_GROWTH * cell);
    let graded = |scale: f64| -> Vec<f64> {
        let mut h: Vec<f64> = spacing.iter().map(|x| (x * scale).min(widest)).collect();
        let mut prev = f64::INFINITY;
        for x in h.iter_mut() {
            *x = x.min(prev + rise);
            prev = *x;
        }
        prev = f64::INFINITY;
        for x in h.iter_mut().rev() {
            *x = x.min(prev + rise);
            prev = *x;
        }
        h
    };
    let gaps = |h: &[f64]| h.iter().map(|x| cell / x).sum::<f64>();
    // The scale whose graded spacing holds `count` stations: wider spacing holds fewer.
    let (mut lo, mut hi) = (1e-6_f64, 1e6_f64);
    for _ in 0..100 {
        let mid = (lo * hi).sqrt();
        if gaps(&graded(mid)) > intervals {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let h = graded(hi);
    if !h.iter().all(|x| x.is_finite() && *x > 0.0) {
        return even(count);
    }
    let mut cumulative = Vec::with_capacity(m + 1);
    let mut sum = 0.0;
    cumulative.push(sum);
    for x in &h {
        sum += cell / x;
        cumulative.push(sum);
    }
    (0..count)
        .map(|k| {
            if k + 1 == count {
                return 1.0;
            }
            let target = sum * k as f64 / intervals;
            let j = cumulative.partition_point(|c| *c < target).clamp(1, m) - 1;
            let (Some(c0), Some(c1)) = (cumulative.get(j), cumulative.get(j + 1)) else { return 1.0 };
            ((j as f64 + ((target - c0) / (c1 - c0)).clamp(0.0, 1.0)) / m as f64).clamp(0.0, 1.0)
        })
        .collect()
}

/// How far `line` turns between each two neighbouring `points` (stations on it): its direction's
/// turn, plus the turn of the direction it is left in (`leave`, read on `sides` of `r`) when that
/// reads at every point ([`rim_pairing::turning`]).
fn turning(r: &Brep, sides: &[Side], line: &ChainLine, points: &[Station], leave: Leave) -> Vec<f64> {
    let leaves: Option<Vec<Vec3>> = frames_on(r, sides, points, line, leave, &[]).ok().map(|frames| frames.iter().map(|f| f.leave).collect());
    rim_pairing::turning(&points.iter().map(|s| s.p).collect::<Vec<_>>(), leaves.as_deref())
}

/// The share of the largest sampled gap a sample must reach for its peak to be sought: an
/// excursion half a station gap long, sampled four times to the gap, reads at least this much of
/// its peak.
const PEAK_READ: f64 = 0.7;
/// The thirds taken off the stretch round a sample to find its peak: to 1/25 of the stretch.
const PEAK_THIRDS: usize = 8;

/// Whether the work is cancelled: by the evaluation's token, or by one over solidcore's calls alone.
fn cancelled() -> bool {
    crate::watch::stopped() || solidcore_ops::cancel::is_cancelled()
}

/// How far the bridge boundary lies from `line`, the chain it was built on, at a fraction along it.
/// The first boundary runs at `v0`, the second (`at_end`) at `v1`.
fn boundary_off<'a>(made: &Body, line: &'a ChainLine, at_end: bool) -> Result<impl Fn(f64) -> Result<f64> + use<'a>> {
    let (surf, [[u0, u1], [v0, v1]]) = the_face(made)?;
    let v = if at_end { v1 } else { v0 };
    Ok(move |f: f64| {
        let q = surf.point([u0 + (u1 - u0) * f, v]).ok_or_else(|| KernelError::Failed("bridge: the surface has no point there".into()))?;
        line.nearest_with_distance(q).1.ok_or_else(|| KernelError::Failed("bridge: no curve point for a boundary gap sample".into()))
    })
}

/// How far the second boundary of `made` (a [`bridge`] through `stations` frames) runs from the
/// chain of `body` its frames were read on: the largest distance at eight samples to each span
/// between stations, since at the stations themselves there is none.
pub(crate) fn far_gap(made: &Body, body: &Body, chain: &Chain, stations: usize) -> Result<f64> {
    let line = ChainLine::of(body, chain)?;
    let off = boundary_off(made, &line, true)?;
    let spans = stations.saturating_sub(1).max(1).saturating_mul(8);
    (0..=spans).try_fold(0.0_f64, |worst, i| Ok(worst.max(off(i as f64 / spans as f64)?)))
}

/// The largest distance from the bridge boundary to the chain it was built on: sampled four times
/// between neighbouring stations (at `params` along the face) and at least 256 times evenly, then
/// read at the peak beside each sample that may stand next to the largest: a sample alone can read
/// 8 % short. Excursions between samples can be missed.
fn boundary_gap(made: &Body, line: &ChainLine, at_end: bool, params: &[f64]) -> Result<f64> {
    let off = boundary_off(made, line, at_end)?;
    let mut at = even((4 * params.len().saturating_sub(1)).max(256) + 1);
    at.extend(params.windows(2).flat_map(|w| {
        let (a, b) = (w.first().copied().unwrap_or(0.0), w.get(1).copied().unwrap_or(1.0));
        (1..4).map(move |k| a + (b - a) * f64::from(k) / 4.0)
    }));
    at.sort_by(f64::total_cmp);
    at.dedup_by(|x, y| (*x - *y).abs() < 1e-12);
    let sampled = at.into_iter().map(|f| Ok((f, off(f)?))).collect::<Result<Vec<_>>>()?;
    let largest = sampled.iter().fold(0.0_f64, |w, (_, d)| w.max(*d));
    let mut worst = largest;
    for w in sampled.windows(3) {
        let [(before, x), (_, y), (after, z)] = w else { continue };
        if *y < PEAK_READ * largest || y < x || y < z {
            continue;
        }
        let (mut lo, mut hi) = (*before, *after);
        for _ in 0..PEAK_THIRDS {
            let (m1, m2) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
            if off(m1)? < off(m2)? {
                lo = m1;
            } else {
                hi = m2;
            }
        }
        worst = worst.max(off(0.5 * (lo + hi))?);
    }
    Ok(worst)
}

/// How a blend sewn to its bodies came out, worst first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Sewn {
    /// Open, and SMLib cannot measure it.
    Unmeasured,
    Open,
    Closed,
}

/// The first of the best that `tries` make, by `judge`: how one came out, where it passes and
/// comes out better than the best before it. A try as good as `enough` is the last. One that is
/// refused is passed over; a cancelled one ends this. `None` where none passes.
fn best_sewn<T>(
    tries: &[&dyn Fn() -> Result<Option<T>>],
    enough: Sewn,
    judge: impl Fn(&T, Option<Sewn>) -> Result<Option<Sewn>>,
) -> Result<Option<T>> {
    let mut best: Option<(Sewn, T)> = None;
    for attempt in tries {
        let better = attempt().and_then(|made| {
            let Some(made) = made else { return Ok(None) };
            Ok(judge(&made, best.as_ref().map(|(came, _)| *came))?.map(|came| (came, made)))
        });
        if cancelled() {
            return Err(better.err().unwrap_or_else(|| crate::watch::cancelled_error("blend")));
        }
        if let Ok(Some((came, made))) = better {
            best = Some((came, made));
            if came >= enough {
                break;
            }
        }
    }
    Ok(best.map(|(_, made)| made))
}

/// `blend`, at most `gap` off the edges `picks_a` of `a` and `picks_b` of `b` it was built between,
/// sewn to both by `stitch` (bodies and a tolerance), with the gap of the fit that was kept. Three
/// ways are tried, each within a twentieth over: the blend within its gap; the blend within the
/// largest of 257 even readings of the gap, up to a quarter short of its peak, where Stitch sews
/// less of its edges or leaves them apart; and the plain fit `plain` gives ([`plain_blend`], with
/// its gap) within its even reading. Kept is the first that closes, else the first that can be
/// measured, else the first, of those the check at a feature's end passes: that check, in whatever
/// mode the caller runs ([`crate::validation::Candidate`]). Where it passes none, the plain fit is
/// sewn as [`crate::stitch`] alone would, its check the caller's.
///
/// # Errors
/// The kernel's refusal of the last; the cancellation of a cancelled run.
pub fn sew_blend(
    (a, picks_a): (&Body, &[Vec3]),
    (b, picks_b): (&Body, &[Vec3]),
    (blend, gap): (Body, f64),
    plain: impl Fn() -> Result<(Body, f64)>,
    stitch: impl Fn(&[&Body], f64) -> Result<Body>,
) -> Result<(Body, f64)> {
    let sew = |blend: &Body, within: f64| stitch(&[a, b, blend], within * 1.05 + 1e-9);
    let sewn = |blend: &Body, within: f64, gap: f64| -> Result<Option<(Candidate, f64)>> { Ok(Some((Candidate::of(|| sew(blend, within))?, gap))) };
    let even_reading = |blend: &Body| -> Result<f64> {
        let mut read = 0.0_f64;
        for (body, picks, at_end) in [(a, picks_a, false), (b, picks_b, true)] {
            let line = ChainLine::of(body, &chain(body, picks)?)?;
            let off = boundary_off(blend, &line, at_end)?;
            for f in even(257) {
                read = read.max(off(f)?);
            }
        }
        Ok(read)
    };
    let plain_fit = std::cell::OnceCell::new();
    let plain = || {
        let built = plain_fit.get_or_init(|| plain().and_then(|(made, gap)| Ok((even_reading(&made)?, made, gap))));
        built.as_ref().map_err(Clone::clone)
    };
    let within_peak = || sewn(&blend, gap, gap);
    let within_even = || {
        let read = even_reading(&blend)?;
        if read < gap { sewn(&blend, read, gap) } else { Ok(None) }
    };
    let as_plain = || {
        let (read, made, gap) = plain()?;
        if made.record() == blend.record() { Ok(None) } else { sewn(made, *read, *gap) }
    };
    // A blend between open chains has free sides, which only free edges of the bodies can close.
    let (surf, [[u0, u1], [v0, _]]) = the_face(&blend)?;
    let round = surf.point([u0, v0]) == surf.point([u1, v0]);
    let enough = if round || a.is_surface() || b.is_surface() { Sewn::Closed } else { Sewn::Open };
    let judge = |(sewn, _): &(Candidate, f64), best: Option<Sewn>| -> Result<Option<Sewn>> {
        let closed = !sewn.body.is_surface();
        if !closed && best >= Some(Sewn::Open) {
            return Ok(None);
        }
        sewn.passes()?;
        let came = match closed {
            true => Sewn::Closed,
            false if crate::measure_mass(&sewn.body).is_ok() => Sewn::Open,
            false => Sewn::Unmeasured,
        };
        Ok(Some(came).filter(|came| best.is_none_or(|best| *came > best)))
    };
    if let Some((sewn, gap)) = best_sewn(&[&within_peak, &within_even, &as_plain], enough, judge)? {
        return Ok((sewn.kept(), gap));
    }
    let (read, made, gap) = plain()?;
    Ok((sew(made, *read)?, *gap))
}

/// The least part of a side's leave direction its face's tangent plane must hold (the sine of
/// the direction's angle to the face's normal).
const HELD: f64 = 0.2;

/// How a side picks the face it continues from along each chain edge.
#[derive(Clone, Copy, Debug)]
enum FaceChoice {
    /// The face carried on past the edge most nearly towards the leave direction; where that face
    /// holds less than [`HELD`] of it, as [`FaceChoice::Holding`].
    PastEdge,
    /// The face whose tangent plane holds the most of the leave direction, left on the side it
    /// points to.
    Holding,
}

/// Which face of `body` the blend continues from along each edge of a chain (one per edge, in
/// chain order), picked as `choice` says from the faces each edge bounds. A chain may run along
/// several faces (a tube's rim along the halves of its wall).
fn support_faces(r: &Brep, chain: &Chain, leave: Vec3, size: f64, choice: FaceChoice) -> Result<Vec<Side>> {
    let query = Query::new(r);
    let accept = size * 1e-6 + 1e-9;
    let mut out = Vec::with_capacity(chain.len());
    for &(e, _) in chain {
        let edge = r.edges.get(e).ok_or_else(|| KernelError::Invalid("an edge reference".into()))?;
        let mid = 0.5 * (edge.interval[0] + edge.interval[1]);
        if query.edge_at(e, mid).is_none() {
            return Err(KernelError::Failed("bridge: an edge has no point".into()));
        }
        let past = match choice {
            FaceChoice::PastEdge => query.face_past_edge(e, mid, leave, accept).filter(|p| p.held >= HELD),
            FaceChoice::Holding => None,
        };
        if let Some(past) = past {
            out.push(Side { face: past.face, forward: Some(past.forward), run: boundary_runs_along(r, past.face, e) });
            continue;
        }
        let holding =
            query.face_holding(e, mid, leave, accept).ok_or_else(|| KernelError::Invalid("no face of the body holds a picked edge".into()))?;
        if holding.held < HELD {
            return Err(KernelError::Invalid(
                "the direction towards the other boundary lies in no face at the picked edges: give `align` points to leave by".into(),
            ));
        }
        out.push(Side { face: holding.face, forward: None, run: boundary_runs_along(r, holding.face, e) });
    }
    Ok(out)
}

/// Where the second chain's stations start (as an arclength), and whether they run backwards, so
/// that they pair with the first chain's `a` station by station. An open chain runs from the end
/// `seam` (a point on it) is nearer, or else the way that puts its stations nearer their
/// partners. A closed chain runs round the same way as the first (by their area vectors; the
/// nearer pairing when they stand almost at right angles), from `seam` when given, or else from
/// the start that puts each station closest to its partner: two rims whose seams sit apart would
/// otherwise give a twisted blend.
fn pair_with(a: &[Station], line: &ChainLine, seam: Option<Vec3>) -> Result<(f64, bool)> {
    let count = a.len();
    let cost =
        |start: f64, backwards: bool| -> Result<f64> { Ok(line.stations(count, start, backwards)?.iter().zip(a).map(|(q, p)| p.p.dist(q.p)).sum()) };
    // The least-cost start and way round among `starts` × `directions`.
    let best_of = |starts: &[f64], directions: &[bool]| -> Result<(f64, bool)> {
        let mut best = (0.0, false, f64::INFINITY);
        for &start in starts {
            for &backwards in directions {
                let c = cost(start, backwards)?;
                if c < best.2 {
                    best = (start, backwards, c);
                }
            }
        }
        Ok((best.0, best.1))
    };
    if !line.closed {
        return match seam {
            Some(p) => Ok(line.start_at_seam(p)),
            None => Ok((0.0, cost(0.0, true)? < cost(0.0, false)?)),
        };
    }
    let total = line.length();
    let spacing = total / (count.max(2) - 1) as f64;
    let coarse: Vec<f64> = (0..4 * (count.max(2) - 1)).map(|k| k as f64 * spacing / 4.0).collect();
    // The way round: the same sense as the first loop, unless the two loops stand almost at right
    // angles (then the area vectors cannot say, and the nearer pairing does, with its start).
    let ring = |pts: &[Station]| crate::plane_fit::loop_area(&pts.iter().take(pts.len().saturating_sub(1)).map(|s| s.p).collect::<Vec<_>>());
    let (area_a, area_b) = (ring(a), ring(&line.stations(count, 0.0, false)?));
    let agree = area_a.dot(area_b);
    let (backwards, nearest_start) = if agree.abs() > 0.2 * area_a.len() * area_b.len() {
        (agree < 0.0, None)
    } else {
        let (start, backwards) = best_of(&coarse, &[false, true])?;
        (backwards, Some(start))
    };
    if let Some(p) = seam {
        return Ok((line.start_at_seam(p).0, backwards));
    }
    // The best of starts four to a station spacing, narrowed down to the square root of the
    // rounding unit of a spacing, where a cost smooth near its least stops telling nearby starts
    // apart (a tie keeps the middle third). A thousandth of a spacing (4e-3 mm round a radius-25
    // rim at 41 stations) left the start beside a rim's own vertex where the two rims' seams
    // line up, and the stitch kept a second vertex there once the blend's boundary lay nearer
    // the rim than that (tangency-labs/solidcore#3458).
    let mut start = match nearest_start {
        Some(start) => start,
        None => best_of(&coarse, &[backwards])?.0,
    };
    let (mut lo, mut hi) = (start - spacing / 4.0, start + spacing / 4.0);
    while hi - lo > spacing * f64::EPSILON.sqrt() {
        let (m1, m2) = (lo + (hi - lo) / 3.0, hi - (hi - lo) / 3.0);
        // (a tie keeps the middle third: the least lies between the two)
        let (c1, c2) = (cost(m1, backwards)?, cost(m2, backwards)?);
        if c1 < c2 {
            hi = m2;
        } else if c1 > c2 {
            lo = m1;
        } else {
            (lo, hi) = (m1, m2);
        }
        start = 0.5 * (lo + hi);
    }
    // Where the least lies on a vertex of the chain, the search still ends beside it, on either
    // side: near its least the cost is flat to rounding (over 6e-7 mm either way round a
    // radius-18 rim paired with a radius-4 one). The blend's seam then runs a hair off the rim's
    // vertex, too near for the stitch to split the rim there, and the rim laid on the closed
    // blend crosses its seam by that hair at one end, or not, as the size has it (#38505). A
    // vertex that pairs as closely, to the rounding of the cost, is the start itself. That holds
    // for a rim of one closed edge, whose vertex is its seam. A rim of several edges, a square's,
    // has corners all round: its start stays where the search ended.
    if let Some(vertex) = line.only_vertex_near(start, spacing / 4.0) {
        let stations = line.stations(count, vertex, backwards)?;
        let at_vertex: f64 = stations.iter().zip(a).map(|(q, p)| p.p.dist(q.p)).sum();
        // Each distance is out by a few rounding units of its two points' coordinates and its own
        // length (evaluating the two points, the difference, the root): eight cover them.
        let sizes: f64 = stations.iter().zip(a).map(|(q, p)| p.p.len() + q.p.len()).sum();
        if at_vertex - cost(start, backwards)? <= 8.0 * f64::EPSILON * (at_vertex + sizes) {
            return Ok((vertex, backwards));
        }
    }
    Ok((start, backwards))
}

/// Points along each open chain for pairing its stations, in the order the chain runs.
const PAIRING_SAMPLES: usize = 2049;
/// A blend surface between two picked edge chains of two bodies: the surfaces the blend leaves and
/// arrives at are the faces the chains bound (along each edge, the one carried on past it towards
/// the other chain, [`FaceChoice::PastEdge`]), and each side repeats that surface up to its
/// requested continuity. Each side leaves its face square to the chain, on the side towards the
/// other chain, so the blend carries the face on past its edge and its ends meet faces that run
/// square to the chains without a corner. Two open chains pair their stations square across a spine
/// that leans to the chain turning faster (`rim_pairing::square_pairing`), end to end, unless
/// `align` leans them; each side of such a station leaves its face within the plane square to that
/// spine (`rim_pairing::section_leave`), so a cross-section paired square lies in one plane, and
/// through a bend the cross-sections turn as a fan. Towards the chains' ends each side swings back
/// to square to its own chain, so two blends end to end meet along one edge (#46705). A fan can
/// fold the blend, or its control net, so the blend kept is the first of these fits that builds,
/// does not fold and passes SMLib's check (`first_passing`): the square-paired one, the same with
/// its ends square to the spine, the one at even stations, and the one at `samples` even stations
/// from the faces holding the most of each leave direction ([`FaceChoice::Holding`]). Two closed
/// chains blend station to station from their seams — `seam` (a point on each chain) when given,
/// otherwise the pairing that keeps the blend from twisting; a closed chain does not blend to an
/// open one. `align` sets the direction each side leaves in instead (points in world space,
/// projected into the face); `crown` how full each side is; `stitch` sews the blend to its two
/// bodies where their boundaries meet, or the plainest of those fits ([`plain_blend`]) where only
/// that one closes or passes ([`sew_blend`]). The reply's `gap`, if any, is the largest distance
/// found from the blend boundaries to the input chains ([`boundary_gap`]); one within [`BLEND_FIT`]
/// is stated on the edges of a blend not sewn here ([`stating_its_gap`]), so a Stitch without a
/// tolerance joins them. A blend whose boundary strays more than [`BLEND_FIT`] from its chains at
/// `samples` even stations is rebuilt on more along the same pairing, up to
/// [`MAX_REFINED_STATIONS`]: between chains paired square they bunch where the chains or their
/// faces turn and thin out gradually either side (`station_fractions`), with one on every joint
/// between a chain's edges, where the face may change how it bends (`with_breaks`).
#[allow(clippy::too_many_arguments)]
pub fn blend_between(
    a: &Body,
    picks_a: &[Vec3],
    b: &Body,
    picks_b: &[Vec3],
    orders: [Continuity; 2],
    crown: [f64; 2],
    align: Option<[Vec3; 2]>,
    seam: Option<[Vec3; 2]>,
    samples: usize,
    stitch: bool,
) -> Result<(Body, f64)> {
    let fitted = fitted_blend(a, picks_a, b, picks_b, orders, crown, align, seam, samples, false)?;
    if !stitch {
        return stating_its_gap(fitted, &[a, b]);
    }
    let plain = || plain_blend(a, picks_a, b, picks_b, orders, crown, align, seam, samples);
    sew_blend((a, picks_a), (b, picks_b), fitted, plain, crate::surfaces::stitch)
}

/// The plainest fit of [`blend_between`]'s blend, and its gap: at `samples` even stations, from the
/// faces holding the most of each leave direction, not refitted.
#[allow(clippy::too_many_arguments)]
pub fn plain_blend(
    a: &Body,
    picks_a: &[Vec3],
    b: &Body,
    picks_b: &[Vec3],
    orders: [Continuity; 2],
    crown: [f64; 2],
    align: Option<[Vec3; 2]>,
    seam: Option<[Vec3; 2]>,
    samples: usize,
) -> Result<(Body, f64)> {
    fitted_blend(a, picks_a, b, picks_b, orders, crown, align, seam, samples, true)
}

/// The blend [`blend_between`] keeps, not sewn, or with `plain` [`plain_blend`]'s.
#[allow(clippy::too_many_arguments)]
fn fitted_blend(
    a: &Body,
    picks_a: &[Vec3],
    b: &Body,
    picks_b: &[Vec3],
    orders: [Continuity; 2],
    crown: [f64; 2],
    align: Option<[Vec3; 2]>,
    seam: Option<[Vec3; 2]>,
    samples: usize,
    plain: bool,
) -> Result<(Body, f64)> {
    a.require_brep("blend")?;
    b.require_brep("blend")?;
    crate::checks::blend_between(samples, align, seam)?;
    let chain_a = chain(a, picks_a)?;
    let chain_b = chain(b, picks_b)?;
    let (line_a, line_b) = (ChainLine::of(a, &chain_a)?, ChainLine::of(b, &chain_b)?);
    let (record_a, record_b) = (a.record(), b.record());
    if line_a.closed != line_b.closed {
        return Err(KernelError::Invalid("a closed chain blends only to a closed chain, and an open one only to an open one".into()));
    }
    let nowhere = match align {
        Some(_) => "`align` must not sit on the boundary",
        None => "the two boundaries coincide: there is nothing to blend",
    };
    let [leave_a, leave_b] =
        rim_pairing::leaves_from([line_a.middle()?, line_b.middle()?], align).ok_or_else(|| KernelError::Invalid(nowhere.into()))?;
    let sides_a = support_faces(record_a, &chain_a, leave_a, a.size(), FaceChoice::PastEdge)?;
    let sides_b = support_faces(record_b, &chain_b, leave_b, b.size(), FaceChoice::PastEdge)?;
    let (start_a, backwards_a) = seam.map_or((0.0, false), |[p, _]| line_a.start_at_seam(p));
    let leave = |direction: Vec3| if align.is_some() { Leave::Along(direction) } else { Leave::Across(direction) };
    // Found once, at `samples` stations: found again at each count, a closed chain's start moves.
    let (start_b, backwards_b) = pair_with(&line_a.stations(samples, start_a, backwards_a)?, &line_b, seam.map(|[_, q]| q))?;
    // Two open chains blended square to their edges pair square across; `align` leans the pairs.
    let pairing = if plain || line_a.closed || align.is_some() {
        None
    } else {
        let points = |line: &ChainLine, backwards: bool| -> Result<Vec<Vec3>> {
            Ok(line.stations(PAIRING_SAMPLES, 0.0, backwards)?.iter().map(|s| s.p).collect())
        };
        rim_pairing::square_pairing(&points(&line_a, backwards_a)?, &points(&line_b, backwards_b)?)
    };
    // The paired stations at `params` (fractions of the pairing), each with what its two sides'
    // section planes run square to.
    let paired = |params: &[f64], ends: Ends| -> Result<Option<(Vec<Station>, Vec<Station>, Vec<[Vec3; 2]>)>> {
        let Some(pairing) = &pairing else { return Ok(None) };
        let Some((pairs, spine)) = pairing.pairs(params) else { return Ok(None) };
        let planes = match ends {
            Ends::SquareToTheirChains => pairing.square_at_ends(&pairs, &spine),
            Ends::SquareToTheSpine => Some(spine.iter().map(|s| [*s, *s]).collect()),
        };
        let Some(planes) = planes else { return Ok(None) };
        let a = line_a.stations_at(&pairs.iter().map(|[f, _]| *f).collect::<Vec<_>>(), backwards_a)?;
        let b = line_b.stations_at(&pairs.iter().map(|[_, f]| *f).collect::<Vec<_>>(), backwards_b)?;
        Ok(Some((a, b, planes)))
    };
    // Stations not paired square are even.
    let build = |params: &[f64], breaks: &[usize], square: Option<Ends>, (sides_a, sides_b): (&[Side], &[Side])| -> Result<(Body, f64)> {
        let (stations_a, stations_b, planes, params, breaks) = match square.map(|ends| paired(params, ends)).transpose()?.flatten() {
            Some((a, b, planes)) => (a, b, planes, params.to_vec(), breaks),
            None => {
                let stations_a = line_a.stations(params.len(), start_a, backwards_a)?;
                let stations_b = line_b.stations(params.len(), start_b, backwards_b)?;
                (stations_a, stations_b, Vec::new(), even(params.len()), &[][..])
            }
        };
        let (sections_a, sections_b): (Vec<(Vec3, Vec3)>, Vec<(Vec3, Vec3)>) =
            planes.iter().zip(stations_a.iter().zip(&stations_b)).map(|([a, b], (p, q))| ((*a, q.p - p.p), (*b, p.p - q.p))).unzip();
        let frames_a = frames_on(record_a, sides_a, &stations_a, &line_a, leave(leave_a), &sections_a)?;
        let frames_b = frames_on(record_b, sides_b, &stations_b, &line_b, leave(leave_b), &sections_b)?;
        let made = bridge_round(&frames_a, &frames_b, orders, crown, line_a.closed, &params, breaks)?;
        let gap = boundary_gap(&made, &line_a, false, &params)?.max(boundary_gap(&made, &line_b, true, &params)?);
        Ok((made, gap))
    };
    // Detail finer than the stations' spacing (a short step in a long chain) is cut across
    // between them: rebuilt on more stations while that brings the boundary nearer.
    let fit = |square: Option<Ends>| -> Result<(Body, f64)> {
        let first = build(&even(samples), &[], square, (&sides_a, &sides_b))?;
        if first.1 <= BLEND_FIT {
            return Ok(first);
        }
        // Between chains paired square: how far both chains and their faces turn in equal steps
        // of the pairing, read at partner stations, and where a chain passes from one edge to the
        // next, where its bend may change at once.
        let placing = match (&pairing, square.and_then(|ends| paired(&even(TURN_INTERVALS + 1), ends).ok().flatten())) {
            (Some(pairing), Some((at_a, at_b, _))) => {
                let turn_a = turning(record_a, &sides_a, &line_a, &at_a, leave(leave_a));
                let turn_b = turning(record_b, &sides_b, &line_b, &at_b, leave(leave_b));
                let joints = line_a
                    .joints(backwards_a)
                    .into_iter()
                    .filter_map(|f| pairing.measure_at(0, f))
                    .chain(line_b.joints(backwards_b).into_iter().filter_map(|f| pairing.measure_at(1, f)))
                    .collect::<Vec<f64>>();
                Some((turn_a.iter().zip(&turn_b).map(|(x, y)| x + y).collect::<Vec<f64>>(), joints))
            }
            _ => None,
        };
        refine(first, samples, placing.is_some(), |count| {
            let (params, breaks) =
                placing.as_ref().map_or_else(|| (even(count), Vec::new()), |(turn, joints)| with_breaks(&station_fractions(turn, count), joints));
            build(&params, &breaks, square, (&sides_a, &sides_b))
        })
    };
    // The faces each side's tangent plane holds the most of its leave direction in, left on that
    // side, at `samples` even stations.
    let holding = || -> Result<(Body, f64)> {
        let sides_a = support_faces(record_a, &chain_a, leave_a, a.size(), FaceChoice::Holding)?;
        let sides_b = support_faces(record_b, &chain_b, leave_b, b.size(), FaceChoice::Holding)?;
        build(&even(samples), &[], None, (&sides_a, &sides_b))
    };
    // SMLib's check passes a sheet that folds back on itself; Thicken refuses it. It fails the sheet
    // of any closed blend, by its seam.
    let judge = |(made, gap): &(Body, f64)| -> Result<Fit> {
        Ok(if Query::new(made.record()).face_folds(0) == Some(true) {
            Fit::Poor
        } else if !matches!(crate::validation::failing_check(made)?, crate::Checked::Failed(_)) {
            Fit::Passes
        } else if *gap <= BLEND_FIT {
            Fit::OnItsChains
        } else {
            Fit::Poor
        })
    };
    let (square, leaning, spread) = (|| fit(Some(Ends::SquareToTheirChains)), || fit(Some(Ends::SquareToTheSpine)), || fit(None));
    let fits: Vec<&dyn Fn() -> Result<(Body, f64)>> =
        if pairing.is_some() { vec![&square, &leaning, &spread, &holding] } else { vec![&spread, &holding] };
    let (made, gap) = if plain { holding()? } else { first_passing(&fits, judge)? };
    // The blend's face is new to the operation over `[a, b]`.
    Ok((crate::surfaces::all_new(made, &[a, b])?, gap))
}

/// A fit whose boundary strays more than [`BLEND_FIT`] from its chains (`first`, built on
/// `samples` stations, with that distance), rebuilt by `build` on more stations while that brings
/// its boundary nearer, up to [`MAX_REFINED_STATIONS`]. With `placed`, `build` places stations by
/// where the chains turn, so it builds on `samples` first. A rebuild that fails ends this with the
/// nearest fit so far; a cancelled one, with its cancellation.
fn refine<T>(first: (T, f64), samples: usize, placed: bool, build: impl Fn(usize) -> Result<(T, f64)>) -> Result<(T, f64)> {
    let built = |count: usize| -> Result<Option<(T, f64)>> {
        match build(count) {
            Ok(made) => Ok(Some(made)),
            Err(e) if cancelled() => Err(e),
            Err(_) => Ok(None),
        }
    };
    let (mut made, mut gap) = first;
    let mut count = samples;
    if placed
        && let Some((placed, placed_gap)) = built(count)?
        && placed_gap < gap
    {
        (made, gap) = (placed, placed_gap);
    }
    while gap > BLEND_FIT && count < MAX_REFINED_STATIONS {
        count = (2 * count - 1).min(MAX_REFINED_STATIONS);
        let Some((finer, finer_gap)) = built(count)? else { break };
        if finer_gap >= gap {
            break;
        }
        (made, gap) = (finer, finer_gap);
    }
    Ok((made, gap))
}

/// A fitted blend `made` between `bodies`, its edges stated as far off as they lie from its chains
/// (`gap`), where that is within [`BLEND_FIT`]: a Stitch asked for no tolerance pairs edges within a
/// millionth of the bodies' size or what the edges state. Kept as it was where only so it passes
/// the check at the feature's end.
fn stating_its_gap((made, gap): (Body, f64), bodies: &[&Body]) -> Result<(Body, f64)> {
    if gap > BLEND_FIT {
        return Ok((made, gap));
    }
    let mut record = made.record().clone();
    crate::fill::hold_gap(&mut record, gap);
    let stated = crate::surfaces::all_new(crate::surfaces::surface_body(&record)?, bodies)?;
    let fails = |body: &Body| -> Result<bool> { Ok(matches!(crate::validation::failing_check(body)?, crate::Checked::Failed(_))) };
    Ok((if fails(&stated)? && !fails(&made)? { made } else { stated }, gap))
}

/// How the sections of a blend paired square stand near the ends of its chains.
#[derive(Clone, Copy, Debug)]
enum Ends {
    /// Each side turns to square to its own chain (`rim_pairing::Pairing::square_at_ends`).
    SquareToTheirChains,
    SquareToTheSpine,
}

/// How good a fit of a blend is.
enum Fit {
    /// It does not fold and passes SMLib's check, which Stitch runs on what it sews.
    Passes,
    /// It fails that check, but does not fold and lies on its chains to [`BLEND_FIT`].
    OnItsChains,
    Poor,
}

/// The fit a blend keeps: the first of `fits` that passes; where none does, the first on its
/// chains; else the last that builds, the plainest; where none builds, the first one's refusal. A
/// cancelled build is not built again.
fn first_passing<T>(fits: &[&dyn Fn() -> Result<T>], judge: impl Fn(&T) -> Result<Fit>) -> Result<T> {
    let (mut on_its_chains, mut last, mut refusal) = (None, None, None);
    for fit in fits {
        match fit() {
            Ok(made) => match judge(&made)? {
                Fit::Passes => return Ok(made),
                Fit::OnItsChains => {
                    on_its_chains.get_or_insert(made);
                }
                Fit::Poor => last = Some(made),
            },
            Err(e) if cancelled() => return Err(e),
            Err(e) => {
                refusal.get_or_insert(e);
            }
        }
    }
    on_its_chains.or(last).ok_or_else(|| refusal.unwrap_or_else(|| KernelError::Failed("bridge: no fit to build".into())))
}

#[cfg(test)]
#[path = "bridge_tests.rs"]
mod tests;
