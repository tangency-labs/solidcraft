//! The envelope of a tumbled polyhedron put together as one closed shell ([`shell`]): every
//! curve its faces can meet along, cut where another meets it, each stretch kept with the two
//! faces it joins, and each face's stretches chained into its loops.

use std::collections::BTreeMap;

use super::super::{add, cross, dot, mul, norm, sub, unit, Refusal, V};
use super::crease::{Fold, Hold, Seed};
use super::fits::{fit_together, part, velocity, Fit};
use super::{wrapped, Ctx, Piece, PieceEdge, PieceFace, PieceUse};
use crate::eval::geometry::{Curve, Curve2, Surface};

/// The samples of each corner's `g` over the motion, for its events.
const GRID: usize = 2048;
/// Below this fraction of the largest `|g|`, a corner that does not cross its face's
/// characteristic counts as touching it: refused, as a doubt.
const TOUCHING: f64 = 1e-6;
/// Two events of one face closer than this (in `t`) count as at once: refused.
const AT_ONCE: f64 = 1e-6;
/// Bisection steps of an event.
const BISECT: usize = 80;
/// Samples inside a slab its sides and its characteristic's bend are looked at.
const CHECKS: usize = 16;
/// Two places of one vertex on a sheet nearer than this, as a fraction of its parameters, are
/// one.
const PLACE: f64 = 1e-6;
/// Samples of an edge's two crossings between events, for where they pass each other.
const PINCHES: usize = 64;
/// Samples of the motion a point is looked for inside the solid at.
const DEPTHS: usize = 512;
/// The samples refined.
const REFINED: usize = 8;
/// Golden-section steps.
const GOLDEN: usize = 40;

/// A face of the shell, before its loops are known.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Sheet {
    /// A face of the polyhedron where the motion starts (0) or ends (1).
    Cap(usize, usize),
    /// The wall of an edge.
    Wall(usize),
    /// The characteristic of a face over one of its slabs.
    Line(usize, usize),
}

/// A stretch of a curve two sheets meet along.
struct Stretch {
    curve: Curve,
    interval: [f64; 2],
    vertices: [usize; 2],
    on: [(Sheet, Curve2); 2],
}

/// An edge of the polyhedron: its corners, the lower first, and the two faces along it, each
/// with the edge's place in its loop.
#[derive(Clone, Copy, Debug)]
pub(super) struct Rim {
    pub(super) corners: [usize; 2],
    pub(super) faces: [(usize, usize); 2],
}

/// Which way a face's characteristic bends in a slab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Bend {
    /// No characteristic crosses the face.
    None,
    /// Points held still touch the face from outside: it is part of the envelope.
    Out,
    /// Points held still touch the face from inside: it is swept over.
    In,
}

/// A face over a stretch of the motion its corners stay on their sides in.
struct Slab {
    range: [f64; 2],
    /// Which corners are in front.
    front: Vec<bool>,
    bend: Bend,
}

/// A face and what its characteristic does.
pub(super) struct Track<'a> {
    ctx: &'a Ctx<'a>,
    f: usize,
    ids: &'a [usize],
    corners: Vec<V>,
    n: V,
    /// Its corners' events: the time and the corner.
    events: Vec<(f64, usize)>,
    slabs: Vec<Slab>,
    /// Two corners that span the face with the first, a unit direction in it, its centre and a
    /// reach past its farthest corner: how its characteristic's line is measured.
    span: [usize; 2],
    e1: V,
    centre: V,
    pub(super) reach: f64,
}

impl Track<'_> {
    fn corner(&self, k: usize) -> V {
        self.corners
            .iter()
            .cycle()
            .nth(k)
            .copied()
            .unwrap_or([0.0; 3])
    }
    fn g(&self, k: usize, t: f64) -> f64 {
        self.ctx.g(self.corner(k), self.n, t)
    }
    /// The slab `t` is in.
    fn slab(&self, t: f64) -> Option<&Slab> {
        self.slabs
            .iter()
            .find(|s| t >= s.range[0] && t <= s.range[1])
    }
    /// Whether corner `k` is in front at `t`, inside a slab.
    fn front(&self, k: usize, t: f64) -> bool {
        let m = self.corners.len().max(1);
        self.slab(t)
            .and_then(|s| s.front.get(wrapped(k, m)).copied())
            .unwrap_or(false)
    }
    /// The fraction along edge `k` (from corner `k`) where the characteristic crosses it, held
    /// to the edge: at an event the crossing is at a corner.
    fn sigma(&self, k: usize, t: f64) -> f64 {
        let (gi, gj) = (self.g(k, t), self.g(k + 1, t));
        gi / (gi - gj)
    }
    fn on_edge(&self, k: usize, s: f64) -> V {
        let a = self.corner(k);
        add(a, mul(sub(self.corner(k + 1), a), s))
    }
    /// The corner whose event is at `t`, if one is.
    fn event(&self, t: f64) -> Option<usize> {
        self.events
            .iter()
            .find(|(e, _)| *e == t)
            .map(|(_, corner)| *corner)
    }
    /// The fraction along edge `k` where the characteristic crosses it at a slab's end `t`:
    /// exactly a corner's where that corner's event is there.
    fn sigma_at_end(&self, k: usize, t: f64) -> f64 {
        let m = self.corners.len();
        match self.event(t) {
            Some(c) if c == wrapped(k, m) => 0.0,
            Some(c) if c == wrapped(k + 1, m) => 1.0,
            _ => self.sigma(k, t),
        }
    }
    /// The edges the characteristic crosses in a slab.
    fn crossed(slab: &Slab) -> Vec<usize> {
        let m = slab.front.len();
        (0..m)
            .filter(|&k| slab.front.get(k) != slab.front.get(wrapped(k + 1, m)))
            .collect()
    }
    /// The characteristic's line at `t`: its point nearest the face's centre and its unit
    /// direction, from `g` at three corners spanning the face.
    fn line(&self, t: f64) -> Option<(V, V)> {
        let (o, d, _) = self.line_with_slope(t)?;
        Some((o, d))
    }
    /// [`Track::line`], and how fast `g` changes across it.
    pub(super) fn line_with_slope(&self, t: f64) -> Option<(V, V, f64)> {
        let c0 = self.corner(0);
        let [i1, i2] = self.span;
        let (g0, ga, gb) = (self.g(0, t), self.g(i1, t), self.g(i2, t));
        let (pa, pb) = (sub(self.corner(i1), c0), sub(self.corner(i2), c0));
        let (e1, e2) = (self.e1, cross(self.n, self.e1));
        let (a11, a12, a21, a22) = (dot(pa, e1), dot(pa, e2), dot(pb, e1), dot(pb, e2));
        let det = a11 * a22 - a12 * a21;
        let (r1, r2) = (ga - g0, gb - g0);
        let grad = add(
            mul(e1, (r1 * a22 - a12 * r2) / det),
            mul(e2, (a11 * r2 - a21 * r1) / det),
        );
        let gc = g0 + dot(grad, sub(self.centre, c0));
        let l2 = dot(grad, grad);
        if l2 <= 0.0 || !l2.is_finite() {
            return None;
        }
        let o = sub(self.centre, mul(grad, gc / l2));
        Some((o, unit(cross(self.n, grad))?, norm(grad)))
    }
    /// A body point's place along the line at `t`, as the characteristic's sheet's `u`.
    fn along(&self, p: V, t: f64) -> Option<f64> {
        let (o, d) = self.line(t)?;
        Some((dot(sub(p, o), d) / self.reach + 1.0) / 2.0)
    }
}

/// A straight pcurve from `a` to `b` over `t`.
fn segment(t: [f64; 2], a: [f64; 2], b: [f64; 2]) -> Curve2 {
    Curve2::Spline {
        knots: vec![t[0], t[0], t[1], t[1]],
        points: vec![a, b],
    }
}

/// The deepest a point held still gets inside the solid over the whole motion (negative: it
/// stays that far outside its nearest plane), looked for by samples: it chooses what is kept,
/// and proves nothing.
pub(super) fn depth(ctx: &Ctx<'_>, x: V) -> f64 {
    let at = |t: f64| ctx.depth_at(x, t);
    #[allow(clippy::cast_precision_loss)]
    let step = 1.0 / DEPTHS as f64;
    #[allow(clippy::cast_precision_loss)]
    let mut samples: Vec<(f64, f64)> = (0..=DEPTHS)
        .map(|k| {
            let t = k as f64 * step;
            (at(t), t)
        })
        .collect();
    samples.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut best = samples.first().map_or(f64::NEG_INFINITY, |s| s.0);
    for &(_, t) in samples.iter().take(REFINED) {
        let (mut lo, mut hi) = ((t - step).max(0.0), (t + step).min(1.0));
        for _ in 0..GOLDEN {
            let (a, b) = (lo + 0.382 * (hi - lo), lo + 0.618 * (hi - lo));
            if at(a) < at(b) {
                lo = a;
            } else {
                hi = b;
            }
        }
        best = best.max(at(0.5 * (lo + hi)));
    }
    best
}

/// The vertices so far, one for each place.
struct Vertices {
    points: Vec<V>,
    near: f64,
}

impl Vertices {
    /// The vertex at `p`, a new one where there is none. Two places this near each other that
    /// are not one leave a loop that does not close, and the shell is refused.
    fn at(&mut self, p: V) -> usize {
        if let Some(i) = self
            .points
            .iter()
            .position(|q| norm(sub(*q, p)) <= self.near)
        {
            return i;
        }
        self.points.push(p);
        self.points.len() - 1
    }
}

/// Sheets of characteristics, each with the stretch of the motion it is over.
pub(super) type Characteristics = Vec<(Sheet, [f64; 2])>;

/// The sheets of `tracks`' characteristics that are part of the envelope, each with its
/// stretch of the motion.
pub(super) fn characteristics(tracks: &[Track<'_>]) -> Characteristics {
    tracks
        .iter()
        .flat_map(|t| {
            t.slabs
                .iter()
                .enumerate()
                .filter(|(_, s)| s.bend == Bend::Out)
                .map(|(j, s)| (Sheet::Line(t.f, j), s.range))
        })
        .collect()
}

/// Each face's events, slabs and how its characteristic bends in each.
pub(super) fn tracks<'a>(ctx: &'a Ctx<'a>) -> Result<Vec<Track<'a>>, Refusal> {
    let poly = ctx.poly;
    #[allow(clippy::cast_precision_loss)]
    let grid: Vec<f64> = (0..=GRID).map(|k| k as f64 / GRID as f64).collect();
    let mut out = Vec::new();
    let mut samples = Vec::new();
    let mut scale = 0.0f64;
    for (f, ids) in poly.faces.iter().enumerate() {
        let corners: Vec<V> = ids
            .iter()
            .map(|&c| poly.vertices.get(c).copied())
            .collect::<Option<_>>()
            .ok_or(Refusal::NotConvex)?;
        let n = *ctx.normals.get(f).ok_or(Refusal::NotConvex)?;
        let c0 = *corners.first().ok_or(Refusal::NotConvex)?;
        let mut best = ([1, 2], 0.0);
        for (a, p) in corners.iter().enumerate().skip(1) {
            for (b, q) in corners.iter().enumerate().skip(a + 1) {
                let area = norm(cross(sub(*p, c0), sub(*q, c0)));
                if area > best.1 {
                    best = ([a, b], area);
                }
            }
        }
        #[allow(clippy::cast_precision_loss)]
        let centre = mul(
            corners.iter().fold([0.0; 3], |s, p| add(s, *p)),
            1.0 / corners.len() as f64,
        );
        let reach = 1.01
            * corners
                .iter()
                .map(|p| norm(sub(*p, centre)))
                .fold(0.0, f64::max);
        let e1 = corners
            .get(best.0[0])
            .and_then(|p| unit(sub(*p, c0)))
            .ok_or(Refusal::NotConvex)?;
        let g: Vec<Vec<f64>> = corners
            .iter()
            .map(|&p| grid.iter().map(|&t| ctx.g(p, n, t)).collect())
            .collect();
        for x in g.iter().flatten() {
            if !x.is_finite() {
                return Err(Refusal::Motion);
            }
            scale = scale.max(x.abs());
        }
        samples.push(g);
        out.push(Track {
            ctx,
            f,
            ids,
            corners,
            n,
            events: Vec::new(),
            slabs: Vec::new(),
            span: best.0,
            e1,
            centre,
            reach,
        });
    }
    if scale <= 0.0 {
        return Err(Refusal::Motion);
    }
    let touching = TOUCHING * scale;
    for (track, g) in out.iter_mut().zip(&samples) {
        let m = track.corners.len();
        // a face that moves along itself throughout leaves the solid nowhere
        if ctx.moves.keeps_plane(track.n) {
            track.slabs.push(Slab {
                range: [0.0, 1.0],
                front: vec![false; m],
                bend: Bend::None,
            });
            continue;
        }
        for (i, g) in g.iter().enumerate() {
            if g.first().is_none_or(|x| x.abs() <= touching)
                || g.last().is_none_or(|x| x.abs() <= touching)
            {
                return Err(Refusal::Grazing);
            }
            let mut before: Option<f64> = None;
            for (gw, tw) in g.windows(2).zip(grid.windows(2)) {
                let ([a, b], [t0, t1]) = (gw, tw) else {
                    return Err(Refusal::Motion);
                };
                if (*a > 0.0) != (*b > 0.0) {
                    let (mut lo, mut hi) = (*t0, *t1);
                    for _ in 0..BISECT {
                        let mid = 0.5 * (lo + hi);
                        if (track.g(i, mid) > 0.0) == (*a > 0.0) {
                            lo = mid;
                        } else {
                            hi = mid;
                        }
                    }
                    track.events.push((0.5 * (lo + hi), i));
                } else if before.is_some_and(|x| {
                    (x > 0.0) == (*a > 0.0)
                        && a.abs() <= x.abs()
                        && a.abs() <= b.abs()
                        && a.abs() <= touching
                }) {
                    // comes to its characteristic and turns back: a doubt
                    return Err(Refusal::Grazing);
                }
                before = Some(*a);
            }
        }
        track.events.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut cuts = vec![0.0];
        cuts.extend(track.events.iter().map(|e| e.0));
        cuts.push(1.0);
        for w in cuts.windows(2) {
            let [a, b] = w else {
                continue;
            };
            if b - a < AT_ONCE {
                return Err(Refusal::Grazing);
            }
            let mid = 0.5 * (a + b);
            let mut slab = Slab {
                range: [*a, *b],
                front: (0..m).map(|k| track.g(k, mid) > 0.0).collect(),
                bend: Bend::None,
            };
            let crossed = Track::crossed(&slab);
            for j in 1..CHECKS {
                #[allow(clippy::cast_precision_loss)]
                let t = a + (b - a) * j as f64 / CHECKS as f64;
                for &k in &crossed {
                    let p = track.on_edge(k, track.sigma(k, t));
                    let [_, _, bend] = ctx
                        .moves
                        .back_jet(ctx.moves.at(p, t), t)
                        .ok_or(Refusal::Motion)?;
                    let bend = if dot(track.n, bend) > 0.0 {
                        Bend::Out
                    } else {
                        Bend::In
                    };
                    // one that bends both ways has a cusp between: not built
                    if slab.bend != Bend::None && slab.bend != bend {
                        return Err(Refusal::Cusp);
                    }
                    slab.bend = bend;
                }
            }
            track.slabs.push(slab);
        }
    }
    Ok(out)
}

/// The edges of the polyhedron.
pub(super) fn rims(faces: &[Vec<usize>]) -> Result<Vec<Rim>, Refusal> {
    let mut found: BTreeMap<[usize; 2], Vec<(usize, usize)>> = BTreeMap::new();
    for (f, ids) in faces.iter().enumerate() {
        for (k, (a, b)) in ids.iter().zip(ids.iter().cycle().skip(1)).enumerate() {
            found
                .entry([*a.min(b), *a.max(b)])
                .or_default()
                .push((f, k));
        }
    }
    found
        .into_iter()
        .map(|(corners, faces)| match faces.as_slice() {
            [a, b] => Ok(Rim {
                corners,
                faces: [*a, *b],
            }),
            _ => Err(Refusal::NotConvex),
        })
        .collect()
}

/// Where the motion runs along an edge as the characteristics of both its faces cross it: the
/// edge's index, the time and the fraction along it from its lower corner. The two
/// characteristics pass each other there, and the edge's wall comes to a point.
struct Pinch {
    rim: usize,
    t: f64,
    s: f64,
}

/// The pinches of every edge, looked for between samples.
fn pinches(tracks: &[Track<'_>], rims: &[Rim]) -> Result<Vec<Pinch>, Refusal> {
    let mut out = Vec::new();
    for (i, r) in rims.iter().enumerate() {
        let [(fa, ka), (fb, kb)] = r.faces;
        let (a, b) = (
            tracks.get(fa).ok_or(Refusal::NotConvex)?,
            tracks.get(fb).ok_or(Refusal::NotConvex)?,
        );
        let mut cuts: Vec<f64> = [a, b]
            .iter()
            .flat_map(|t| t.slabs.iter().flat_map(|s| s.range))
            .collect();
        cuts.sort_by(f64::total_cmp);
        cuts.dedup();
        // the two faces run along the edge opposite ways
        let apart = |t: f64| a.sigma(ka, t) - (1.0 - b.sigma(kb, t));
        for w in cuts.windows(2) {
            let [t0, t1] = w else {
                continue;
            };
            let mid = 0.5 * (t0 + t1);
            let crosses = |t: &Track<'_>, k: usize| {
                t.slab(mid).is_some_and(|s| Track::crossed(s).contains(&k))
            };
            if !crosses(a, ka) || !crosses(b, kb) {
                continue;
            }
            #[allow(clippy::cast_precision_loss)]
            let at = |j: usize| t0 + (t1 - t0) * (j as f64 + 0.5) / PINCHES as f64;
            for j in 1..PINCHES {
                let (mut lo, mut hi) = (at(j - 1), at(j));
                let above = apart(lo) > 0.0;
                if (apart(hi) > 0.0) == above {
                    continue;
                }
                for _ in 0..BISECT {
                    let mid = 0.5 * (lo + hi);
                    if (apart(mid) > 0.0) == above {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                let t = 0.5 * (lo + hi);
                let s = a.sigma(ka, t);
                let forward = a.ids.get(ka) == Some(&r.corners[0]);
                out.push(Pinch {
                    rim: i,
                    t,
                    s: if forward { s } else { 1.0 - s },
                });
            }
        }
    }
    Ok(out)
}

/// The polyhedron's plane sheets where the motion starts and ends: the plane's origin and axes.
pub(super) fn cap_plane(ctx: &Ctx<'_>, end: usize, f: usize) -> Result<[V; 3], Refusal> {
    let t = if end == 0 { 0.0 } else { 1.0 };
    let ids = ctx.poly.faces.get(f).ok_or(Refusal::NotConvex)?;
    let p = |k: usize| -> Result<V, Refusal> {
        let c = ids.get(k).ok_or(Refusal::NotConvex)?;
        Ok(ctx
            .moves
            .at(*ctx.poly.vertices.get(*c).ok_or(Refusal::NotConvex)?, t))
    };
    let (o, q) = (p(0)?, p(1)?);
    let n = ctx.normal(f, t).ok_or(Refusal::Motion)?;
    let u = unit(sub(sub(q, o), mul(n, dot(sub(q, o), n)))).ok_or(Refusal::Motion)?;
    Ok([o, u, cross(n, u)])
}

pub(super) fn flat(plane: &[V; 3], p: V) -> [f64; 2] {
    let r = sub(p, plane[0]);
    [dot(r, plane[1]), dot(r, plane[2])]
}

/// The envelope of `ctx`'s polyhedron as one closed shell, the sheet each of its faces is on,
/// and the largest distance its fits measured. That it is the swept volume's boundary is not shown here.
pub(super) fn shell(
    ctx: &Ctx<'_>,
    tracks: &[Track<'_>],
) -> Result<(Piece, Vec<Sheet>, f64), Refusal> {
    let poly = ctx.poly;
    let rims = rims(&poly.faces)?;
    let rim_of: BTreeMap<(usize, usize), usize> = rims
        .iter()
        .enumerate()
        .flat_map(|(i, r)| r.faces.map(|fk| (fk, i)))
        .collect();
    let track = |f: usize| tracks.get(f).ok_or(Refusal::NotConvex);
    let rim_id = |f: usize, k: usize| rim_of.get(&(f, k)).copied().ok_or(Refusal::NotConvex);
    // whether edge `i` runs from its lower corner the way face `f`'s loop does at `k`
    let runs = |i: usize, f: usize, k: usize| -> Result<bool, Refusal> {
        let r = rims.get(i).ok_or(Refusal::NotConvex)?;
        let t = tracks.get(f).ok_or(Refusal::NotConvex)?;
        Ok(t.ids.get(k) == Some(&r.corners[0]))
    };
    let mut error = 0.0f64;
    let mut vertices = Vertices {
        points: Vec::new(),
        near: 10.0 * ctx.tolerance,
    };
    let mut stretches: Vec<Stretch> = Vec::new();
    // where each corner's path, and each edge at the motion's start and end, are cut
    let mut path_cuts: Vec<Vec<f64>> = vec![vec![0.0, 1.0]; poly.vertices.len()];
    let mut rim_cuts: [Vec<Vec<f64>>; 2] = [
        vec![vec![0.0, 1.0]; rims.len()],
        vec![vec![0.0, 1.0]; rims.len()],
    ];
    let mut cut_rim = |end: usize, i: usize, s: f64| {
        if let Some(v) = rim_cuts.get_mut(end).and_then(|r| r.get_mut(i)) {
            v.push(s);
        }
    };
    for track in tracks {
        for &(t, k) in &track.events {
            let c = *track.ids.get(k).ok_or(Refusal::NotConvex)?;
            if let Some(v) = path_cuts.get_mut(c) {
                v.push(t);
            }
        }
        for (end, t, slab) in [(0, 0.0, track.slabs.first()), (1, 1.0, track.slabs.last())] {
            let slab = slab.ok_or(Refusal::Motion)?;
            for k in Track::crossed(slab) {
                let i = rim_id(track.f, k)?;
                let s = track.sigma(k, t);
                cut_rim(end, i, if runs(i, track.f, k)? { s } else { 1.0 - s });
            }
        }
    }

    let kept = |x: V| depth(ctx, x) <= 1e3 * ctx.tolerance;
    let pinches = pinches(tracks, &rims)?;
    // the creases of the faces whose characteristics are swept over
    for track in tracks {
        if track.slabs.iter().all(|s| s.bend != Bend::In) {
            continue;
        }
        let m = track.corners.len();
        let e1 = track.e1;
        let fold = Fold {
            moves: ctx.moves,
            corners: &track.corners,
            n: track.n,
            turning: ctx.bounds.turning,
            tolerance: ctx.tolerance,
            axes: [e1, cross(track.n, e1)],
            size: track.reach,
        };
        let creases = fold.creases(&seeds(track, &rims, &pinches)?)?;
        for crease in creases {
            error = error.max(crease.error);
            for node in &crease.nodes {
                for (end, (t, corner)) in node.times.iter().zip(node.corners).enumerate() {
                    if let Some(k) = corner {
                        let c = *track.ids.get(k).ok_or(Refusal::NotConvex)?;
                        if let Some(v) = path_cuts.get_mut(c) {
                            v.push(*t);
                        }
                    }
                    let limit = if end == 0 { 0.0 } else { 1.0 };
                    if *t == limit && corner.is_none() {
                        if let (Some(Hold::Edge(k)), Some(p)) =
                            (crease.holds.get(end), node.points.get(end))
                        {
                            let i = rim_id(track.f, *k)?;
                            let (a, b) = (track.corner(*k), track.corner(k + 1));
                            let d = sub(b, a);
                            let s = dot(sub(*p, a), d) / dot(d, d);
                            cut_rim(end, i, if runs(i, track.f, *k)? { s } else { 1.0 - s });
                        }
                    }
                }
            }
            let (knots, mut points) = crease.curve;
            // one that lies inside altogether, as where two faces' creases are one, bounds nothing
            let (Some(&k0), Some(&k1)) = (knots.first(), knots.last()) else {
                return Err(Refusal::Fit);
            };
            let mid = super::fits::spline_point(&knots, &points, 0.5 * (k0 + k1));
            if !kept(mid.ok_or(Refusal::Fit)?) {
                continue;
            }
            let ends = [0, 1].map(|e: usize| {
                let node = crease.nodes.get(e).copied().unwrap_or(crease.nodes[0]);
                vertices.at(ctx.moves.at(node.points[0], node.times[0]))
            });
            if let Some(p) = points.first_mut() {
                *p = *vertices.points.get(ends[0]).ok_or(Refusal::Fit)?;
            }
            if let Some(p) = points.last_mut() {
                *p = *vertices.points.get(ends[1]).ok_or(Refusal::Fit)?;
            }
            let interval = [
                *knots.first().ok_or(Refusal::Fit)?,
                *knots.last().ok_or(Refusal::Fit)?,
            ];
            let mut on = Vec::new();
            for (end, (hold, place)) in crease.holds.iter().zip(crease.places).enumerate() {
                on.push(
                    if let (Hold::Edge(k), Some((knots, mut points))) = (hold, place) {
                        let i = rim_id(track.f, wrapped(*k, m))?;
                        if !runs(i, track.f, wrapped(*k, m))? {
                            for p in &mut points {
                                p[0] = 1.0 - p[0];
                            }
                        }
                        (Sheet::Wall(i), Curve2::Spline { knots, points })
                    } else {
                        let plane = cap_plane(ctx, end, track.f)?;
                        (
                            Sheet::Cap(end, track.f),
                            Curve2::Spline {
                                knots: knots.clone(),
                                points: points.iter().map(|p| flat(&plane, *p)).collect(),
                            },
                        )
                    },
                );
            }
            let mut on = on.into_iter();
            let (Some(a), Some(b)) = (on.next(), on.next()) else {
                return Err(Refusal::Fit);
            };
            stretches.push(Stretch {
                curve: Curve::Spline { knots, points },
                interval,
                vertices: ends,
                on: [a, b],
            });
        }
    }

    let sorted = |v: &[f64]| -> Vec<f64> {
        let mut v = v.to_vec();
        v.sort_by(f64::total_cmp);
        v.dedup();
        v
    };
    // the corners' paths, between the two walls that meet along each
    for (c, cuts) in path_cuts.iter().enumerate() {
        let p = *poly.vertices.get(c).ok_or(Refusal::NotConvex)?;
        for w in sorted(cuts).windows(2) {
            let [t0, t1] = w else {
                continue;
            };
            let mid = 0.5 * (t0 + t1);
            let mut on = Vec::new();
            for (i, r) in rims.iter().enumerate() {
                let Some(end) = r.corners.iter().position(|x| *x == c) else {
                    continue;
                };
                if one_front(tracks, r, c, mid)? {
                    let s = if end == 0 { 0.0 } else { 1.0 };
                    on.push((Sheet::Wall(i), segment([*t0, *t1], [s, *t0], [s, *t1])));
                }
            }
            if on.is_empty() || !kept(ctx.moves.at(p, mid)) {
                continue;
            }
            let on: [(Sheet, Curve2); 2] = on.try_into().map_err(|_| Refusal::Grazing)?;
            stretches.push(Stretch {
                curve: Curve::Spline {
                    knots: ctx.path_knots.clone(),
                    points: ctx.paths.get(c).ok_or(Refusal::Fit)?.clone(),
                },
                interval: [*t0, *t1],
                vertices: [
                    vertices.at(ctx.moves.at(p, *t0)),
                    vertices.at(ctx.moves.at(p, *t1)),
                ],
                on,
            });
        }
    }
    // the polyhedron's edges where the motion starts and ends
    for (end, cuts) in rim_cuts.iter().enumerate() {
        let t = if end == 0 { 0.0 } else { 1.0 };
        for (i, (r, cuts)) in rims.iter().zip(cuts).enumerate() {
            let at = |s: f64| -> Result<V, Refusal> { ctx.on_rim(r, s) };
            for w in sorted(cuts).windows(2) {
                let [s0, s1] = w else {
                    continue;
                };
                let mid = at(0.5 * (s0 + s1))?;
                let mut on = Vec::new();
                let mut fronts = 0;
                for (f, _) in r.faces {
                    let front = ctx.g(mid, track(f)?.n, t) > 0.0 && !track(f)?.still();
                    fronts += usize::from(front);
                    if front == (end == 1) {
                        let plane = cap_plane(ctx, end, f)?;
                        on.push((
                            Sheet::Cap(end, f),
                            segment(
                                [0.0, 1.0],
                                flat(&plane, ctx.moves.at(at(*s0)?, t)),
                                flat(&plane, ctx.moves.at(at(*s1)?, t)),
                            ),
                        ));
                    }
                }
                if fronts == 1 {
                    on.push((Sheet::Wall(i), segment([0.0, 1.0], [*s0, t], [*s1, t])));
                }
                if on.is_empty() || !kept(ctx.moves.at(mid, t)) {
                    continue;
                }
                let on: [(Sheet, Curve2); 2] = on.try_into().map_err(|_| Refusal::Grazing)?;
                stretches.push(line_between(
                    &mut vertices,
                    ctx.moves.at(at(*s0)?, t),
                    ctx.moves.at(at(*s1)?, t),
                    on,
                )?);
            }
        }
    }
    // the characteristics that are part of the envelope: their sheets, their ends on the walls
    // and their lines where the motion starts and ends and between slabs
    let mut lines: BTreeMap<Sheet, Surface> = BTreeMap::new();
    for track in tracks {
        let mut before: Option<usize> = None;
        for (j, slab) in track.slabs.iter().enumerate() {
            if slab.bend != Bend::Out {
                before = None;
                continue;
            }
            let sheet = Sheet::Line(track.f, j);
            let crossed = Track::crossed(slab);
            let [k0, k1] = crossed.as_slice() else {
                return Err(Refusal::Grazing);
            };
            let ends = [*k0, *k1];
            let (surface, paths, sigmas, alongs, e) = characteristic(track, slab, ends)?;
            error = error.max(e);
            lines.insert(sheet, surface);
            for (((k, path), sigma), along) in ends.iter().zip(paths).zip(sigmas).zip(alongs) {
                let i = rim_id(track.f, *k)?;
                let ends = slab.range.map(|t| {
                    let p = track.on_edge(*k, track.sigma_at_end(*k, t));
                    (vertices.at(ctx.moves.at(p, t)), p, t)
                });
                let (knots, mut points) = path;
                if let Some(p) = points.first_mut() {
                    *p = *vertices.points.get(ends[0].0).ok_or(Refusal::Fit)?;
                }
                if let Some(p) = points.last_mut() {
                    *p = *vertices.points.get(ends[1].0).ok_or(Refusal::Fit)?;
                }
                let forward = runs(i, track.f, *k)?;
                let place = |f: Fit<2>, at: [f64; 2], turn: bool| -> Fit<2> {
                    let (knots, mut points) = f;
                    if turn {
                        for p in &mut points {
                            p[0] = 1.0 - p[0];
                        }
                    }
                    if let Some(p) = points.first_mut() {
                        p[0] = at[0];
                    }
                    if let Some(p) = points.last_mut() {
                        p[0] = at[1];
                    }
                    (knots, points)
                };
                let s = slab.range.map(|t| {
                    let s = track.sigma_at_end(*k, t);
                    if forward {
                        s
                    } else {
                        1.0 - s
                    }
                });
                let w = [
                    track.along(ends[0].1, ends[0].2).ok_or(Refusal::Grazing)?,
                    track.along(ends[1].1, ends[1].2).ok_or(Refusal::Grazing)?,
                ];
                let curve = Curve::Spline { knots, points };
                let on = [
                    (Sheet::Wall(i), place(sigma, s, !forward)),
                    (sheet, place(along, w, false)),
                ];
                // cut where the other face's crossing passes it: the wall changes sides
                let mut cuts = vec![(slab.range[0], ends[0].0), (slab.range[1], ends[1].0)];
                for p in &pinches {
                    if p.rim == i && p.t > slab.range[0] && p.t < slab.range[1] {
                        let q = track.on_edge(*k, track.sigma(*k, p.t));
                        cuts.push((p.t, vertices.at(ctx.moves.at(q, p.t))));
                    }
                }
                cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
                for w in cuts.windows(2) {
                    let [(t0, v0), (t1, v1)] = w else {
                        continue;
                    };
                    let mid = 0.5 * (t0 + t1);
                    let x = ctx.moves.at(track.on_edge(*k, track.sigma(*k, mid)), mid);
                    if kept(x) {
                        let cut = |f: &Fit<2>| -> Result<Curve2, Refusal> {
                            let (knots, points) = part(f, [*t0, *t1]).ok_or(Refusal::Fit)?;
                            Ok(Curve2::Spline { knots, points })
                        };
                        let [(s0, f0), (s1, f1)] = &on;
                        stretches.push(Stretch {
                            curve: curve.clone(),
                            interval: [*t0, *t1],
                            vertices: [*v0, *v1],
                            on: [(*s0, cut(f0)?), (*s1, cut(f1)?)],
                        });
                    }
                }
            }
            // the line at an end of the slab, to what is on its other side
            let mut across = |t: f64, other: Sheet, plane: Option<[V; 3]>| -> Result<(), Refusal> {
                let [p, q] = ends.map(|k| track.on_edge(k, track.sigma_at_end(k, t)));
                if norm(sub(p, q)) <= vertices.near {
                    return Ok(());
                }
                if !kept(ctx.moves.at(mul(add(p, q), 0.5), t)) {
                    return Ok(());
                }
                let w = |p: V| -> Result<[f64; 2], Refusal> {
                    Ok([track.along(p, t).ok_or(Refusal::Grazing)?, t])
                };
                let mine = segment([0.0, 1.0], w(p)?, w(q)?);
                let theirs = match plane {
                    Some(plane) => segment(
                        [0.0, 1.0],
                        flat(&plane, ctx.moves.at(p, t)),
                        flat(&plane, ctx.moves.at(q, t)),
                    ),
                    None => mine.clone(),
                };
                let s = line_between(
                    &mut vertices,
                    ctx.moves.at(p, t),
                    ctx.moves.at(q, t),
                    [(sheet, mine), (other, theirs)],
                )?;
                stretches.push(s);
                Ok(())
            };
            if let Some(b) = before {
                across(slab.range[0], Sheet::Line(track.f, b), None)?;
            }
            if slab.range[0] == 0.0 {
                let plane = cap_plane(ctx, 0, track.f)?;
                across(0.0, Sheet::Cap(0, track.f), Some(plane))?;
            }
            if slab.range[1] == 1.0 {
                let plane = cap_plane(ctx, 1, track.f)?;
                across(1.0, Sheet::Cap(1, track.f), Some(plane))?;
            }
            before = Some(j);
        }
    }
    let (piece, sheets) = put_together(ctx, &rims, &lines, vertices, stretches)?;
    Ok((piece, sheets, error))
}

impl Track<'_> {
    /// Whether the face moves along itself throughout.
    fn still(&self) -> bool {
        self.ctx.moves.keeps_plane(self.n)
    }
}

/// Where the creases of `track`'s face start and end ([`super::crease`]).
fn seeds(track: &Track<'_>, rims: &[Rim], pinches: &[Pinch]) -> Result<Vec<Seed>, Refusal> {
    let ctx = track.ctx;
    let m = track.corners.len();
    // how fast the motion carries the body point `p` out across edge `k` at `t`
    let across = |p: V, t: f64, k: usize| -> Result<f64, Refusal> {
        let [_, back, _] = ctx
            .moves
            .back_jet(ctx.moves.at(p, t), t)
            .ok_or(Refusal::Motion)?;
        let d = sub(track.corner(k + 1), track.corner(k));
        let out = unit(cross(d, track.n)).ok_or(Refusal::NotConvex)?;
        let v = -dot(back, out);
        if v.abs() <= TOUCHING * norm(back) {
            return Err(Refusal::Grazing);
        }
        Ok(v)
    };
    let mut out = Vec::new();
    for p in pinches {
        let r = rims.get(p.rim).ok_or(Refusal::NotConvex)?;
        let Some((_, k)) = r.faces.iter().find(|(f, _)| *f == track.f) else {
            continue;
        };
        if track.slab(p.t).is_some_and(|s| s.bend == Bend::In) {
            out.push(Seed {
                time: p.t,
                point: ctx.on_rim(r, p.s)?,
                holds: [Hold::Edge(*k); 2],
                corner: None,
            });
        }
    }
    for (j, &(t, c)) in track.events.iter().enumerate() {
        let bends = [track.slabs.get(j), track.slabs.get(j + 1)]
            .iter()
            .any(|s| s.is_some_and(|s| s.bend == Bend::In));
        if !bends {
            continue;
        }
        let p = track.corner(c);
        let (before, after) = (wrapped(c + m - 1, m), c);
        let (vb, va) = (across(p, t, before)?, across(p, t, after)?);
        if (vb > 0.0) != (va > 0.0) {
            let (leave, enter) = if vb > 0.0 {
                (before, after)
            } else {
                (after, before)
            };
            out.push(Seed {
                time: t,
                point: p,
                holds: [Hold::Edge(leave), Hold::Edge(enter)],
                corner: Some(c),
            });
        }
    }
    for (t, slab) in [(0.0, track.slabs.first()), (1.0, track.slabs.last())] {
        let slab = slab.ok_or(Refusal::Motion)?;
        if slab.bend != Bend::In {
            continue;
        }
        for k in Track::crossed(slab) {
            let p = track.on_edge(k, track.sigma(k, t));
            let v = across(p, t, k)?;
            if (v > 0.0) == (t > 0.0) {
                out.push(Seed {
                    time: t,
                    point: p,
                    holds: if t > 0.0 {
                        [Hold::Edge(k), Hold::Limit]
                    } else {
                        [Hold::Limit, Hold::Edge(k)]
                    },
                    corner: None,
                });
            }
        }
    }
    Ok(out)
}

/// Whether just one of the faces along `r` is in front beside its corner `c` at `t`.
fn one_front(tracks: &[Track<'_>], r: &Rim, c: usize, t: f64) -> Result<bool, Refusal> {
    let mut fronts = 0;
    for (f, _) in r.faces {
        let track = tracks.get(f).ok_or(Refusal::NotConvex)?;
        let k = track
            .ids
            .iter()
            .position(|x| *x == c)
            .ok_or(Refusal::NotConvex)?;
        fronts += usize::from(track.front(k, t));
    }
    Ok(fronts == 1)
}

fn line_between(
    vertices: &mut Vertices,
    a: V,
    b: V,
    on: [(Sheet, Curve2); 2],
) -> Result<Stretch, Refusal> {
    let ends = [vertices.at(a), vertices.at(b)];
    let p = |i: usize| vertices.points.get(i).copied().ok_or(Refusal::Fit);
    Ok(Stretch {
        curve: Curve::Line {
            start: p(ends[0])?,
            end: p(ends[1])?,
        },
        interval: [0.0, 1.0],
        vertices: ends,
        on,
    })
}

/// The sheet of a face's characteristic over a slab, and for each edge of `ends` it crosses the
/// crossing's path, its place along the edge and its place along the line; the largest distance
/// measured.
#[allow(clippy::type_complexity)]
fn characteristic(
    track: &Track<'_>,
    slab: &Slab,
    ends: [usize; 2],
) -> Result<(Surface, [Fit<3>; 2], [Fit<2>; 2], [Fit<2>; 2], f64), Refusal> {
    let ctx = track.ctx;
    let moves = ctx.moves;
    let mut paths: Vec<Box<dyn Fn(f64) -> Option<(V, V)> + '_>> = Vec::new();
    for k in ends {
        let w = move |t: f64| Some(moves.at(track.on_edge(k, track.sigma(k, t)), t));
        paths.push(Box::new(move |t| Some((w(t)?, velocity(&w, t)?))));
    }
    for side in [-1.0, 1.0] {
        let r = move |t: f64| {
            let (o, d) = track.line(t)?;
            Some(moves.at(add(o, mul(d, side * track.reach)), t))
        };
        paths.push(Box::new(move |t| Some((r(t)?, velocity(&r, t)?))));
    }
    let refs: Vec<(&dyn Fn(f64) -> Option<(V, V)>, f64)> =
        paths.iter().map(|f| (f.as_ref(), ctx.tolerance)).collect();
    let (fits, error) = fit_together::<3>(slab.range, &refs)?;
    let mut places: Vec<(Box<dyn Fn(f64) -> Option<([f64; 2], [f64; 2])> + '_>, f64)> = Vec::new();
    for k in ends {
        let l = norm(sub(track.corner(k + 1), track.corner(k)));
        let s = move |t: f64| Some([track.sigma(k, t), t]);
        places.push((
            Box::new(move |t| Some((s(t)?, velocity(&s, t)?))),
            ctx.tolerance / l,
        ));
    }
    for k in ends {
        let w = move |t: f64| Some([track.along(track.on_edge(k, track.sigma(k, t)), t)?, t]);
        places.push((
            Box::new(move |t| Some((w(t)?, velocity(&w, t)?))),
            ctx.tolerance / (2.0 * track.reach),
        ));
    }
    let refs: Vec<(&dyn Fn(f64) -> Option<([f64; 2], [f64; 2])>, f64)> =
        places.iter().map(|(f, t)| (f.as_ref(), *t)).collect();
    let (flats, _) = fit_together::<2>(slab.range, &refs)?;
    let [p0, p1, low, high]: [Fit<3>; 4] = fits.try_into().map_err(|_| Refusal::Fit)?;
    let [s0, s1, w0, w1]: [Fit<2>; 4] = flats.try_into().map_err(|_| Refusal::Fit)?;
    let surface = Surface::Spline {
        u_knots: vec![0.0, 0.0, 1.0, 1.0],
        v_knots: low.0,
        points: vec![low.1, high.1],
    };
    Ok((surface, [p0, p1], [s0, s1], [w0, w1], error))
}

/// Points along a pcurve over `interval`, its first and last among them.
pub(super) fn drawn(c: &Curve2, interval: [f64; 2]) -> Option<Vec<[f64; 2]>> {
    let Curve2::Spline { knots, points } = c else {
        return None;
    };
    let mut at = vec![interval[0]];
    let mut inner: Vec<f64> = knots
        .iter()
        .copied()
        .filter(|k| *k > interval[0] && *k < interval[1])
        .collect();
    inner.push(interval[1]);
    let straight = points.len() == 2;
    for k in inner {
        let a = at.last().copied()?;
        if k <= a {
            continue;
        }
        if straight {
            at.push(k);
        } else {
            at.extend([0.25, 0.5, 0.75, 1.0].map(|u| a + (k - a) * u));
        }
    }
    at.into_iter()
        .map(|t| super::fits::spline_point(knots, points, t))
        .collect()
}

fn area(loop_: &[[f64; 2]]) -> f64 {
    loop_
        .iter()
        .zip(loop_.iter().cycle().skip(1))
        .map(|(a, b)| 0.5 * (a[0] * b[1] - a[1] * b[0]))
        .sum()
}

/// Whether `p` lies inside the polygon.
pub(super) fn inside(loop_: &[[f64; 2]], p: [f64; 2]) -> bool {
    let mut odd = false;
    for (a, b) in loop_.iter().zip(loop_.iter().cycle().skip(1)) {
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < a[0] + (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1])
        {
            odd = !odd;
        }
    }
    odd
}

/// The shell of `stretches`: on each sheet they are chained into loops, each loop that runs
/// round an area a face, the ones inside it its holes.
fn put_together(
    ctx: &Ctx<'_>,
    rims: &[Rim],
    lines: &BTreeMap<Sheet, Surface>,
    vertices: Vertices,
    stretches: Vec<Stretch>,
) -> Result<(Piece, Vec<Sheet>), Refusal> {
    let mut by_sheet: BTreeMap<Sheet, Vec<(usize, usize)>> = BTreeMap::new();
    for (i, s) in stretches.iter().enumerate() {
        for (side, (sheet, _)) in s.on.iter().enumerate() {
            by_sheet.entry(*sheet).or_default().push((i, side));
        }
    }
    let mut faces = Vec::new();
    let mut sheets = Vec::new();
    for (sheet, uses) in &by_sheet {
        let ends = |u: usize| -> Result<[usize; 2], Refusal> {
            uses.get(u)
                .and_then(|(i, _)| stretches.get(*i))
                .map(|s| s.vertices)
                .ok_or(Refusal::Fit)
        };
        let mut left: Vec<bool> = vec![true; uses.len()];
        let mut loops: Vec<(Vec<PieceUse>, Vec<[f64; 2]>)> = Vec::new();
        // each stretch drawn on this sheet: a wall that crosses itself has one vertex at two
        // places, so a loop is followed by both
        let mut drawn_on = Vec::new();
        for (i, side) in uses {
            let s = stretches.get(*i).ok_or(Refusal::Fit)?;
            let (_, pcurve) = s.on.get(*side).ok_or(Refusal::Fit)?;
            drawn_on.push((drawn(pcurve, s.interval).ok_or(Refusal::Fit)?, pcurve));
        }
        let scale = drawn_on
            .iter()
            .flat_map(|(d, _)| d)
            .flatten()
            .fold(1.0f64, |m, x| m.max(x.abs()));
        // stretch `u` run `forward` or not: where it starts and how
        let run = |u: usize, forward: bool| -> Result<(usize, Vec<[f64; 2]>), Refusal> {
            let mut points = drawn_on.get(u).ok_or(Refusal::Fit)?.0.clone();
            if !forward {
                points.reverse();
            }
            let [a, b] = ends(u)?;
            Ok((if forward { a } else { b }, points))
        };
        let near = |a: [f64; 2], b: [f64; 2]| {
            (a[0] - b[0]).abs().max((a[1] - b[1]).abs()) <= PLACE * scale
        };
        while let Some(first) = left.iter().position(|x| *x) {
            let mut chain = Vec::new();
            let mut drawing: Vec<[f64; 2]> = Vec::new();
            let (start, begin) = run(first, true)?;
            let begin = *begin.first().ok_or(Refusal::Fit)?;
            let (mut u, mut forward) = (first, true);
            loop {
                if let Some(x) = left.get_mut(u) {
                    *x = false;
                }
                let (_, mut points) = run(u, forward)?;
                let place = points.pop().ok_or(Refusal::Fit)?;
                let came = points.last().map_or(0.0, |p| p[1] - place[1]);
                drawing.extend(points);
                chain.push(PieceUse {
                    edge: uses.get(u).ok_or(Refusal::Fit)?.0,
                    forward,
                    pcurve: drawn_on.get(u).ok_or(Refusal::Fit)?.1.clone(),
                });
                let [from, to] = ends(u)?;
                let at = if forward { to } else { from };
                if at == start && near(place, begin) {
                    break;
                }
                // the one other stretch that starts or ends here; where a wall comes to a
                // point, the one on the same side of it in time
                let mut next = Vec::new();
                for (v, _) in left.iter().enumerate().filter(|(_, free)| **free) {
                    for forward in [true, false] {
                        let (from, points) = run(v, forward)?;
                        let (Some(p), Some(q)) = (points.first(), points.get(1)) else {
                            return Err(Refusal::Fit);
                        };
                        if from == at && near(*p, place) {
                            next.push((v, forward, q[1] - p[1]));
                        }
                    }
                }
                if next.len() > 1 {
                    next.retain(|n| n.2 * came > 0.0);
                }
                let [(v, way, _)] = next.as_slice() else {
                    return Err(Refusal::Region);
                };
                (u, forward) = (*v, *way);
            }
            loops.push((chain, drawing));
        }
        let turned = |l: &(Vec<PieceUse>, Vec<[f64; 2]>), ccw: bool| -> Vec<PieceUse> {
            let mut chain = l.0.clone();
            if (area(&l.1) > 0.0) != ccw {
                chain.reverse();
                for u in &mut chain {
                    u.forward = !u.forward;
                }
            }
            chain
        };
        // how many of the others each loop lies inside
        let within: Vec<Vec<usize>> = loops
            .iter()
            .enumerate()
            .map(|(i, l)| {
                loops
                    .iter()
                    .enumerate()
                    .filter(|(j, o)| *j != i && l.1.first().is_some_and(|p| inside(&o.1, *p)))
                    .map(|(j, _)| j)
                    .collect()
            })
            .collect();
        for (i, l) in loops.iter().enumerate() {
            let depth = within.get(i).map_or(0, Vec::len);
            if depth % 2 == 1 {
                continue;
            }
            let mut out = vec![turned(l, true)];
            for (j, h) in loops.iter().enumerate() {
                if within
                    .get(j)
                    .is_some_and(|w| w.len() == depth + 1 && w.contains(&i))
                {
                    out.push(turned(h, false));
                }
            }
            let (surface, domain, outward) = placed(ctx, rims, lines, *sheet, &l.1)?;
            sheets.push(*sheet);
            faces.push(PieceFace {
                surface,
                domain,
                outward,
                loops: out,
            });
        }
    }
    let shell = Piece {
        vertices: vertices.points,
        edges: stretches
            .into_iter()
            .map(|s| PieceEdge {
                curve: s.curve,
                interval: s.interval,
                vertices: s.vertices,
            })
            .collect(),
        faces,
    };
    super::consistent(&shell)?;
    Ok((shell, sheets))
}

/// A sheet's surface, its parameters around `drawing`, and whether its natural normal points
/// out of the swept volume.
fn placed(
    ctx: &Ctx<'_>,
    rims: &[Rim],
    lines: &BTreeMap<Sheet, Surface>,
    sheet: Sheet,
    drawing: &[[f64; 2]],
) -> Result<(Surface, [[f64; 2]; 2], bool), Refusal> {
    match sheet {
        Sheet::Cap(end, f) => {
            let [origin, u_axis, v_axis] = cap_plane(ctx, end, f)?;
            let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
            for q in drawing {
                lo = [lo[0].min(q[0]), lo[1].min(q[1])];
                hi = [hi[0].max(q[0]), hi[1].max(q[1])];
            }
            let pad = 1e-9 * (hi[0] - lo[0]).max(hi[1] - lo[1]).max(1.0);
            Ok((
                Surface::Plane {
                    origin,
                    u_axis,
                    v_axis,
                },
                [[lo[0] - pad, hi[0] + pad], [lo[1] - pad, hi[1] + pad]],
                true,
            ))
        }
        Sheet::Wall(i) => {
            let r = rims.get(i).ok_or(Refusal::NotConvex)?;
            let surface = ctx.wall(r.corners[0], r.corners[1]).ok_or(Refusal::Fit)?;
            // both faces' normals lean out over the edge, and the wall's own side of them does
            // not change over a face of it, but fades where the wall comes to a point: summed
            let mut lean = 0.0;
            for at in drawing {
                let (_, v) = ctx.moves.at_with_velocity(ctx.on_rim(r, at[0])?, at[1]);
                let along = sub(
                    ctx.moves.at(ctx.on_rim(r, 1.0)?, at[1]),
                    ctx.moves.at(ctx.on_rim(r, 0.0)?, at[1]),
                );
                let mut out = [0.0; 3];
                for (f, _) in r.faces {
                    out = add(out, ctx.normal(f, at[1]).ok_or(Refusal::Motion)?);
                }
                lean += dot(cross(along, v), out);
            }
            let outward = lean > 0.0;
            Ok((surface, [[0.0, 1.0], [0.0, 1.0]], outward))
        }
        Sheet::Line(f, _) => {
            let surface = lines.get(&sheet).ok_or(Refusal::Fit)?.clone();
            let Surface::Spline {
                v_knots, points, ..
            } = &surface
            else {
                return Err(Refusal::Fit);
            };
            let [low, high] = points.as_slice() else {
                return Err(Refusal::Fit);
            };
            let (Some(&v0), Some(&v1)) = (v_knots.first(), v_knots.last()) else {
                return Err(Refusal::Fit);
            };
            // off the ends, where a characteristic may shrink to a corner
            let t = 0.5 * (v0 + v1);
            let h = 1e-4 * (v1 - v0);
            let p = |rail: &Vec<V>, t: f64| {
                super::fits::spline_point(v_knots, rail, t).ok_or(Refusal::Fit)
            };
            let mid = |t: f64| -> Result<V, Refusal> { Ok(mul(add(p(low, t)?, p(high, t)?), 0.5)) };
            let along = sub(p(high, t)?, p(low, t)?);
            let v = sub(mid(t + h)?, mid(t - h)?);
            let n = ctx.normal(f, t).ok_or(Refusal::Motion)?;
            let outward = dot(cross(along, v), n) > 0.0;
            Ok((surface, [[0.0, 1.0], [v0, v1]], outward))
        }
    }
}
