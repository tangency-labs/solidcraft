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

use scx_curve::Curve;
use scx_num::vector2d::Point2;
use scx_nurbs::Approach;
use scx_nurbs_surface::{NurbsSurface as SplineSurface, ParamAxis};
use solidcraft_geom::bspline::{CurveN, HPoint, NurbsSurface};
use solidcraft_geom::prelude::*;
use solidcraft_math::det::DetMath;
use solidcraft_values::Vec3;

use crate::body::Body;
use crate::continuity_order::Construction;
pub use crate::continuity_order::Continuity;
use crate::surfaces::Chain;
use crate::{KernelError, Result};

/// One station of a boundary: where the bridge starts, the direction it leaves in, and what the
/// support surface does there along that direction.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    /// The point on the boundary.
    pub p: Vec3,
    /// Unit direction the bridge leaves *towards the other boundary*, in the tangent plane of
    /// the support surface at `p`.
    pub leave: Vec3,
    /// The support surface's curvature vector along `leave` (zero on a plane).
    pub bend: Vec3,
    /// The arclength derivative of `bend` along `leave` (zero on a plane).
    pub bend_change: Vec3,
}

/// A point of scx's as SolidCraft's.
fn v3(p: scx_num::vector3d::Point3) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

/// A vector of scx's as SolidCraft's.
fn d3(v: scx_num::vector3d::Vec3) -> Vec3 {
    Vec3::new(v.x, v.y, v.z)
}

/// The point of `curve` at `t`, where it is finite.
pub(crate) fn curve_point(curve: &Curve, t: f64) -> Option<Vec3> {
    Some(v3(curve.point(t))).filter(|p| p.is_finite())
}

/// The point of `curve` at `t` and its first derivative there, where finite.
pub(crate) fn curve_derivs(curve: &Curve, t: f64) -> Option<(Vec3, Vec3)> {
    let jet = curve.jet::<1>(t, Approach::Above);
    let (p, d) = (v3(jet.point), d3(jet.d[0]));
    (p.is_finite() && d.is_finite()).then_some((p, d))
}

/// Edge `e` of `body` (its index in the body's edge order): its curve and its interval, start
/// to end. A collapsed edge has none.
pub(crate) fn edge_curve(body: &Body, e: usize) -> Result<(Curve, [f64; 2])> {
    let edge = body.scx()?.edge(body.edge_id(e)?).ok_or_else(|| KernelError::Invalid("an edge reference".into()))?;
    match edge.shape() {
        scx_brep::EdgeShape::Curve { curve, interval } => Ok((curve.clone(), [interval.min(), interval.max()])),
        _ => Err(KernelError::Invalid("a picked edge has collapsed to a point".into())),
    }
}

/// The start and end vertices of edge `e` of `body`.
pub(crate) fn edge_ends(body: &Body, e: usize) -> Result<[scx_brep::VertexId; 2]> {
    Ok(body.scx()?.edge(body.edge_id(e)?).ok_or_else(|| KernelError::Invalid("an edge reference".into()))?.ends())
}

/// The faces (their indices) edge `e` of `body` bounds.
pub(crate) fn edge_faces(body: &Body, e: usize) -> Result<Vec<usize>> {
    let ids = body.ids().ok_or_else(|| KernelError::Failed("a mesh body has no edges".into()))?;
    let edge = body.scx()?.edge(body.edge_id(e)?).ok_or_else(|| KernelError::Invalid("an edge reference".into()))?;
    let mut out: Vec<usize> = edge.fins().filter_map(|fin| ids.face_index(fin.face)).collect();
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

/// A face's surface read at parameters: scx's surface, and where its parameters run (a
/// direction that is not bounded runs without bound).
#[derive(Clone, Debug)]
pub(crate) struct SurfaceEval {
    surface: scx_surface::Surface,
    range: [(f64, f64); 2],
}

impl SurfaceEval {
    /// Face `face` of `body`: its surface, and its parameter box (the face's uv box).
    pub(crate) fn of(body: &Body, face: usize) -> Result<(SurfaceEval, [[f64; 2]; 2])> {
        let f = body.scx()?.face(body.face_id(face)?).ok_or_else(|| KernelError::Invalid(format!("no face {face}")))?;
        let uv = f.uv_box().ok_or_else(|| KernelError::Failed(format!("face {face} has no bounded parameter box")))?;
        Ok((SurfaceEval::new(f.surface()), [[uv.x_min(), uv.x_max()], [uv.y_min(), uv.y_max()]]))
    }

    pub(crate) fn new(surface: &scx_surface::Surface) -> SurfaceEval {
        let d = surface.domain();
        let bound = |p: scx_num::domain::ParamDomain| match p {
            scx_num::domain::ParamDomain::Bounded(x) => (x.min(), x.max()),
            _ => (f64::NEG_INFINITY, f64::INFINITY),
        };
        SurfaceEval { surface: surface.clone(), range: [bound(d.u), bound(d.v)] }
    }

    /// The surface's point at `uv`, where finite.
    pub(crate) fn point(&self, uv: [f64; 2]) -> Option<Vec3> {
        Some(v3(self.surface.point(Point2::new(uv[0], uv[1])))).filter(|p| p.is_finite())
    }

    /// The point and the first partials at `(u, v)`, where finite.
    pub(crate) fn derivs(&self, u: f64, v: f64) -> Option<(Vec3, Vec3, Vec3)> {
        let jet = self.surface.jet::<1>(Point2::new(u, v), [Approach::Above; 2]);
        let (p, su, sv) = (d3(jet.get(0, 0)?), d3(jet.get(1, 0)?), d3(jet.get(0, 1)?));
        [p, su, sv].iter().all(|x| x.is_finite()).then_some((p, su, sv))
    }

    /// The first three derivatives of the parameter line from `uv` along `[du, dv]`, from the
    /// surface's own partials (on the pieces that line runs into).
    fn line_derivatives(&self, uv: [f64; 2], [du, dv]: [f64; 2]) -> Option<[Vec3; 3]> {
        let side = |d: f64| if d < 0.0 { Approach::Below } else { Approach::Above };
        self.line_on(OnSide { uv, side: [side(du), side(dv)] }, [du, dv])
    }

    /// [`Self::line_derivatives`] on the pieces `at` names.
    fn line_on(&self, at: OnSide, [du, dv]: [f64; 2]) -> Option<[Vec3; 3]> {
        let jet = self.surface.jet::<3>(Point2::new(at.uv[0], at.uv[1]), at.side);
        let g = |i: usize, j: usize| jet.get(i, j).map(d3);
        let d1 = g(1, 0)? * du + g(0, 1)? * dv;
        let d2 = g(2, 0)? * (du * du) + g(1, 1)? * (2.0 * du * dv) + g(0, 2)? * (dv * dv);
        let d3v = g(3, 0)? * (du * du * du) + g(2, 1)? * (3.0 * du * du * dv) + g(1, 2)? * (3.0 * du * dv * dv) + g(0, 3)? * (dv * dv * dv);
        [d1, d2, d3v].iter().all(|x| x.is_finite()).then_some([d1, d2, d3v])
    }

    /// The first partials on the pieces `at` names, where finite.
    fn tangents_on(&self, at: OnSide) -> Option<(Vec3, Vec3)> {
        let jet = self.surface.jet::<1>(Point2::new(at.uv[0], at.uv[1]), at.side);
        let (su, sv) = (d3(jet.get(1, 0)?), d3(jet.get(0, 1)?));
        (su.is_finite() && sv.is_finite()).then_some((su, sv))
    }

    /// Where a spline is read on the side of a knot a face keeps (solidcore's `partials_kept`), for
    /// a face whose boundary runs along the knot at `uv` in the direction `run`, the face on its left
    /// seen from the natural normal `S_u x S_v`. The spans either side can bend differently, and the
    /// one past the boundary is no part of the face. A knot that crosses the boundary has the face on
    /// both sides and tells no side. `along` is the tangent the shape is read along. The ends of a
    /// direction the spline repeats along are a knot too. `None` where no knot runs along the
    /// boundary, where `along` runs along the boundary, where the kept span has no tangent plane, and
    /// on any other surface.
    fn kept_side(&self, uv: [f64; 2], run: Vec3, along: Vec3) -> Option<OnSide> {
        /// The sine of the angle within which two tangents run along each other.
        const PARALLEL: f64 = 1e-4;
        let scx_surface::Surface::Nurbs(n) = &self.surface else { return None };
        let (_, su, sv) = self.derivs(uv[0], uv[1])?;
        let (run, along) = (run.normalized()?, along.normalized()?);
        let inwards = su.cross(sv).normalized()?.cross(run).dot(along);
        if inwards.abs() <= PARALLEL {
            return None;
        }
        // The parameter step along the caller's line, turned to run into the face.
        let into = parameter_step(su, sv, along)?.map(|x| x * inwards.signum());
        let [ru, rv] = parameter_step(su, sv, run)?;
        let mut at = OnSide { uv, side: [Approach::Above; 2] };
        let mut found = false;
        // The boundary runs along a knot of u where it does not move in u, and the same for v.
        for (k, axis, moves, step) in [(0, ParamAxis::U, ru * su.len(), into[0]), (1, ParamAxis::V, rv * sv.len(), into[1])] {
            if moves.abs() > PARALLEL {
                continue;
            }
            let Some(knot) = knot_at(n, axis, *uv.get(k)?, step) else { continue };
            *at.uv.get_mut(k)? = knot;
            if step < 0.0 {
                *at.side.get_mut(k)? = Approach::Below;
            }
            found = true;
        }
        let (su, sv) = found.then(|| self.tangents_on(at)).flatten()?;
        parameter_step(su, sv, along).map(|_| at)
    }

    /// The parameters of the surface's point nearest `p` (from `hint` where given), where that
    /// point lies within `tol` of `p`.
    pub(crate) fn project(&self, p: Vec3, hint: Option<[f64; 2]>, tol: f64) -> Option<[f64; 2]> {
        let q = scx_num::vector3d::Point3::new(p.x, p.y, p.z);
        let near = hint.map(|[u, v]| Point2::new(u, v));
        let uv = crate::scx::with_cx(|cx| {
            let mut budget = cx.budget();
            self.surface.invert(q, near, None, &mut budget, cx.stop).ok().map(|inv| inv.foot().at)
        })?;
        let uv = [uv.x, uv.y];
        self.point(uv).filter(|x| x.dist(p) <= tol).map(|_| uv)
    }

    /// Where the surface's parameters run.
    fn domain(&self) -> [(f64, f64); 2] {
        self.range
    }
}

/// Parameters of a surface, and in each direction which of the two pieces that meet there it is
/// read on.
#[derive(Clone, Copy, Debug)]
struct OnSide {
    uv: [f64; 2],
    side: [Approach; 2],
}

/// The parameter step `[du, dv]` that moves along the tangent `w`: `S_u du + S_v dv = w`. `None`
/// where the partials `su` and `sv` span no plane.
fn parameter_step(su: Vec3, sv: Vec3, w: Vec3) -> Option<[f64; 2]> {
    let (a, b, c) = (su.dot(su), su.dot(sv), sv.dot(sv));
    let det = a * c - b * b;
    let scale = a.max(c);
    (det > 1e-12 * scale * scale).then(|| {
        let (p, q) = (w.dot(su), w.dot(sv));
        [(c * p - b * q) / det, (a * q - b * p) / det]
    })
}

/// The knot of `axis` that `t` is at, to the rounding a projection leaves: an interior knot (of
/// several that close together, the last one the step `into` passes), or where the spline repeats
/// along `axis` the end of its range that a step `into` runs into the range from. `None` at no knot
/// and at an open end.
fn knot_at(n: &SplineSurface<3>, axis: ParamAxis, t: f64, into: f64) -> Option<f64> {
    /// How far from a knot `t` is still at it, relative to the range's width.
    const ROUNDING: f64 = 1e-9;
    /// And in units in the last place of the range's larger bound: where the range starts far
    /// from 0, its width says nothing of the rounding there.
    const ROUNDING_ULPS: f64 = 64.0;
    let (knots, p) = (n.knots(axis), n.degree(axis));
    let (lo, hi) = (*knots.get(p)?, *knots.get(knots.len().checked_sub(p + 1)?)?);
    let t = n.home(axis, t, Approach::Above).0;
    let slack = ROUNDING * (hi - lo).abs() + ROUNDING_ULPS * f64::EPSILON * lo.abs().max(hi.abs());
    let at = |k: f64| (t - k).abs() <= slack;
    if at(lo) || at(hi) {
        return n.period(axis).map(|_| if into < 0.0 { hi } else { lo });
    }
    let near = knots.iter().copied().filter(|k| at(*k));
    if into < 0.0 { near.min_by(f64::total_cmp) } else { near.max_by(f64::total_cmp) }
}

/// The edges of `body` picked by points on them, chained: each runs on from the last, and the
/// chain may close. Each is an edge of the body (its index) with whether the chain runs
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
    let ends = |e: usize| edge_ends(body, e);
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
        return Err(KernelError::Invalid(not_running_on(body, &chain, [start, end], &pool, &distinct, numbered)));
    }
    Ok((chain, picked))
}

/// The open loop edge `edge` of `body` (its index in the body's edge order) lies on
/// (the open-loop pick): when `edge` bounds one face (an edge
/// of a sheet's boundary, or of a hole in it), every edge that bounds one face and runs on from it,
/// vertex by vertex, round to it again, `edge` first and then in order round the loop. `None` when
/// `edge` bounds two faces or none, when the open edges at a vertex on the way branch (more than
/// two meet) or end (the loop does not close), and for a mesh body: the pick is then the edge
/// alone. Read from the body's topology alone (each edge's uses and end vertices).
pub fn open_loop_of_edge(body: &Body, edge: usize) -> Option<Vec<usize>> {
    if body.is_mesh() {
        return None;
    }
    let topology = body.topology();
    let open = |e: usize| topology.edge_uses(e).is_some_and(|uses| uses.count() == 1);
    if !open(edge) {
        return None;
    }
    // Each vertex's open edges: an edge closed on one vertex is listed there twice.
    let mut at: std::collections::BTreeMap<u32, Vec<usize>> = std::collections::BTreeMap::new();
    for e in (0..body.edge_count()).filter(|e| open(*e)) {
        for v in topology.edge_vertices(e)? {
            at.entry(v).or_default().push(e);
        }
    }
    let [start, mut v] = topology.edge_vertices(edge)?;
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
        if out.contains(&next) || out.len() >= body.edge_count() {
            return None;
        }
        out.push(next);
        let [p, q] = topology.edge_vertices(next)?;
        v = if p == v { q } else { p };
        prev = next;
    }
    Some(out)
}

/// The refusal of picked edges that do not run on from one another (#35276): which two picked
/// edges (numbered from 1 in the order picked) stop short of each other, how far apart their ends
/// are, and, when unpicked edges of the body join them across that gap, that picking those joins
/// them. A left-over edge that meets the run at one of its corners is named as a fork instead.
fn not_running_on(
    body: &Body,
    chain: &Chain,
    ends: [scx_brep::VertexId; 2],
    rest: &[usize],
    picked: &[usize],
    numbered: impl Fn(usize) -> usize,
) -> String {
    const PLAIN: &str = "the picked edges do not run on from one another";
    let meets = |e: usize, at: &dyn Fn(scx_brep::VertexId) -> bool| edge_ends(body, e).is_ok_and(|x| x.into_iter().any(at));
    // A left-over edge that starts at a corner the run already passes through is a fork, not a
    // gap: the nearest run end is then a whole edge away, and no edge between them is missing.
    let on_run = |v: scx_brep::VertexId| chain.iter().any(|(e, _)| meets(*e, &|x| x == v));
    if let Some(&fork) = rest.iter().find(|e| meets(**e, &on_run)) {
        return format!(
            "{PLAIN}: picked edge {} (numbered from 1 in the order picked) forks off at a corner where two of the others already meet",
            numbered(fork)
        );
    }
    let Some(gap) = chain_gap(body, ends, rest, picked) else { return PLAIN.into() };
    let run_end = if gap.end == 0 { chain.first() } else { chain.last() };
    let Some(&(near, _)) = run_end else { return PLAIN.into() };
    let (mut a, mut b) = (numbered(near), numbered(gap.edge));
    if a > b {
        std::mem::swap(&mut a, &mut b);
    }
    let mut text = format!("{PLAIN}: picked edges {a} and {b} (numbered from 1 in the order picked) end {} mm apart", mm(gap.distance));
    match gap.between {
        0 => {}
        1 => text.push_str("; the body's edge between them is not picked: pick it too to join them"),
        n => text.push_str(&format!("; the body's {n} edges between them are not picked: pick them too to join them")),
    }
    text
}

/// Where a pick of edges that do not run on from one another breaks ([`chain_gap`]).
struct ChainGap {
    /// Which of the run's two ends the gap is at: 0 its start, 1 its end.
    end: usize,
    /// The left-over picked edge whose vertex is nearest that end.
    edge: usize,
    /// How far apart the two vertices are, in mm.
    distance: f64,
    /// How many unpicked edges join the two vertices without leaving the gap (every vertex on the
    /// way within `distance` of one of them), at the fewest; 0 when none do.
    between: usize,
}

/// Where a pick of `body`'s edges stops running on (main's `solidcore_ops::pick::chain_gap`): of a
/// run of picked edges ending at vertices `ends` (its start and its end), and the picked edges
/// `rest` it does not reach, the run end and left-over edge whose vertices are nearest, and how many
/// edges not in `picked` join those two vertices inside the gap. `None` when `rest` is empty or a
/// vertex cannot be read.
fn chain_gap(body: &Body, ends: [scx_brep::VertexId; 2], rest: &[usize], picked: &[usize]) -> Option<ChainGap> {
    use std::collections::{HashMap, HashSet};
    let brep = body.scx().ok()?;
    let point = |v: scx_brep::VertexId| brep.vertex(v).map(|x| v3(x.point()));
    let mut best: Option<(usize, usize, scx_brep::VertexId, f64)> = None;
    for (end, &from) in ends.iter().enumerate() {
        for &edge in rest {
            for to in edge_ends(body, edge).ok()? {
                let d = point(from)?.dist(point(to)?);
                if best.is_none_or(|b| d < b.3) {
                    best = Some((end, edge, to, d));
                }
            }
        }
    }
    let (end, edge, to, distance) = best?;
    let from = *ends.get(end)?;
    let (a, b) = (point(from)?, point(to)?);
    let inside = |v: scx_brep::VertexId| point(v).is_some_and(|p| p.dist(a) <= distance || p.dist(b) <= distance);
    // Fewest edges first: a breadth-first walk from the run's end over unpicked edges, through
    // vertices inside the gap, to the left-over edge's vertex.
    let mut at_vertex: HashMap<scx_brep::VertexId, Vec<scx_brep::VertexId>> = HashMap::new();
    for e in (0..body.edge_count()).filter(|e| !picked.contains(e)) {
        let [p, q] = edge_ends(body, e).ok()?;
        if p != q {
            at_vertex.entry(p).or_default().push(q);
            at_vertex.entry(q).or_default().push(p);
        }
    }
    let mut seen = HashSet::from([from]);
    let mut front = vec![from];
    let mut steps = 0;
    while !front.is_empty() {
        if seen.contains(&to) {
            return Some(ChainGap { end, edge, distance, between: steps });
        }
        steps += 1;
        let mut next = Vec::new();
        for w in front.iter().filter_map(|v| at_vertex.get(v)).flatten() {
            if inside(*w) && seen.insert(*w) {
                next.push(*w);
            }
        }
        front = next;
    }
    Some(ChainGap { end, edge, distance, between: 0 })
}

/// A length in mm for a message: to the thousandth, or in two significant figures below that.
fn mm(v: f64) -> String {
    if v >= 0.001 { format!("{v:.3}") } else { format!("{v:.1e}") }
}

/// The edges of `body` a path, rail or boundary pick of edges `edges` (the body's edge indices,
/// which are the display's) stands for with its curve chain: the picked edges (each once, in
/// order), then every edge that continues one of them within `angle` radians at a shared vertex,
/// and so on, stopping at a branch (`scx_bodyq::curve_chain`). Unlike a blend's chain
/// ([`crate::tangent_chain_edges`]) the faces play no part.
pub fn curve_chain_of_edges(body: &Body, edges: &[usize], angle: f64) -> Result<Vec<usize>> {
    body.require_brep("an edge chain")?;
    let ids = body.ids().ok_or_else(|| KernelError::Failed("an edge chain: a mesh body has no edges".into()))?;
    let count = ids.edges.len();
    if edges.is_empty() || edges.len() > 10_000 || edges.iter().any(|&e| e >= count) {
        return Err(KernelError::Invalid("pick 1 to 10000 edges of the body".into()));
    }
    let picked = edges.iter().map(|&e| body.edge_id(e)).collect::<Result<Vec<_>>>()?;
    let brep = body.scx()?;
    let chain = crate::scx::with_cx(|cx| scx_bodyq::curve_chain(brep, &picked, angle, cx.stop))
        .map_err(|e| KernelError::Failed(format!("an edge chain: {e}")))?;
    chain.into_iter().map(|e| ids.edge_index(e).ok_or_else(|| KernelError::Failed("an edge chain: an edge the body has not".into()))).collect()
}

/// The faces of `body` a pick of faces `faces` (the body's face indices, which are the
/// display's) stands for with its tangent ring: the picked faces (each once, in order), then every
/// face joined to one of them across a smooth edge (its two faces meeting within `angle` radians
/// all along it), and so on (`scx_bodyq::tangent_face_chain_ordered`): a part's side
/// of flats and rounds tangent to each other, from any one of them.
pub fn tangent_face_chain_of_faces(body: &Body, faces: &[usize], angle: f64) -> Result<Vec<usize>> {
    body.require_brep("a face chain")?;
    let ids = body.ids().ok_or_else(|| KernelError::Failed("a face chain: a mesh body has no faces".into()))?;
    let count = ids.faces.len();
    if faces.is_empty() || faces.len() > 10_000 || faces.iter().any(|&f| f >= count) {
        return Err(KernelError::Invalid("pick 1 to 10000 faces of the body".into()));
    }
    let picked = faces.iter().map(|&f| body.face_id(f)).collect::<Result<Vec<_>>>()?;
    let brep = body.scx()?;
    let chain = crate::scx::with_cx(|cx| {
        let mut budget = cx.budget();
        scx_bodyq::tangent_face_chain_ordered(brep, &picked, angle, &mut budget, cx.stop)
    })
    .map_err(|e| KernelError::Failed(format!("a face chain: {e}")))?;
    chain.faces.into_iter().map(|f| ids.face_index(f).ok_or_else(|| KernelError::Failed("a face chain: a face the body has not".into()))).collect()
}

/// Whether a chain of `body`'s edges closes back on itself.
pub fn chain_closes(body: &Body, chain: &Chain) -> bool {
    closes(body, chain)
}

fn closes(body: &Body, chain: &Chain) -> bool {
    let end = |(e, forward): (usize, bool), head: bool| edge_ends(body, e).ok().map(|x| if forward == head { x[1] } else { x[0] });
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
    curves: Vec<(Curve, [f64; 2])>,
    samples: Vec<Sample>,
    closed: bool,
}

impl ChainLine {
    fn of(body: &Body, chain: &Chain) -> Result<ChainLine> {
        let mut curves = Vec::with_capacity(chain.len());
        for &(e, forward) in chain {
            let (c, [t0, t1]) = edge_curve(body, e)?;
            curves.push((c, if forward { [t0, t1] } else { [t1, t0] }));
        }
        Self::along(curves, closes(body, chain))
    }

    /// The chain of `curves`, each over its interval the way the chain runs, that closes.
    fn round(curves: Vec<(Curve, [f64; 2])>) -> Result<ChainLine> {
        Self::along(curves, true)
    }

    fn along(curves: Vec<(Curve, [f64; 2])>, closed: bool) -> Result<ChainLine> {
        /// Samples per edge used for the length table.
        const PER_EDGE: usize = 64;
        let mut samples: Vec<Sample> = Vec::with_capacity(curves.len() * (PER_EDGE + 1) + 1);
        let push = |samples: &mut Vec<Sample>, p: Vec3, edge: usize, t: f64| {
            let s = samples.last().map_or(0.0, |last| last.s + last.p.dist(p));
            samples.push(Sample { p, s, edge, t });
        };
        let fail = || KernelError::Failed("bridge: an edge has no point".into());
        for (i, (c, [a, z])) in curves.iter().enumerate() {
            for k in 0..=PER_EDGE {
                // The segment that starts at this point: along this edge, or the zero-length join
                // to the next edge.
                let t = a + (z - a) * k as f64 / PER_EDGE as f64;
                push(&mut samples, curve_point(c, t).ok_or_else(fail)?, i, t);
            }
        }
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
        self.curves.get(edge).and_then(|(c, _)| curve_point(c, t)).ok_or_else(|| KernelError::Failed("bridge: sample".into()))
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
        let at = |t: f64| curve_point(curve, t).is_some_and(|q| q.dist(p) <= tol);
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
            let d = |t: f64| curve_point(c, t).map_or(f64::INFINITY, |q| q.dist(p));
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
            .and_then(|(c, _)| curve_derivs(c, station.t))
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
        let off = |t: f64| curve_point(curve, t).map_or(f64::INFINITY, |q| q.dist(station.p));
        let t = ends.iter().copied().min_by(|a, b| off(*a).total_cmp(&off(*b)))?;
        Some(Station { p: station.p, edge, t })
    }
}

/// Whether the boundary of face `face` runs along its edge `edge` (`Some(true)`) or against it.
/// `None` unless the face uses the edge just once: a seam has the face on both sides.
pub(crate) fn boundary_runs_along(body: &Body, face: usize, edge: usize) -> Option<bool> {
    let f = body.scx().ok()?.face(body.face_id(face).ok()?)?;
    let id = body.edge_id(edge).ok()?;
    let mut uses = f.uses().filter(|u| u.edge().id() == id);
    let first = uses.next()?;
    uses.next().is_none().then_some(first.sense() == scx_num::frame::Sense::Forward)
}

/// How a side of a bridge leaves its chain at each station.
#[derive(Clone, Copy, Debug)]
enum Leave<'a> {
    /// Along the direction, projected into the tangent plane.
    Along(Vec3),
    /// Square to the chain in the tangent plane, on the side the direction points to: the face
    /// carried on past its edge.
    Across(Vec3),
    /// Along each station's own direction, projected as [`Leave::Along`]'s.
    Each(&'a [Vec3]),
    /// Square to the chain in the tangent plane: out of the face past its boundary (`true`) or back over
    /// it, the same all along the chain whichever way it bends. Only where every edge's run is known.
    Past(bool),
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
    frames_on(body, &vec![face; chain.len()], &free_runs(body, face, chain), &stations, &line, Leave::Along(leave))
}

/// The points of `count` stations along `chain`, as [`frames`] places them: the same walk and the
/// same arc lengths, with no face read.
pub(crate) fn station_points(body: &Body, chain: &Chain, count: usize) -> Result<Vec<Vec3>> {
    if !(2..=4097).contains(&count) {
        return Err(KernelError::Invalid("a bridge needs 2 to 4097 stations".into()));
    }
    let line = ChainLine::of(body, chain)?;
    Ok(line.stations(count, 0.0, false)?.into_iter().map(|s| s.p).collect())
}

/// For each edge of `chain`, how the boundary of face `face` runs along it
/// ([`boundary_runs_along`]) where only this face uses it, so a knot there is read on the side the
/// face keeps; `None` along an edge it shares.
fn free_runs(body: &Body, face: usize, chain: &Chain) -> Vec<Option<bool>> {
    let free = |e: usize| body.scx().ok().zip(body.edge_id(e).ok()).and_then(|(brep, id)| brep.edge(id)).is_some_and(|x| x.fins().len() == 1);
    chain.iter().map(|&(e, _)| boundary_runs_along(body, face, e).filter(|_| free(e))).collect()
}

/// The frames at `stations` (on `line`), each read on the support face of its own edge (`faces`,
/// faces of `body`, one per chain edge), at a knot on the side that edge's `runs` tells
/// ([`boundary_runs_along`]): a chain may run along the boundaries of several faces, a tube's rim
/// along the halves of its wall.
/// A station on the vertex where two of those faces meet sits at a corner of one face's
/// parameters, where the shape may not be readable along the leave direction; it is then read on
/// the other face, which holds the same point.
fn frames_on(body: &Body, faces: &[usize], runs: &[Option<bool>], stations: &[Station], line: &ChainLine, leave: Leave<'_>) -> Result<Vec<Frame>> {
    let unit = |direction: Vec3| {
        direction.normalized().filter(|l| l.is_finite()).ok_or_else(|| KernelError::Invalid("the leave direction must be a finite vector".into()))
    };
    let directions = match leave {
        Leave::Along(direction) | Leave::Across(direction) => vec![unit(direction)?; stations.len()],
        Leave::Each(directions) if directions.len() == stations.len() => directions.iter().copied().map(unit).collect::<Result<_>>()?,
        Leave::Each(_) => return Err(KernelError::Failed("bridge: a station has no leave direction".into())),
        Leave::Past(_) => vec![Vec3::ZERO; stations.len()],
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
    'stations: for (station, &direction) in stations.iter().zip(&directions) {
        let Station { p, edge, .. } = station;
        let tangent = match leave {
            Leave::Along(_) | Leave::Each(_) | Leave::Past(_) => None,
            Leave::Across(_) => Some(line.tangent(station)?),
        };
        let along = |n: Vec3| -> Result<Vec3> {
            let towards = projected(direction, n)?;
            let Some(t) = tangent else { return Ok(towards) };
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
                    supports.push((face, Support::of(body, face, length)?, Walk::new(length)));
                    supports.len() - 1
                }
            };
            let Some((_, support, walk)) = supports.get_mut(k) else { continue };
            let run = runs.get(e).copied().flatten().and_then(|forward| {
                let tangent = line.tangent(&line.on_edge(station, e)?).ok()?;
                Some(if forward { tangent } else { -tangent })
            });
            // The face lies on the left of its boundary, seen from the surface's normal.
            let past = |n: Vec3| -> Result<Vec3> {
                let out = run.and_then(|run| past_boundary(run, n));
                let out = out.ok_or_else(|| KernelError::Invalid("the chain has no side beyond the support surface there".to_string()))?;
                Ok(if matches!(leave, Leave::Past(false)) { -out } else { out })
            };
            let away: &dyn Fn(Vec3) -> Result<Vec3> = if matches!(leave, Leave::Past(_)) { &past } else { &along };
            match support.station(*p, away, run, walk, true) {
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

/// The unit direction out of a face past its boundary: the face lies on the left of the boundary's
/// run, seen from its `normal`. None where the two are parallel. scx's `edge_inward` reads it at an
/// edge's middle only, and refuses a seam.
fn past_boundary(run: Vec3, normal: Vec3) -> Option<Vec3> {
    run.cross(normal).normalized()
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
    let support = Support::of(body, face, length)?;
    let outward = if support.forward { 1.0 } else { -1.0 };
    let mut walk = Walk::new(length);
    let mut out = Vec::with_capacity(stations.len());
    for (p, tangent) in stations {
        if !p.is_finite() || !tangent.is_finite() {
            return Err(KernelError::Invalid("a boundary station must be finite".into()));
        }
        let away = |n: Vec3| -> Result<Vec3> {
            past_boundary(*tangent, n * outward).ok_or_else(|| KernelError::Invalid("the boundary runs along the face's normal".to_string()))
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
/// `b`'s (each a body, its face and a chain of that face's edges). Two rims start wherever their
/// edges do, so neither start decides anything here: `b`'s stations run from its own, `a`'s from
/// where they pair best with them, the same way round ([`pair_with`]) (at `a`'s own start where
/// that pairs as closely), and each frame leaves towards its partner, projected into its face's
/// tangent plane. `None` where that says nothing: either chain is open, or a frame's partner
/// stands square to its face (within [`SQUARE`]), or beside the face, so no direction in the
/// tangent plane leads there.
pub fn frames_round(a: (&Body, usize, &Chain), b: (&Body, usize, &Chain), count: usize) -> Result<Option<[Vec<Frame>; 2]>> {
    if !(2..=4097).contains(&count) {
        return Err(KernelError::Invalid("a bridge needs 2 to 4097 stations".into()));
    }
    if !(chain_closes(a.0, a.2) && chain_closes(b.0, b.2)) {
        return Ok(None);
    }
    let (line_a, line_b) = (ChainLine::of(a.0, a.2)?, ChainLine::of(b.0, b.2)?);
    let stations_b = line_b.stations(count, 0.0, false)?;
    let cost = |stations: &[Station]| -> f64 { stations.iter().zip(&stations_b).map(|(p, q)| p.p.dist(q.p)).sum() };
    let mut stations_a = pair_with(&stations_b, &line_a, None)?;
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
    let read =
        |(body, face, chain): (&Body, usize, &Chain), line: &ChainLine, stations: &[Station], partners: &[Station]| -> Result<Option<Vec<Frame>>> {
            let towards: Vec<Vec3> = stations.iter().zip(partners).map(|(p, q)| q.p - p.p).collect();
            let frames = match frames_on(body, &vec![face; chain.len()], &free_runs(body, face, chain), stations, line, Leave::Each(&towards)) {
                Err(e) if crate::surface_extend::halts(&e) || matches!(e, KernelError::Stopped(_)) => return Err(e),
                Err(_) => return Ok(None),
                Ok(frames) => frames,
            };
            let square = towards.iter().zip(&frames).any(|(&t, f)| crate::axis_geom::is_square_to(t, f.leave, SQUARE * t.len()));
            Ok((!square).then_some(frames))
        };
    let Some(from_a) = read(a, &line_a, &stations_a, &stations_b)? else { return Ok(None) };
    Ok(read(b, &line_b, &stations_b, &stations_a)?.map(|from_b| [from_a, from_b]))
}

/// A support surface read at stations: the surface, where its parameters run (a periodic
/// direction without bound), whether its face is used along its natural normal, and how close a
/// station must lie to it.
struct Support {
    surf: SurfaceEval,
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
    fn of(body: &Body, face: usize, length: f64) -> Result<Support> {
        let f = body.scx()?.face(body.face_id(face)?).ok_or_else(|| KernelError::Invalid("no such face".into()))?;
        let surf = SurfaceEval::new(f.surface());
        let range = surf.domain();
        // The face is used along its natural normal (S_u x S_v) where that points out of the
        // body: its front side is outside. A sheet's two sides are one shell.
        let forward = f.shell(scx_brep::FaceSide::Front).region().is_outside() || f.record().sides[0] == f.record().sides[1];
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
        let kept = run.and_then(|run| surf.kept_side([u, v], run, w)).and_then(|at| {
            let (su, sv) = surf.tangents_on(at)?;
            let n = normal(su, sv).ok()?;
            Some((at, (su, sv, n, leave(n).ok()?)))
        });
        let (su, sv, n, w) = kept.map_or((su, sv, n, w), |(_, own)| own);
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
        let line = match kept {
            Some((at, _)) => surf.line_on(at, [du, dv]),
            None if matches!(surf.surface, scx_surface::Surface::Nurbs(_)) => surf.line_derivatives([u, v], [du, dv]),
            None => None,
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
    bridge_round(a, b, orders, crown, false)
}

/// [`bridge`], `closed` between two closed chains: each side's last station is its first
/// again, and the face runs on across that seam without a crease.
fn bridge_round(a: &[Frame], b: &[Frame], orders: [Continuity; 2], crown: [f64; 2], closed: bool) -> Result<Body> {
    let (Some(&crown_a), Some(&crown_b)) = (crown.first(), crown.get(1)) else { return Err(KernelError::Failed("bridge: crown".into())) };
    if a.len() != b.len() || a.len() < 2 || a.len() > 4097 {
        return Err(KernelError::Invalid("a bridge needs 2 to 4097 stations, the same on both sides".into()));
    }
    for c in [crown_a, crown_b] {
        if !c.is_finite() || !(-0.9..=3.0).contains(&c) {
            return Err(KernelError::Invalid("a bridge's crown must be between -0.9 and 3".into()));
        }
    }
    for g in orders {
        g.built_by(Construction::Bridge)?;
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
    let params: Vec<f64> = (0..stations).map(|i| i as f64 / (stations - 1) as f64).collect();
    let degree = if closed { 3 } else { 3.min(stations - 1) };
    let mut knots_u: Option<Vec<f64>> = None;
    // Control points along: one per station on an open fit, the closed one's `degree` more
    // than its distinct stations.
    let along = if closed { stations - 1 + degree } else { stations };
    let mut ctrl = vec![Vec3::ZERO; (n + 1) * along];
    for (j, layer) in layers.iter().enumerate() {
        let points: Vec<[f64; 3]> = layer.iter().map(|p| [p.x, p.y, p.z]).collect();
        let curve = if closed {
            CurveN::<3>::interpolate_closed(&params, points.get(..stations - 1).unwrap_or_default(), degree)
        } else {
            CurveN::<3>::interpolate(&params, &points, degree)
        };
        let curve = curve.map_err(|e| KernelError::Failed(format!("bridge: {e}")))?;
        if knots_u.is_none() {
            knots_u = Some(curve.knots.clone());
        }
        for (i, c) in curve.ctrl.iter().enumerate() {
            if let Some(slot) = ctrl.get_mut(j * along + i) {
                *slot = Vec3::new(c[0], c[1], c[2]);
            }
        }
    }
    let knots_u = knots_u.ok_or_else(|| KernelError::Failed("bridge: knots".into()))?;
    let mut knots_v = vec![0.0; n + 1];
    knots_v.extend(std::iter::repeat_n(1.0, n + 1));
    let points: Vec<HPoint> = ctrl.iter().map(|p| HPoint::weighted(*p, 1.0)).collect();
    let nurbs = NurbsSurface::from_homogeneous([degree, n], [knots_u, knots_v], points).map_err(|e| KernelError::Failed(format!("bridge: {e}")))?;
    crate::surfaces::tensor_sheet(&nurbs)
}

/// The one face of a bridge body: its surface and its parameter box.
pub(crate) fn the_face(body: &Body) -> Result<(SurfaceEval, [[f64; 2]; 2])> {
    SurfaceEval::of(body, 0)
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

/// The largest sampled distance from the bridge boundary to the chain it was built on.
/// The first boundary runs at `v0`, the second at `v1`. Excursions between stations can be missed.
fn boundary_gap(made: &Body, line: &ChainLine, at_end: bool) -> Result<f64> {
    let (surf, [[u0, u1], [v0, v1]]) = the_face(made)?;
    let v = if at_end { v1 } else { v0 };
    let mut worst: f64 = 0.0;
    for i in 0..=256 {
        let q =
            surf.point([u0 + (u1 - u0) * i as f64 / 256.0, v]).ok_or_else(|| KernelError::Failed("bridge: the surface has no point there".into()))?;
        let distance =
            line.nearest_with_distance(q).1.ok_or_else(|| KernelError::Failed("bridge: no curve point for a boundary gap sample".into()))?;
        worst = worst.max(distance);
    }
    Ok(worst)
}

/// Which face of `body` the blend continues from along each edge of a chain (one per edge, in
/// chain order, by its index in the body): of the faces each edge bounds, the one whose
/// tangent plane holds as much of `leave` as possible there. A chain may run along several faces
/// (a tube's rim along the halves of its wall). The only face of an edge is taken wherever `leave`
/// points, unless the blend is to leave `along` it. `leave` is `None` where the two chains stand round
/// one middle. `None` where `leave` lies in no face beside an edge.
fn support_faces(body: &Body, chain: &Chain, leave: Option<Vec3>, along: bool, size: f64) -> Result<Option<Vec<usize>>> {
    let mut out = Vec::with_capacity(chain.len());
    for &(e, _) in chain {
        if let Some(face) = only_face_beside(body, e)?.filter(|_| !along) {
            out.push(face);
            continue;
        }
        let Some(leave) = leave else { return Ok(None) };
        let (c, [t0, t1]) = edge_curve(body, e)?;
        let mid = curve_point(&c, 0.5 * (t0 + t1)).ok_or_else(|| KernelError::Failed("bridge: an edge has no point".into()))?;
        let mut best: Option<(f64, usize)> = None;
        for face in edge_faces(body, e)? {
            let Ok((surf, _)) = SurfaceEval::of(body, face) else { continue };
            let Some(uv) = surf.project(mid, None, size * 1e-6 + 1e-9) else { continue };
            let Some(n) = surf.derivs(uv[0], uv[1]).and_then(|(_, su, sv)| su.cross(sv).normalized()) else { continue };
            let score = (leave - n * leave.dot(n)).len();
            if best.is_none_or(|(b, _)| score > b) {
                best = Some((score, face));
            }
        }
        let (score, face) = best.ok_or_else(|| KernelError::Invalid("no face of the body holds a picked edge".into()))?;
        if score < 0.2 {
            return Ok(None);
        }
        out.push(face);
    }
    Ok(Some(out))
}

/// The face on the one side of edge `e` that has a face, `None` where the edge has none or more than one.
fn only_face_beside(body: &Body, e: usize) -> Result<Option<usize>> {
    match edge_faces(body, e)?.as_slice() {
        &[face] if boundary_runs_along(body, face, e).is_some() => Ok(Some(face)),
        _ => Ok(None),
    }
}

/// Where the second chain's stations start, and which way they run, so that they pair with the
/// first chain's `a` station by station. An open chain runs from the end `seam` (a point on it)
/// is nearer, or else the way that puts its ends nearer their partners. A closed chain runs round
/// the same way as the first (by their area vectors, along the way from one to the other where that
/// is longer than they are wide; the nearer pairing when they stand almost at right angles), from `seam` when given, or else from the start that puts each station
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
        let backwards = match seam {
            Some(p) => line.start_at_seam(p).1,
            None => cost(0.0, true)? < cost(0.0, false)?,
        };
        return line.stations(count, 0.0, backwards);
    }
    let total = line.length();
    let spacing = total / (count.max(2) - 1) as f64;
    let coarse: Vec<f64> = (0..4 * (count.max(2) - 1)).map(|k| k as f64 * spacing / 4.0).collect();
    // The way round: the same sense as the first loop, unless the two loops stand almost at right
    // angles (then the area vectors cannot say, and the nearer pairing does, with its start).
    let ring = |pts: &[Station]| crate::plane_fit::loop_area(&pts.iter().take(pts.len().saturating_sub(1)).map(|s| s.p).collect::<Vec<_>>());
    let (area_a, area_b) = (ring(a), ring(&line.stations(count, 0.0, false)?));
    let agree = area_a.dot(area_b);
    // Two loops further apart than they are wide are the ends of a tube, which leaves the one and
    // reaches the other the same way round, however far it bends between them.
    let spread = |pts: &[Station], mid: Vec3| pts.iter().map(|s| s.p.dist(mid)).fold(0.0, f64::max);
    let mean = |pts: &[Station]| pts.iter().fold(Vec3::ZERO, |m, s| m + s.p) * (1.0 / pts.len().max(1) as f64);
    let there = line.stations(count, 0.0, false)?;
    let (mid_a, mid_b) = (mean(a), mean(&there));
    let way = mid_b - mid_a;
    let through = |area: Vec3| area.dot(way) / (area.len() * way.len()).max(1e-300);
    let (out, back) = (through(area_a), through(area_b));
    let (backwards, nearest_start) = if way.len() > spread(a, mid_a) + spread(&there, mid_b) && out.abs().min(back.abs()) > 0.1 {
        (out * back < 0.0, None)
    } else if agree.abs() > 0.2 * area_a.len() * area_b.len() {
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
            return Ok(stations);
        }
    }
    line.stations(count, start, backwards)
}

/// The most stations a blend between two chains is fitted through ([`blend_between`]).
const MOST_STATIONS: usize = 401;

/// A blend surface between two picked edge chains of two bodies: the surfaces the blend leaves
/// and arrives at are the faces the chains bound (along each edge, the best-facing one), and each
/// side repeats that surface up to its requested continuity. Each side leaves its face square to
/// the chain, all along on the one side that leads towards the other chain, so the blend carries the face on
/// past its edge and its ends meet faces that run square to the chains without a corner. Two closed chains blend
/// station to station from their seams — `seam` (a point on each chain) when given, otherwise the
/// pairing that keeps the blend from twisting; a closed chain does not blend to an open one.
/// `align` sets the direction each side leaves in instead (points in world space, projected into
/// the face); `crown` how full each side is; `stitch` sews the blend to its two bodies where their
/// boundaries meet. The reply's `gap`, if any, is the largest sampled distance from the blend
/// boundaries to the input chains. A blend to be stitched takes more stations than `samples` where
/// its boundaries lie further from the chains than the stitch joins.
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
    if !(5..=MOST_STATIONS).contains(&samples) {
        return Err(KernelError::Invalid("a blend needs 5 to 401 stations".into()));
    }
    if align.iter().chain(&seam).flatten().any(|p| !p.is_finite()) {
        return Err(KernelError::Invalid("`align` and `seam` points must be finite".into()));
    }
    let chain_a = chain(a, picks_a)?;
    let chain_b = chain(b, picks_b)?;
    let (line_a, line_b) = (ChainLine::of(a, &chain_a)?, ChainLine::of(b, &chain_b)?);
    if line_a.closed != line_b.closed {
        return Err(KernelError::Invalid("a closed chain blends only to a closed chain, and an open one only to an open one".into()));
    }
    let (mid_a, mid_b) = (line_a.middle()?, line_b.middle()?);
    let (leave_a, leave_b) = match align {
        Some([p, q]) => {
            let to = |p: Vec3, mid: Vec3| {
                (p - mid).normalized().ok_or_else(|| KernelError::Invalid("`align` must not sit on the boundary".into())).map(Some)
            };
            (to(p, mid_a)?, to(q, mid_b)?)
        }
        None => ((mid_b - mid_a).normalized(), (mid_a - mid_b).normalized()),
    };
    let none = || {
        KernelError::Invalid("the direction towards the other boundary lies in no face at the picked edges: give `align` points to leave by".into())
    };
    let faces_a = support_faces(a, &chain_a, leave_a, align.is_some(), a.size())?.ok_or_else(none)?;
    let faces_b = support_faces(b, &chain_b, leave_b, align.is_some(), b.size())?.ok_or_else(none)?;
    let (start_a, backwards_a) = seam.map_or((0.0, false), |[p, _]| line_a.start_at_seam(p));
    // At a knot along a boundary each side is read on the span its own face kept.
    let runs = |body: &Body, faces: &[usize], chain: &Chain| -> Vec<Option<bool>> {
        chain.iter().zip(faces).map(|(&(e, _), &face)| boundary_runs_along(body, face, e)).collect()
    };
    let (runs_a, runs_b) = (runs(a, &faces_a, &chain_a), runs(b, &faces_b, &chain_b));
    // One side of a chain leaves it, towards the stations it is joined to.
    let leaving =
        |(body, faces, runs, line): (&Body, &[usize], &[Option<bool>], &ChainLine), direction: Option<Vec3>, from: &[Station], to: &[Station]| {
            match direction {
                Some(direction) if align.is_some() => frames_on(body, faces, runs, from, line, Leave::Along(direction)),
                _ if runs.iter().all(Option::is_some) => {
                    // The side is chosen once for the whole chain. One direction from middle to middle
                    // points into the face on part of a rim that bends round, and the blend folded there.
                    let past = frames_on(body, faces, runs, from, line, Leave::Past(true))?;
                    let towards: f64 = past.iter().zip(to).map(|(f, q)| f.leave.dot(q.p - f.p)).sum();
                    if towards < 0.0 { frames_on(body, faces, runs, from, line, Leave::Past(false)) } else { Ok(past) }
                }
                // Along a seam the face lies on both sides: each station has only the direction to go by.
                Some(direction) => frames_on(body, faces, runs, from, line, Leave::Across(direction)),
                None => Err(KernelError::Invalid("the two boundaries stand round one point: give `align` points to leave by".into())),
            }
        };
    let through = |samples: usize| -> Result<(Body, f64)> {
        let stations_a = line_a.stations(samples, start_a, backwards_a)?;
        let stations_b = pair_with(&stations_a, &line_b, seam.map(|[_, q]| q))?;
        let frames_a = leaving((a, &faces_a, &runs_a, &line_a), leave_a, &stations_a, &stations_b)?;
        let frames_b = leaving((b, &faces_b, &runs_b, &line_b), leave_b, &stations_b, &stations_a)?;
        let made = bridge_round(&frames_a, &frames_b, orders, crown, line_a.closed)?;
        let gap = boundary_gap(&made, &line_a, false)?.max(boundary_gap(&made, &line_b, true)?);
        Ok((made, gap))
    };
    let (mut made, mut gap) = through(samples)?;
    if stitch {
        // The stitch joins edges within the bodies' resolution. A cubic through stations a step h
        // apart leaves a rim of radius R by up to R h^4 / 384, so twice the stations bring it 16
        // times nearer; where they don't bring it nearer the gap is no fit's, and stays open.
        let near = a.tolerance().min(b.tolerance()) / 2.0;
        let mut stations = samples;
        while gap > near && stations < MOST_STATIONS {
            stations = (2 * stations - 1).min(MOST_STATIONS);
            let finer = through(stations)?;
            if finer.1 > gap / 2.0 {
                break;
            }
            (made, gap) = finer;
        }
    }
    // The blend's face is new to the operation over `[a, b]`.
    let blend = crate::surfaces::all_new(made, &[a, b])?;
    if !stitch {
        return Ok((blend, gap));
    }
    // A boundary that runs past a corner of the edges stays off them however many stations it has:
    // it is sewn within the distance measured. Any other is within what the bodies resolve.
    let parts = [a, b, &blend];
    let sewn = if gap > a.tolerance().min(b.tolerance()) {
        crate::surfaces::stitch_at_requested_tolerance(&parts, gap * 1.05 + 1e-9)
    } else {
        crate::surfaces::stitch(&parts, gap)
    };
    // Bodies given out unsewn as one open body would lose the solids they were. Sewn, the blend has no
    // free edge left but its two ends, and neither has a sheet along its picked edges.
    let free_off = |body: &Body, chain: &Chain| -> Result<usize> {
        Ok(body.view()?.open_edges().iter().filter(|e| !chain.iter().any(|(c, _)| c == *e)).count())
    };
    let left = free_off(a, &chain_a)? + free_off(b, &chain_b)? + if line_a.closed { 0 } else { 2 };
    let why = match sewn {
        Ok(out) if out.open_edge_count()? <= left => return Ok((out, gap)),
        Err(e @ KernelError::Stopped(_)) => return Err(e),
        Ok(_) => String::new(),
        Err(e) => format!(" ({e})"),
    };
    Err(KernelError::Invalid(format!(
        "the blend can't be stitched to both bodies: its boundary lies up to {gap:.4} mm from the picked edges{why}. Turn Stitch off to keep it as a \
         surface of its own"
    )))
}

#[path = "closed_loft.rs"]
pub(crate) mod closed_loft;

#[cfg(test)]
#[path = "bridge_tests.rs"]
mod tests;
