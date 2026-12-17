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
//! curvature. Open spline spans supply these derivatives directly, including at corners.
//! Other supports and interior knots use the five-point stencils on the support.

use cad_geom::det::DetMath;
use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::eval_surface::ExactSurface;
use solidcore_record::Vec3;
use solidcore_record::brep::Brep;
use solidcraft_geom::bspline::{CurveN, HPoint, NurbsSurface};
use solidcraft_geom::prelude::*;

use crate::body::Body;
use crate::continuity_order::Construction;
pub use crate::continuity_order::Continuity;
use crate::surfaces::Chain;
use crate::{KernelError, Result};

pub use solidcraft_kernel_api::op_values::Frame;

/// The edges of `body` picked by points on them, chained: each runs on from the last, and the
/// chain may close. Each is an edge of the body's record (its index) with whether the chain runs
/// along it. Used with [`frames`], whose chain must be a chain of one face's own edges.
pub fn chain(body: &Body, at: &[Vec3]) -> Result<Chain> {
    body.require_brep("blend")?;
    if at.is_empty() || at.len() > 10_000 || at.iter().any(|p| !p.is_finite()) {
        return Err(KernelError::Invalid("pick 1 to 10000 points on the edges of a chain".into()));
    }
    let r = body.record();
    let mut pool: Vec<usize> = Vec::new();
    for p in at {
        let e = crate::surfaces::edge_near(body, *p).ok_or_else(|| KernelError::Invalid("no edge near a picked point".to_string()))?;
        if !pool.contains(&e) {
            pool.push(e);
        }
    }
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
        return Err(KernelError::Invalid("the picked edges do not run on from one another".into()));
    }
    Ok(chain)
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
    body.require_brep("a face chain")?;
    let count = body.record().faces.len();
    if faces.is_empty() || faces.len() > 10_000 || faces.iter().any(|&f| f >= count) {
        return Err(KernelError::Invalid("pick 1 to 10000 faces of the body".into()));
    }
    let form = body.ops_body().ok_or_else(|| KernelError::Failed("a face chain: the body is no SMLib body".into()))?;
    let (ops, order) = &*form;
    solidcore_ops::tangent::tangent_face_chain_ordered(ops, order, faces, angle)
        .map(|chain| chain.members)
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
        if closed && let Some(first) = samples.first().copied() {
            push(&mut samples, first.p, chain.len().saturating_sub(1), first.t);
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
        let t = if span > 1e-12 { lo.t + (hi.t - lo.t) * ((s - lo.s) / span).clamp(0.0, 1.0) } else { lo.t };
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
        even(count).iter().map(|f| self.at(start + sign * total * f)).collect()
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
        let mut best = (f64::INFINITY, 0.0, 0usize, 0.0, 0.0);
        for w in self.samples.windows(2) {
            let (Some(a), Some(b)) = (w.first(), w.get(1)) else { continue };
            let len = a.p.dist(b.p);
            let f = if len > 1e-12 { ((p - a.p).dot(b.p - a.p) / (len * len)).clamp(0.0, 1.0) } else { 0.0 };
            let d = p.dist(a.p + (b.p - a.p) * f);
            if d < best.0 && a.edge == b.edge {
                best = (d, a.s + len * f, a.edge, a.t, b.t);
            }
        }
        let (chord, s, edge, ta, tb) = best;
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

    /// The line the chain runs along at `station`: its edge curve's first derivative there, either
    /// way round and of any length.
    fn tangent(&self, station: &Station) -> Result<Vec3> {
        self.curves
            .get(station.edge)
            .and_then(|(c, _)| c.derivs(station.t))
            .map(|(_, d1)| d1)
            .ok_or_else(|| KernelError::Failed("bridge: the chain has no direction at a station".into()))
    }
}

/// How a side of a bridge leaves its chain at each station.
#[derive(Clone, Copy, Debug)]
enum Leave {
    /// Along the direction, projected into the tangent plane.
    Along(Vec3),
    /// Square to the chain in the tangent plane, on the side the direction points to: the face
    /// carried on past its edge.
    Across(Vec3),
}

/// The support surface's frames along `chain` (a chain of edges of `body`'s face `face`), for a
/// bridge that leaves in direction `leave` (projected into the tangent plane at each station).
pub fn frames(body: &Body, face: usize, chain: &Chain, leave: Vec3, count: usize) -> Result<Vec<Frame>> {
    if !(2..=4097).contains(&count) {
        return Err(KernelError::Invalid("a bridge needs 2 to 4097 stations".into()));
    }
    let line = ChainLine::of(body, chain)?;
    let stations = line.stations(count, 0.0, false)?;
    let r = body.record();
    frames_on(r, &vec![face; chain.len()], &stations, &line, Leave::Along(leave), &[])
}

/// The frames at `stations` (on `line`), each read on the support face of its own edge (`faces`, faces of `r`, one per chain edge): a
/// chain may run along the boundaries of several faces, a tube's rim along the halves of its wall.
/// A station on the vertex where two of those faces meet sits at a corner of one face's
/// parameters, where the shape may not be readable along the leave direction; it is then read on
/// the other face, which holds the same point. A station with a section (`sections`, by index:
/// the normal of its section plane and the way to the other side) leaves within the plane
/// through it ([`section_leave`]), else as `leave` says.
fn frames_on(r: &Brep, faces: &[usize], stations: &[Station], line: &ChainLine, leave: Leave, sections: &[(Vec3, Vec3)]) -> Result<Vec<Frame>> {
    let (Leave::Along(direction) | Leave::Across(direction)) = leave;
    let direction =
        direction.normalized().filter(|l| l.is_finite()).ok_or_else(|| KernelError::Invalid("the leave direction must be a finite vector".into()))?;
    let projected = |n: Vec3| -> Result<Vec3> {
        (direction - n * direction.dot(n))
            .normalized()
            .ok_or_else(|| KernelError::Invalid("the leave direction is normal to the support surface: it has no tangent plane there".to_string()))
    };
    let length = line.length();
    // One support per distinct face, each with its own walk (a parameter hint means nothing on
    // another surface).
    let mut supports: Vec<(usize, Support, Walk)> = Vec::new();
    let mut out = Vec::with_capacity(stations.len());
    'stations: for (k, station) in stations.iter().enumerate() {
        let Station { p, edge, .. } = station;
        let section = sections.get(k).copied();
        let tangent = match leave {
            Leave::Along(_) => None,
            Leave::Across(_) => Some(line.tangent(station)?),
        };
        let along = |n: Vec3| -> Result<Vec3> {
            let towards = projected(n)?;
            let Some(t) = tangent else { return Ok(towards) };
            if let Some(w) = section.and_then(|(normal, other)| section_leave(n, normal, t, other)) {
                return Ok(w);
            }
            let across = n
                .cross(t)
                .normalized()
                .ok_or_else(|| KernelError::Invalid("the chain runs along the support surface's normal: it has no direction across".to_string()))?;
            Ok(if across.dot(towards) < 0.0 { across * -1.0 } else { across })
        };
        let mut tried: Vec<usize> = Vec::with_capacity(2);
        let mut refusal: Option<KernelError> = None;
        for e in line.edges_at(*p, *edge).into_iter().flatten() {
            let Some(&face) = faces.get(e) else { continue };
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
            match support.station(*p, &along, walk, true) {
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
        let (frame, normal) = support.station(*p, &away, &mut walk, shape)?;
        out.push((frame, normal * outward));
    }
    Ok(out)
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
/// the finite-difference step that worked.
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
    /// that normal. Without `read_shape`, the frame's shape is left at zero.
    fn station(&self, p: Vec3, leave: &dyn Fn(Vec3) -> Result<Vec3>, walk: &mut Walk, read_shape: bool) -> Result<(Frame, Vec3)> {
        let (surf, [range_u, range_v], tol) = (&self.surf, self.range, self.tol);
        // The station before this one is the hint where it lands close; a chain that wraps the
        // surface (or a periodic one) falls back to a free search.
        let Some([u, v]) = surf.project(p, walk.hint, tol).or_else(|| surf.project(p, None, tol)) else {
            return Err(KernelError::Invalid("a picked edge is not on the support surface".into()));
        };
        walk.hint = Some([u, v]);
        let fail = || KernelError::Failed("bridge: the support surface has no point there".into());
        let (_, su, sv) = surf.derivs(u, v).ok_or_else(fail)?;
        let n = su.cross(sv).normalized().ok_or_else(|| KernelError::Failed("bridge: the support surface has no normal".into()))?;
        let w = leave(n)?;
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
        if let Some([d1, d2, d3]) = surf.spline_line_derivatives([u, v], [du, dv]) {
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
        walk.step = h;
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
            [j.saturating_sub(1), j]
                .into_iter()
                .filter(|i| *i > from && *i < last)
                .min_by(|x, y| fractions.get(*x).map_or(f64::INFINITY, |f| (f - hi).abs()).total_cmp(&fractions.get(*y).map_or(f64::INFINITY, |f| (f - hi).abs())))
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

/// How far a blend's boundary may stray from its chains (mm) before it is rebuilt on more stations.
const BLEND_FIT: f64 = 1e-3;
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
/// turn, plus the turn of the direction it is left in (`leave`, read on `faces` of `r`) when that
/// reads at every point.
fn turning(r: &Brep, faces: &[usize], line: &ChainLine, points: &[Station], leave: Leave) -> Vec<f64> {
    let angle = |a: Vec3, b: Vec3| a.cross(b).len().det_atan2(a.dot(b));
    let mut turn = vec![0.0; points.len().saturating_sub(1)];
    let chords: Vec<Option<Vec3>> = points.windows(2).map(|w| w.first().zip(w.get(1)).and_then(|(a, b)| (b.p - a.p).normalized())).collect();
    for (k, w) in chords.windows(2).enumerate() {
        if let (Some(Some(d0)), Some(Some(d1))) = (w.first(), w.get(1)) {
            // the turn at a point is shared by the lengths either side of it
            let half = angle(*d0, *d1) / 2.0;
            turn.iter_mut().skip(k).take(2).for_each(|t| *t += half);
        }
    }
    if let Ok(frames) = frames_on(r, faces, points, line, leave, &[]) {
        for (t, w) in turn.iter_mut().zip(frames.windows(2)) {
            if let (Some(a), Some(b)) = (w.first(), w.get(1)) {
                *t += angle(a.leave, b.leave);
            }
        }
    }
    turn
}

/// The largest sampled distance from the bridge boundary to the chain it was built on: sampled
/// four times between neighbouring stations (at `params` along the face) and at least 256 times
/// evenly. The first boundary runs at `v0`, the second at `v1`. Excursions between samples can be
/// missed.
fn boundary_gap(made: &Body, line: &ChainLine, at_end: bool, params: &[f64]) -> Result<f64> {
    let (surf, [[u0, u1], [v0, v1]]) = the_face(made)?;
    let v = if at_end { v1 } else { v0 };
    let mut at = even((4 * params.len().saturating_sub(1)).max(256) + 1);
    at.extend(params.windows(2).flat_map(|w| {
        let (a, b) = (w.first().copied().unwrap_or(0.0), w.get(1).copied().unwrap_or(1.0));
        (1..4).map(move |k| a + (b - a) * f64::from(k) / 4.0)
    }));
    at.sort_by(f64::total_cmp);
    at.dedup_by(|x, y| (*x - *y).abs() < 1e-12);
    let mut worst: f64 = 0.0;
    for f in at {
        let q = surf.point([u0 + (u1 - u0) * f, v]).ok_or_else(|| KernelError::Failed("bridge: the surface has no point there".into()))?;
        let distance =
            line.nearest_with_distance(q).1.ok_or_else(|| KernelError::Failed("bridge: no curve point for a boundary gap sample".into()))?;
        worst = worst.max(distance);
    }
    Ok(worst)
}

/// Which face of `body` the blend continues from along each edge of a chain (one per edge, in
/// chain order, by its index in the body's record): of the faces each edge bounds, the one whose
/// tangent plane holds as much of `leave` as possible there. A chain may run along several faces
/// (a tube's rim along the halves of its wall).
fn support_faces(r: &Brep, chain: &Chain, leave: Vec3, size: f64) -> Result<Vec<usize>> {
    let mut out = Vec::with_capacity(chain.len());
    for &(e, _) in chain {
        let edge = r.edges.get(e).ok_or_else(|| KernelError::Invalid("an edge reference".into()))?;
        let mid = ExactCurve::read(edge.parameters())
            .ok()
            .and_then(|c| c.point(0.5 * (edge.interval[0] + edge.interval[1])))
            .ok_or_else(|| KernelError::Failed("bridge: an edge has no point".into()))?;
        let mut best: Option<(f64, usize)> = None;
        for u in &edge.uses {
            let face = u.face as usize;
            let Some(surf) = r.faces.get(face).and_then(|f| ExactSurface::new(f.parameters()).ok()) else { continue };
            let Some(uv) = surf.project(mid, None, size * 1e-6 + 1e-9) else { continue };
            let Some(n) = surf.derivs(uv[0], uv[1]).and_then(|(_, su, sv)| su.cross(sv).normalized()) else { continue };
            let score = (leave - n * leave.dot(n)).len();
            if best.is_none_or(|(b, _)| score > b) {
                best = Some((score, face));
            }
        }
        let (score, face) = best.ok_or_else(|| KernelError::Invalid("no face of the body holds a picked edge".into()))?;
        if score < 0.2 {
            return Err(KernelError::Invalid(
                "the direction towards the other boundary lies in no face at the picked edges: give `align` points to leave by".into(),
            ));
        }
        out.push(face);
    }
    Ok(out)
}

/// Where the second chain's stations start, and which way they run, so that they pair with the
/// first chain's `a` station by station. An open chain runs from the end `seam` (a point on it)
/// is nearer, or else the way that puts its ends nearer their partners. A closed chain runs round
/// the same way as the first (by their area vectors; the nearer pairing when they stand almost
/// at right angles), from `seam` when given, or else from the start that puts each station
/// closest to its partner: two rims whose seams sit apart would otherwise give a twisted blend.
fn pair_with(a: &[Station], line: &ChainLine, seam: Option<Vec3>) -> Result<Vec<Station>> {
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
        return line.stations(count, 0.0, open_backwards(a, line, seam)?);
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
        return line.stations(count, line.start_at_seam(p).0, backwards);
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
    line.stations(count, start, backwards)
}

/// Whether the open chain `line` runs backwards to pair with the first chain's `a` stations: from
/// the end `seam` is nearer, or else the way that puts its stations nearer their partners.
fn open_backwards(a: &[Station], line: &ChainLine, seam: Option<Vec3>) -> Result<bool> {
    if let Some(p) = seam {
        return Ok(line.start_at_seam(p).1);
    }
    let cost = |backwards: bool| -> Result<f64> { Ok(line.stations(a.len(), 0.0, backwards)?.iter().zip(a).map(|(q, p)| p.p.dist(q.p)).sum()) };
    Ok(cost(true)? < cost(false)?)
}

/// Points along each open chain for pairing its stations, in the order the chain runs.
const PAIRING_SAMPLES: usize = 2049;
/// Cells of mean arclength the pairing is shaped on.
const PAIRING_CELLS: usize = 4096;
/// How fast one chain's arclength may run ahead of the other's, per unit of their mean: 1.2 keeps
/// each chain moving at least a quarter as fast as the other.
const PAIRING_SLOPE: f64 = 1.2;
/// How far either side a chain's turning is averaged for its share of the spine, in gaps.
const TURN_REACH: f64 = 2.0;
/// Turning per gap (radians) below which a chain counts as straight: two such chains share the
/// spine equally, and one that turns faster takes it over as the square of its turning.
const TURN_FLOOR: f64 = 0.3;
/// How wide the pairing is smoothed, in gaps: wider washes out the fan through a shorter bend.
const PAIRING_SMOOTH: f64 = 0.5;
/// A section plane must cross the chain at least this steeply (sin 30 degrees) to set how a
/// side leaves: flatter, the side leaves square to the chain.
const SECTION_ACROSS: f64 = 0.5;

/// The square partner on `b` of each point of `a` that has one, as (arclength on `a`, on `b`):
/// the nearest point of `b` whose chord from it runs square to the sum of the two chains'
/// directions there. Where one chain's direction outweighs the other's, a chord square to it
/// also reaches far along the other chain; the nearest is the rib. `da`, `db` are the chains'
/// directions at their points, `sa`, `sb` the arclengths.
fn square_partners(a: &[Vec3], da: &[Vec3], sa: &[f64], b: &[Vec3], db: &[Vec3], sb: &[f64]) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    for ((p, d), &s) in a.iter().zip(da).zip(sa) {
        let off: Vec<f64> = b.iter().zip(db).map(|(q, e)| (*q - *p).dot(*d + *e)).collect();
        let nearest = off
            .windows(2)
            .zip(b.windows(2).zip(sb.windows(2)))
            .filter_map(|(f, (q, t))| {
                let (&f0, &f1, &q0, &q1, &t0, &t1) = (f.first()?, f.get(1)?, q.first()?, q.get(1)?, t.first()?, t.get(1)?);
                (f0 <= 0.0 && f1 > 0.0).then(|| {
                    let x = f0 / (f0 - f1);
                    ((q0 + (q1 - q0) * x).dist(*p), t0 + (t1 - t0) * x)
                })
            })
            .min_by(|x, y| x.0.total_cmp(&y.0));
        if let Some((_, t)) = nearest {
            out.push((s, t));
        }
    }
    out
}

/// Two open chains paired across: `a` and `b` are points along the chains in the order each
/// runs. Each pair's chord runs square to the
/// chains' mean direction there, so a chain that turns or climbs where the other does not still
/// meets it straight across; equal fractions pair points that drift apart along the chains. Where
/// a chain bends tighter than the gap, its square partners fold back on the other chain: there
/// one chain runs ahead of the other no faster than [`PAIRING_SLOPE`] allows, through the middle
/// of the fold. The first points pair, and the last: where one chain runs on past the other, the
/// pairs swing from square to those ends over three times the overhang. "Square" is to a spine
/// that leans to the chain turning faster ([`TURN_FLOOR`], turning averaged over [`TURN_REACH`]
/// gaps): opposite a straight chain the pairs leave a bend square to it and fan out or bunch on
/// the straight one. The pairing is then smoothed over [`PAIRING_SMOOTH`] gaps, the swings to the
/// ends kept as they are. `None` when the chains do not run side by side.
fn square_pairing(a: &[Vec3], b: &[Vec3]) -> Option<Pairing> {
    let along = |p: &[Vec3]| -> Vec<f64> {
        std::iter::once(0.0)
            .chain(p.windows(2).scan(0.0, |s, w| {
                *s += w.first().zip(w.get(1)).map_or(0.0, |(x, y)| x.dist(*y));
                Some(*s)
            }))
            .collect()
    };
    let directions = |p: &[Vec3]| -> Option<Vec<Vec3>> {
        (0..p.len()).map(|i| (*p.get((i + 1).min(p.len().saturating_sub(1)))? - *p.get(i.saturating_sub(1))?).normalized()).collect()
    };
    let (sa, sb) = (along(a), along(b));
    let (la, lb) = (*sa.last()?, *sb.last()?);
    let (da, db) = (directions(a)?, directions(b)?);
    if !(la > 0.0 && lb > 0.0) {
        return None;
    }
    let mut chords: Vec<f64> =
        square_partners(a, &da, &sa, b, &db, &sb).into_iter().filter_map(|(s, t)| Some(point_at(a, &sa, s)?.dist(point_at(b, &sb, t)?))).collect();
    chords.sort_by(f64::total_cmp);
    let gap = *chords.get(chords.len() / 2)?;
    let weighed = |d: &[Vec3], at: &[f64]| -> Option<Vec<Vec3>> {
        let rates = averaged(&turning_rates(d, at)?, at, TURN_REACH * gap)?;
        d.iter().zip(rates).map(|(v, k)| Some(*v * ((k * gap) * (k * gap) + TURN_FLOOR * TURN_FLOOR))).collect()
    };
    let (da, db) = (weighed(&da, &sa)?, weighed(&db, &sb)?);
    // Square partners found from both chains, as (mean arclength, how far `b`'s arclength runs
    // ahead of `a`'s): a fold shows as several values at one mean.
    let mut square: Vec<(f64, f64)> = square_partners(a, &da, &sa, b, &db, &sb)
        .into_iter()
        .chain(square_partners(b, &db, &sb, a, &da, &sa).into_iter().map(|(t, s)| (s, t)))
        .map(|(s, t)| (0.5 * (s + t), t - s))
        .collect();
    square.sort_by(|x, y| x.0.total_cmp(&y.0));
    if square.len() < 2 {
        return None;
    }
    let (&(m0, d0), &(m1, d1)) = (square.first()?, square.last()?);
    let ahead = |m: f64| -> Option<f64> {
        if m <= m0 {
            return Some(d0);
        }
        if m >= m1 {
            return Some(d1);
        }
        let k = square.partition_point(|x| x.0 < m).clamp(1, square.len() - 1);
        let (&(ma, xa), &(mb, xb)) = (square.get(k - 1)?, square.get(k)?);
        Some(if mb > ma { xa + (xb - xa) * (m - ma) / (mb - ma) } else { xa })
    };
    let total = 0.5 * (la + lb);
    let (lead_in, lead_out) = (-d0, lb - la - d1);
    let (run_in, run_out) = (3.0 * lead_in.abs(), 3.0 * lead_out.abs());
    if run_in + run_out >= total {
        return None;
    }
    let ease = |x: f64| {
        let x = x.clamp(0.0, 1.0);
        x * x * (3.0 - 2.0 * x)
    };
    let swing = |x: f64, run: f64| if run > 0.0 { ease(x / run) } else { 1.0 };
    let cell = total / PAIRING_CELLS as f64;
    let leads: Vec<f64> = (0..=PAIRING_CELLS)
        .map(|k| {
            let m = cell * k as f64;
            lead_in * (1.0 - swing(m, run_in)) + lead_out * (1.0 - swing(total - m, run_out))
        })
        .collect();
    let target: Vec<f64> = leads.iter().enumerate().map(|(k, lead)| Some(ahead(cell * k as f64)? + lead)).collect::<Option<_>>()?;
    // The mean of the highest curve under the target and the lowest over it whose slope stays
    // within the limit: the target itself where it is that gentle, the middle of a fold where not.
    let rise = PAIRING_SLOPE * cell;
    let (mut under, mut over) = (target.clone(), target);
    let n = under.len();
    for pass in [false, true] {
        let order: Vec<usize> = if pass { (0..n - 1).rev().collect() } else { (1..n).collect() };
        for k in order {
            let near = if pass { k + 1 } else { k - 1 };
            let (Some(&u), Some(&o)) = (under.get(near), over.get(near)) else { continue };
            if let Some(x) = under.get_mut(k) {
                *x = x.min(u + rise);
            }
            if let Some(x) = over.get_mut(k) {
                *x = x.max(o - rise);
            }
        }
    }
    let middle: Vec<f64> = under.iter().zip(&over).zip(&leads).map(|((u, o), lead)| 0.5 * (u + o) - lead).collect();
    let half = (1..PAIRING_CELLS).take_while(|h| (2 * h + 1) as f64 * cell <= PAIRING_SMOOTH * gap).count();
    let mut d: Vec<f64> = box_smoothed(&middle, half, 3)?.iter().zip(&leads).map(|(x, lead)| x + lead).collect();
    let (e0, e1) = (-*d.first()?, lb - la - *d.last()?);
    for (k, x) in d.iter_mut().enumerate() {
        let f = k as f64 / PAIRING_CELLS as f64;
        *x += e0 * (1.0 - f) + e1 * f;
    }
    // The longer of the two chains' steps along the cells, summed.
    let measure: Vec<f64> = std::iter::once(0.0)
        .chain(d.windows(2).scan(0.0, |w, pair| {
            let step = pair.first().zip(pair.get(1)).map_or(cell, |(x, y)| 0.5 * (y - x));
            *w += (cell - step).abs().max((cell + step).abs());
            Some(*w)
        }))
        .collect();
    Some(Pairing { cell, ahead: d, measure, lengths: [la, lb], along: [sa, sb], directions: [da, db] })
}

/// Two open chains paired square across ([`square_pairing`]): how far the second runs `ahead` of
/// the first at equal steps `cell` of their mean arclength, and the pairing's `measure` there: the
/// longer of the two chains' steps, summed. Stations even in that measure space neither chain
/// wider than the even spacing. With the chains' `lengths`, their points' arclengths (`along`) and
/// directions there, each scaled by its chain's share of the spine.
struct Pairing {
    cell: f64,
    ahead: Vec<f64>,
    measure: Vec<f64>,
    lengths: [f64; 2],
    along: [Vec<f64>; 2],
    directions: [Vec<Vec3>; 2],
}

impl Pairing {
    /// The arclengths along both chains at cell `k` and `f` of the way to the next.
    fn arclengths(&self, k: usize, f: f64) -> Option<[f64; 2]> {
        let (xa, xb) = (*self.ahead.get(k)?, *self.ahead.get(k + 1).or(self.ahead.get(k))?);
        let (m, x) = (self.cell * (k as f64 + f), xa + (xb - xa) * f);
        let [la, lb] = self.lengths;
        Some([(m - 0.5 * x).clamp(0.0, la), (m + 0.5 * x).clamp(0.0, lb)])
    }

    /// The pairs at `fractions` (rising from 0 to 1) of the measure, as fractions of each chain's
    /// length, and each pair's spine: the chains' directions summed by their shares, which its
    /// section plane runs square to. `None` unless both chains' fractions rise strictly.
    fn pairs(&self, fractions: &[f64]) -> Option<(Vec<[f64; 2]>, Vec<Vec3>)> {
        let ([la, lb], w) = (self.lengths, &self.measure);
        let (longest, n) = (*w.last()?, w.len());
        let mut out = Vec::with_capacity(fractions.len());
        let mut spine = Vec::with_capacity(fractions.len());
        let (mut prev_s, mut prev_t) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for &fraction in fractions {
            let [s, t] = if fraction <= 0.0 {
                [0.0, 0.0]
            } else if fraction >= 1.0 {
                [la, lb]
            } else {
                let target = longest * fraction;
                let k = w.partition_point(|x| *x < target).clamp(1, n - 1);
                let (&wa, &wb) = (w.get(k - 1)?, w.get(k)?);
                self.arclengths(k - 1, if wb > wa { ((target - wa) / (wb - wa)).clamp(0.0, 1.0) } else { 0.0 })?
            };
            if !(s > prev_s && t > prev_t) {
                return None;
            }
            (prev_s, prev_t) = (s, t);
            out.push([s / la, t / lb]);
            let ([sa, sb], [da, db]) = (&self.along, &self.directions);
            spine.push((point_at(da, sa, s)? + point_at(db, sb, t)?).normalized()?);
        }
        Some((out, spine))
    }

    /// The fraction of the measure where chain `side` (0: the first, 1: the second) reaches
    /// `fraction` of its length.
    fn measure_at(&self, side: usize, fraction: f64) -> Option<f64> {
        let target = fraction * self.lengths.get(side)?;
        let reach = |k: usize| self.arclengths(k, 0.0).and_then(|l| l.get(side).copied());
        let n = self.measure.len();
        let k = (1..n).find(|k| reach(*k).is_some_and(|x| x >= target)).unwrap_or(n - 1);
        let (lo, hi, wa, wb) = (reach(k - 1)?, reach(k)?, *self.measure.get(k - 1)?, *self.measure.get(k)?);
        let f = if hi > lo { ((target - lo) / (hi - lo)).clamp(0.0, 1.0) } else { 0.0 };
        Some((wa + (wb - wa) * f) / self.measure.last()?)
    }
}

/// The point at arclength `s` along the polyline `p` whose points lie at arclengths `at`.
fn point_at(p: &[Vec3], at: &[f64], s: f64) -> Option<Vec3> {
    let k = at.partition_point(|x| *x < s).clamp(1, p.len().max(2) - 1);
    let (&s0, &s1, &p0, &p1) = (at.get(k - 1)?, at.get(k)?, p.get(k - 1)?, p.get(k)?);
    let f = if s1 > s0 { ((s - s0) / (s1 - s0)).clamp(0.0, 1.0) } else { 0.0 };
    Some(p0 + (p1 - p0) * f)
}

/// How fast the directions `d` (unit, at arclengths `at`) turn at each point, per unit length:
/// the mean over the steps either side of it.
fn turning_rates(d: &[Vec3], at: &[f64]) -> Option<Vec<f64>> {
    let steps: Vec<f64> = d
        .windows(2)
        .zip(at.windows(2))
        .map(|(v, s)| {
            let (Some(p), Some(q), Some(s0), Some(s1)) = (v.first(), v.get(1), s.first(), s.get(1)) else { return 0.0 };
            if s1 > s0 { p.dist(*q) / (s1 - s0) } else { 0.0 }
        })
        .collect();
    (0..d.len())
        .map(|i| {
            let near: Vec<f64> = [i.checked_sub(1), Some(i)].into_iter().flatten().filter_map(|k| steps.get(k).copied()).collect();
            Some(if near.is_empty() { 0.0 } else { near.iter().sum::<f64>() / near.len() as f64 })
        })
        .collect()
}

/// Each of `values` (at arclengths `at`) averaged with those within `reach` of it, weighed down
/// linearly with the distance.
fn averaged(values: &[f64], at: &[f64], reach: f64) -> Option<Vec<f64>> {
    if !(reach > 0.0) {
        return Some(values.to_vec());
    }
    let (mut lo, mut hi) = (0, 0);
    at.iter()
        .map(|&x| {
            while at.get(lo).is_some_and(|y| *y < x - reach) {
                lo += 1;
            }
            while at.get(hi).is_some_and(|y| *y <= x + reach) {
                hi += 1;
            }
            let (sum, weight) = (lo..hi).filter_map(|k| Some((*values.get(k)?, 1.0 - (at.get(k)? - x).abs() / reach))).fold((0.0, 0.0), |(s, w), (v, f)| (s + v * f, w + f));
            (weight > 0.0).then(|| sum / weight)
        })
        .collect()
}

/// `x` averaged `passes` times over windows of `half` either side, the ends held beyond the
/// first and last values.
fn box_smoothed(x: &[f64], half: usize, passes: usize) -> Option<Vec<f64>> {
    let (&first, &last) = (x.first()?, x.last()?);
    let width = (2 * half + 1) as f64;
    let mut out = x.to_vec();
    for _ in 0..passes {
        let padded = std::iter::repeat_n(first, half).chain(out.iter().copied()).chain(std::iter::repeat_n(last, half));
        let sums: Vec<f64> = std::iter::once(0.0)
            .chain(padded.scan(0.0, |s, v| {
                *s += v;
                Some(*s)
            }))
            .collect();
        out = (0..x.len()).map(|i| Some((sums.get(i + 2 * half + 1)? - sums.get(i)?) / width)).collect::<Option<_>>()?;
    }
    Some(out)
}

/// How a side leaves its face (unit normal `n`) within the section plane `normal`: along the
/// line the face's tangent plane shares with it, on the side `other` points to. `None` when the
/// section plane lies within 30 degrees of the chain's direction `tangent`, where that line
/// would run nearly along the chain.
fn section_leave(n: Vec3, normal: Vec3, tangent: Vec3, other: Vec3) -> Option<Vec3> {
    if tangent.dot(normal).abs() < SECTION_ACROSS {
        return None;
    }
    let w = n.cross(normal).normalized()?;
    Some(if w.dot(other) < 0.0 { w * -1.0 } else { w })
}

/// A blend surface between two picked edge chains of two bodies: the surfaces the blend leaves
/// and arrives at are the faces the chains bound (along each edge, the best-facing one), and each
/// side repeats that surface up to its requested continuity. Each side leaves its face square to
/// the chain, on the side towards the other chain, so the blend carries the face on past its edge
/// and its ends meet faces that run square to the chains without a corner. Two open chains pair
/// their stations square across a spine that leans to the chain turning faster (`square_pairing`), end to end,
/// unless `align` leans them; each side of such a station leaves its face within the plane square
/// to that spine (`section_leave`), so a cross-section paired square lies in one plane, and
/// through a bend the cross-sections turn as a fan. Two closed chains blend station to
/// station from their seams — `seam` (a point on each chain) when given, otherwise the pairing
/// that keeps the blend from twisting; a closed chain does not blend to an open one.
/// `align` sets the direction each side leaves in instead (points in world space, projected into
/// the face); `crown` how full each side is; `stitch` sews the blend to its two bodies where their
/// boundaries meet. The reply's `gap`, if any, is the largest sampled distance from the blend
/// boundaries to the input chains. A blend whose boundary strays more than [`BLEND_FIT`] from its
/// chains at `samples` even stations is rebuilt on more, up to [`MAX_REFINED_STATIONS`]: between
/// chains paired square they bunch where the chains or their faces turn and thin out gradually
/// either side (`station_fractions`), with one on every joint between a chain's edges, where the face may change how it bends
/// (`with_breaks`).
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
    let (mid_a, mid_b) = (line_a.middle()?, line_b.middle()?);
    let (leave_a, leave_b) = match align {
        Some([p, q]) => (
            (p - mid_a).normalized().ok_or_else(|| KernelError::Invalid("`align` must not sit on the boundary".into()))?,
            (q - mid_b).normalized().ok_or_else(|| KernelError::Invalid("`align` must not sit on the boundary".into()))?,
        ),
        None => (
            (mid_b - mid_a).normalized().ok_or_else(|| KernelError::Invalid("the two boundaries coincide: there is nothing to blend".into()))?,
            (mid_a - mid_b).normalized().ok_or_else(|| KernelError::Invalid("the two boundaries coincide: there is nothing to blend".into()))?,
        ),
    };
    let faces_a = support_faces(record_a, &chain_a, leave_a, a.size())?;
    let faces_b = support_faces(record_b, &chain_b, leave_b, b.size())?;
    let (start_a, backwards_a) = seam.map_or((0.0, false), |[p, _]| line_a.start_at_seam(p));
    let leave = |direction: Vec3| if align.is_some() { Leave::Along(direction) } else { Leave::Across(direction) };
    let seam_b = seam.map(|[_, q]| q);
    // Two open chains blended square to their edges pair square across; `align` leans the pairs.
    let pairing = if line_a.closed || align.is_some() {
        None
    } else {
        let backwards_b = open_backwards(&line_a.stations(samples, start_a, backwards_a)?, &line_b, seam_b)?;
        let points = |line: &ChainLine, backwards: bool| -> Result<Vec<Vec3>> {
            Ok(line.stations(PAIRING_SAMPLES, 0.0, backwards)?.iter().map(|s| s.p).collect())
        };
        square_pairing(&points(&line_a, backwards_a)?, &points(&line_b, backwards_b)?).map(|p| (p, backwards_b))
    };
    // The paired stations at `params` (fractions of the pairing), each with its spine.
    let paired = |params: &[f64]| -> Result<Option<(Vec<Station>, Vec<Station>, Vec<Vec3>)>> {
        let Some((pairing, backwards_b)) = &pairing else { return Ok(None) };
        let Some((pairs, spine)) = pairing.pairs(params) else { return Ok(None) };
        let a = line_a.stations_at(&pairs.iter().map(|[f, _]| *f).collect::<Vec<_>>(), backwards_a)?;
        let b = line_b.stations_at(&pairs.iter().map(|[_, f]| *f).collect::<Vec<_>>(), *backwards_b)?;
        Ok(Some((a, b, spine)))
    };
    // Stations not paired square are even.
    let build = |params: &[f64], breaks: &[usize]| -> Result<(Body, f64)> {
        let (stations_a, stations_b, spine, params, breaks) = match paired(params)? {
            Some((a, b, spine)) => (a, b, spine, params.to_vec(), breaks),
            None => {
                let stations_a = line_a.stations(params.len(), start_a, backwards_a)?;
                let stations_b = pair_with(&stations_a, &line_b, seam_b)?;
                (stations_a, stations_b, Vec::new(), even(params.len()), &[][..])
            }
        };
        let sections = |sign: f64| -> Vec<(Vec3, Vec3)> {
            spine.iter().zip(stations_a.iter().zip(&stations_b)).map(|(s, (p, q))| (*s, (q.p - p.p) * sign)).collect()
        };
        let frames_a = frames_on(record_a, &faces_a, &stations_a, &line_a, leave(leave_a), &sections(1.0))?;
        let frames_b = frames_on(record_b, &faces_b, &stations_b, &line_b, leave(leave_b), &sections(-1.0))?;
        let made = bridge_round(&frames_a, &frames_b, orders, crown, line_a.closed, &params, breaks)?;
        let gap = boundary_gap(&made, &line_a, false, &params)?.max(boundary_gap(&made, &line_b, true, &params)?);
        Ok((made, gap))
    };
    // Detail finer than the stations' spacing (a short step in a long chain) is cut across
    // between them: rebuilt on more stations while that brings the boundary nearer.
    let mut count = samples;
    let (mut made, mut gap) = build(&even(count), &[])?;
    if gap > BLEND_FIT {
        // Between chains paired square: how far both chains and their faces turn in equal steps
        // of the pairing, read at partner stations, and where a chain passes from one edge to the
        // next, where its bend may change at once.
        let placing = match (&pairing, paired(&even(TURN_INTERVALS + 1))?) {
            (Some((pairing, backwards_b)), Some((at_a, at_b, _))) => {
                let turn_a = turning(record_a, &faces_a, &line_a, &at_a, leave(leave_a));
                let turn_b = turning(record_b, &faces_b, &line_b, &at_b, leave(leave_b));
                let joints = line_a
                    .joints(backwards_a)
                    .into_iter()
                    .filter_map(|f| pairing.measure_at(0, f))
                    .chain(line_b.joints(*backwards_b).into_iter().filter_map(|f| pairing.measure_at(1, f)))
                    .collect::<Vec<f64>>();
                Some((turn_a.iter().zip(&turn_b).map(|(x, y)| x + y).collect::<Vec<f64>>(), joints))
            }
            _ => None,
        };
        let spacing = |count: usize| {
            placing.as_ref().map_or_else(|| (even(count), Vec::new()), |(turn, joints)| with_breaks(&station_fractions(turn, count), joints))
        };
        if placing.is_some() {
            let (params, breaks) = spacing(count);
            if let Ok((placed, placed_gap)) = build(&params, &breaks)
                && placed_gap < gap
            {
                (made, gap) = (placed, placed_gap);
            }
        }
        while gap > BLEND_FIT && count < MAX_REFINED_STATIONS {
            count = (2 * count - 1).min(MAX_REFINED_STATIONS);
            let (params, breaks) = spacing(count);
            let Ok((finer, finer_gap)) = build(&params, &breaks) else { break };
            if finer_gap >= gap {
                break;
            }
            (made, gap) = (finer, finer_gap);
        }
    }
    // The blend's face is new to the operation over `[a, b]`.
    let blend = crate::surfaces::all_new(made, &[a, b])?;
    if !stitch {
        return Ok((blend, gap));
    }
    // Use the measured distances at the boundary stations to choose a sewing tolerance.
    let out = crate::surfaces::stitch(&[a, b, &blend], gap * 1.05 + 1e-9)?;
    Ok((out, gap))
}

#[cfg(test)]
#[path = "bridge_tests.rs"]
mod tests;
