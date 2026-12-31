//! Where a tumbled polyhedron's envelope folds back through itself ([`creases`]).
//!
//! Along a face's characteristic a point held still touches the face's plane as the face
//! passes. Where it curves away outside (its height over the plane is least there), the
//! characteristic sweeps part of the envelope. Where it curves inside (its height is greatest,
//! `h'' < 0`), points beside the characteristic leave the solid through the face and come back
//! in through the same face a moment later: they are swept twice, and the characteristic and the
//! ends of the edges' walls beside it lie inside the swept volume. The solid's true boundary
//! there is where the last points swept twice lie: those that leave at one of the face's edges
//! (or as the motion starts) and come back at another (or as it ends). Two walls, or a wall and
//! the face at the motion's start or end, cross there: a *crease*.
//!
//! A crease is the curve of `(t1, t2, p)`, `p` in the face's plane, on which
//! - `p`, carried from `t1` to `t2`, is in the face's plane again: divided by `t2 - t1`, which
//!   makes it the mean of `h'` between them, so that it stays regular where the two meet;
//! - `p` lies on an edge, or `t1` is the motion's start;
//! - `p` carried to `t2` lies on an edge, or `t2` is the motion's end.
//!
//! It starts and ends where `t1 = t2`: at a corner that crosses the characteristic where the
//! motion runs into the face across one of the corner's edges and out across the other, where
//! the characteristic crosses an edge as the motion starts or ends, and where it crosses one the
//! motion runs along there (the edge's wall crosses itself from there on). It is traced between
//! them by Newton's method on a plane square to it, cut where it passes from one edge to the
//! next. Nothing here proves that every crease was found: the finished shell is proved on its
//! own ([`super::proof`]).

use super::super::moves::Rigid;
use super::super::{add, cross, dot, mul, norm, sub, Refusal, V};
use super::fits::{hermite, hermite_at, Fit};
use super::wrapped;

/// Below this product of turn and time, the mean of `h'` is taken by quadrature.
const NEAR: f64 = 0.25;
/// Gauss's points and weights on `[-1, 1]`, eight of them.
const GAUSS: [(f64, f64); 4] = [
    (0.183_434_642_495_649_8, 0.362_683_783_378_362),
    (0.525_532_409_916_329, 0.313_706_645_877_887_3),
    (0.796_666_477_413_626_7, 0.222_381_034_453_374_48),
    (0.960_289_856_497_536_3, 0.101_228_536_290_376_26),
];
/// The step of the central differences the Jacobian is taken by.
const DIFFERENCE: f64 = 1e-5;
/// The longest step of the trace, in the scaled coordinates.
const LONGEST: f64 = 0.02;
/// The shortest step before the trace gives up.
const SHORTEST: f64 = 1e-7;
/// The most steps of one crease.
const MOST_STEPS: usize = 20_000;
/// The most pieces a face's creases are cut into.
const MOST_PIECES: usize = 1024;
/// How near the place it starts at a crease ends, in the scaled coordinates.
const AT_SEED: f64 = 1e-5;
/// The most spans a crease is fitted with.
const MOST_SPANS: usize = 4096;

type Z = [f64; 4];

/// What holds one end of a crease's chord: an edge of the face (from its corner of that
/// index), or the motion's start (the chord's first end) or end (its second).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hold {
    Edge(usize),
    Limit,
}

/// One end of a crease: its times, its points in the body, and for each the corner it is at.
#[derive(Clone, Copy, Debug)]
pub(super) struct Node {
    pub(super) times: [f64; 2],
    pub(super) points: [V; 2],
    pub(super) corners: [Option<usize>; 2],
}

/// A stretch of a crease between two nodes, held the same way throughout: its curve in space,
/// and for each end of the chord its place `(s, t)` on its edge's wall (`s` from the edge's
/// first corner in the face's order), all over one parameter.
pub(super) struct Crease {
    pub(super) holds: [Hold; 2],
    pub(super) nodes: [Node; 2],
    pub(super) curve: Fit<3>,
    pub(super) places: [Option<Fit<2>>; 2],
    pub(super) error: f64,
}

/// A face as a crease is traced on it.
pub(super) struct Fold<'a> {
    pub(super) moves: &'a dyn Rigid,
    /// The face's corners and its outward normal.
    pub(super) corners: &'a [V],
    pub(super) n: V,
    /// How fast the body turns, at most.
    pub(super) turning: f64,
    pub(super) tolerance: f64,
    /// The face's axes and size.
    pub(super) axes: [V; 2],
    pub(super) size: f64,
}

/// Where a crease starts: at one time, held at both ends.
#[derive(Clone, Copy, Debug)]
pub(super) struct Seed {
    pub(super) time: f64,
    pub(super) point: V,
    pub(super) holds: [Hold; 2],
    pub(super) corner: Option<usize>,
}

fn axpy(a: Z, s: f64, b: Z) -> Z {
    [
        a[0] + s * b[0],
        a[1] + s * b[1],
        a[2] + s * b[2],
        a[3] + s * b[3],
    ]
}
fn dot4(a: Z, b: Z) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3]
}
fn len4(a: Z) -> f64 {
    crate::math::det::sqrt(dot4(a, a))
}
fn det3(a: V, b: V, c: V) -> f64 {
    dot(a, cross(b, c))
}
/// The vector square to three.
fn square_to(r: &[Z; 3]) -> Z {
    let pick = |i: usize, j: usize, k: usize| -> f64 {
        let row = |v: &Z| -> V {
            let at = |q: usize| v.get(q).copied().unwrap_or(0.0);
            [at(i), at(j), at(k)]
        };
        det3(row(&r[0]), row(&r[1]), row(&r[2]))
    };
    [pick(1, 2, 3), -pick(0, 2, 3), pick(0, 1, 3), -pick(0, 1, 2)]
}
/// `x` with `rows · x = rhs`, by Cramer's rule.
fn solve4(rows: &[Z; 4], rhs: Z) -> Option<Z> {
    let n = square_to(&[rows[0], rows[1], rows[2]]);
    let det = dot4(rows[3], n);
    let scale: f64 = rows.iter().map(|r| len4(*r)).product();
    if det.abs() <= 1e-13 * scale || !det.is_finite() {
        return None;
    }
    let mut x = [0.0; 4];
    for (c, out) in x.iter_mut().enumerate() {
        let mut m = *rows;
        for (r, b) in m.iter_mut().zip(rhs) {
            if let Some(slot) = r.get_mut(c) {
                *slot = b;
            }
        }
        *out = dot4(m[3], square_to(&[m[0], m[1], m[2]])) / det;
    }
    Some(x)
}

/// What a trace runs into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    /// The chord's end reaches the corner of that index along its edge.
    Corner(usize, usize),
    /// The chord's free end reaches the edge of that index.
    Side(usize, usize),
    /// The chord's end reaches the motion's start or end.
    Limit(usize),
    /// The two times meet.
    Meet,
}

impl Fold<'_> {
    fn corner(&self, k: usize) -> V {
        self.corners
            .iter()
            .cycle()
            .nth(k)
            .copied()
            .unwrap_or([0.0; 3])
    }
    /// The edge from corner `k`: its start, unit direction, length and outward normal in the
    /// face.
    fn edge(&self, k: usize) -> (V, V, f64, V) {
        let a = self.corner(k);
        let d = sub(self.corner(k + 1), a);
        let l = norm(d);
        let d = mul(d, 1.0 / l);
        (a, d, l, cross(d, self.n))
    }
    fn first(&self, z: Z) -> V {
        add(
            self.corner(0),
            add(
                mul(self.axes[0], z[2] * self.size),
                mul(self.axes[1], z[3] * self.size),
            ),
        )
    }
    fn z(&self, t1: f64, t2: f64, p: V) -> Z {
        let r = sub(p, self.corner(0));
        [
            t1,
            t2,
            dot(r, self.axes[0]) / self.size,
            dot(r, self.axes[1]) / self.size,
        ]
    }
    fn world(&self, z: Z) -> V {
        self.moves.at(self.first(z), z[0])
    }
    fn second(&self, z: Z) -> V {
        self.moves.back(self.world(z), z[1])
    }
    fn point(&self, z: Z, end: usize) -> V {
        if end == 0 {
            self.first(z)
        } else {
            self.second(z)
        }
    }
    fn time(z: Z, end: usize) -> f64 {
        if end == 0 {
            z[0]
        } else {
            z[1]
        }
    }
    /// The mean velocity in the body, between the two times, of the point held still there.
    fn mean_velocity(&self, z: Z) -> Option<V> {
        let gap = z[1] - z[0];
        if gap.abs() * self.turning > NEAR {
            return Some(mul(sub(self.second(z), self.first(z)), 1.0 / gap));
        }
        let x = self.world(z);
        let mid = 0.5 * (z[0] + z[1]);
        let mut sum = [0.0; 3];
        for (u, w) in GAUSS {
            for u in [u, -u] {
                let [_, v, _] = self.moves.back_jet(x, mid + 0.5 * gap * u)?;
                sum = add(sum, mul(v, 0.5 * w));
            }
        }
        Some(sum)
    }
    fn residual(&self, z: Z, holds: [Hold; 2]) -> Option<V> {
        let mean = self.mean_velocity(z)?;
        let mut r = [dot(self.n, mean) / self.size, 0.0, 0.0];
        // both ends on one edge: across it too the point comes back to where it was, divided by
        // the time between as its height is
        let both = match holds {
            [Hold::Edge(a), Hold::Edge(b)] if a == b => Some(dot(self.edge(a).3, mean) / self.size),
            _ => None,
        };
        for (end, (hold, out)) in holds.iter().zip(r.iter_mut().skip(1)).enumerate() {
            *out = match *hold {
                Hold::Edge(k) => {
                    let (a, _, _, m) = self.edge(k);
                    dot(m, sub(self.point(z, end), a)) / self.size
                }
                Hold::Limit => {
                    if end == 0 {
                        z[0]
                    } else {
                        z[1] - 1.0
                    }
                }
            };
        }
        if let Some(both) = both {
            r[2] = both;
        }
        r.iter().all(|x| x.is_finite()).then_some(r)
    }
    fn gradient(z: Z, f: &dyn Fn(Z) -> Option<f64>) -> Option<Z> {
        let mut out = [0.0; 4];
        for (i, o) in out.iter_mut().enumerate() {
            let mut e = [0.0; 4];
            if let Some(x) = e.get_mut(i) {
                *x = 1.0;
            }
            *o = (f(axpy(z, DIFFERENCE, e))? - f(axpy(z, -DIFFERENCE, e))?) / (2.0 * DIFFERENCE);
        }
        Some(out)
    }
    fn jacobian(&self, z: Z, holds: [Hold; 2]) -> Option<[Z; 3]> {
        let part = |i: usize| Self::gradient(z, &|z| self.residual(z, holds)?.get(i).copied());
        Some([part(0)?, part(1)?, part(2)?])
    }
    /// The crease's unit tangent at `z`, either way.
    fn tangent(&self, z: Z, holds: [Hold; 2]) -> Option<Z> {
        let t = square_to(&self.jacobian(z, holds)?);
        let l = len4(t);
        (l > 0.0 && l.is_finite()).then(|| axpy([0.0; 4], 1.0 / l, t))
    }
    /// The point of the crease where `extra` vanishes, from `z`.
    fn newton(&self, mut z: Z, holds: [Hold; 2], extra: &dyn Fn(Z) -> Option<f64>) -> Option<Z> {
        let mut last = f64::INFINITY;
        for _ in 0..30 {
            let r = self.residual(z, holds)?;
            let j = self.jacobian(z, holds)?;
            let e = Self::gradient(z, extra)?;
            let step = solve4(&[j[0], j[1], j[2], e], [r[0], r[1], r[2], extra(z)?])?;
            z = axpy(z, -1.0, step);
            let size = len4(step);
            if size <= 1e-13 || (size <= 1e-10 && size >= last) {
                return Some(z);
            }
            if !size.is_finite() || size > 1.0 {
                return None;
            }
            last = size;
        }
        None
    }
    /// What bounds the crease held at `holds`: each not negative on it.
    fn limits(&self, holds: [Hold; 2]) -> Vec<Hit> {
        let mut out = vec![Hit::Meet];
        for (end, hold) in holds.iter().enumerate() {
            match *hold {
                Hold::Edge(k) => out.extend([
                    Hit::Corner(end, k),
                    Hit::Corner(end, k + 1),
                    Hit::Limit(end),
                ]),
                Hold::Limit => out.extend((0..self.corners.len()).map(|k| Hit::Side(end, k))),
            }
        }
        out
    }
    fn room(&self, z: Z, holds: [Hold; 2], hit: Hit) -> f64 {
        match hit {
            Hit::Meet => z[1] - z[0],
            Hit::Limit(0) => z[0],
            Hit::Limit(_) => 1.0 - z[1],
            Hit::Side(end, k) => {
                let (a, _, _, m) = self.edge(k);
                -dot(m, sub(self.point(z, end), a)) / self.size
            }
            Hit::Corner(end, c) => {
                let Some(Hold::Edge(k)) = holds.get(end).copied() else {
                    return 0.0;
                };
                let (a, d, l, _) = self.edge(k);
                let s = dot(d, sub(self.point(z, end), a));
                (if c == k { s } else { l - s }) / self.size
            }
        }
    }
    fn node(&self, z: Z, holds: [Hold; 2], hit: Option<Hit>) -> Node {
        let mut corners = [None; 2];
        if let Some(Hit::Corner(end, c)) = hit {
            if let Some(slot) = corners.get_mut(end) {
                *slot = Some(wrapped(c, self.corners.len()));
            }
        }
        let mut times = [z[0], z[1]];
        for (end, (hold, t)) in holds.iter().zip(times.iter_mut()).enumerate() {
            if *hold == Hold::Limit || hit == Some(Hit::Limit(end)) {
                *t = if end == 0 { 0.0 } else { 1.0 };
            }
        }
        let mut points = [self.first(z), self.second(z)];
        for (p, c) in points.iter_mut().zip(corners) {
            if let Some(c) = c {
                *p = self.corner(c);
            }
        }
        Node {
            times,
            points,
            corners,
        }
    }

    /// The creases from `seeds`, each traced from one of them to another.
    pub(super) fn creases(&self, seeds: &[Seed]) -> Result<Vec<Crease>, Refusal> {
        let mut used = vec![false; seeds.len()];
        let mut out = Vec::new();
        for (i, seed) in seeds.iter().enumerate() {
            if used.get(i) != Some(&false) {
                continue;
            }
            if let Some(u) = used.get_mut(i) {
                *u = true;
            }
            let end = self.trace(seed, seeds, &used, &mut out)?;
            if let Some(u) = used.get_mut(end) {
                *u = true;
            }
        }
        Ok(out)
    }

    /// Traces the crease from `seed` until it ends at another, `used` ones aside, pushing its
    /// stretches; the seed it ends at.
    fn trace(
        &self,
        seed: &Seed,
        seeds: &[Seed],
        used: &[bool],
        out: &mut Vec<Crease>,
    ) -> Result<usize, Refusal> {
        let start = |s: &Seed| self.z(s.time, s.time, s.point);
        let mut holds = seed.holds;
        let mut z = start(seed);
        let mut node = Node {
            times: [seed.time; 2],
            points: [seed.point; 2],
            corners: [seed.corner; 2],
        };
        // away from where the times meet
        let mut dir = self.tangent(z, holds).ok_or(Refusal::Grazing)?;
        if dir[1] - dir[0] < 0.0 {
            dir = axpy([0.0; 4], -1.0, dir);
        }
        let mut steps = 0usize;
        for _ in 0..MOST_PIECES {
            let limits = self.limits(holds);
            let mut line = vec![z];
            let mut h = LONGEST;
            let (at, hit) = loop {
                steps += 1;
                if steps > MOST_STEPS || h < SHORTEST {
                    return Err(Refusal::Grazing);
                }
                let guess = axpy(z, h, dir);
                let plane = |q: Z| Some(dot4(dir, axpy(q, -1.0, guess)));
                let next = self
                    .newton(guess, holds, &plane)
                    .filter(|q| len4(axpy(*q, -1.0, guess)) <= 0.2 * h);
                let turned = next.and_then(|q| {
                    let t = self.tangent(q, holds)?;
                    let c = dot4(t, dir);
                    (c.abs() >= 0.97).then(|| (q, axpy([0.0; 4], c.signum(), t)))
                });
                let Some((next, tangent)) = turned else {
                    h *= 0.5;
                    continue;
                };
                // the first limit it runs past on the way
                let mut first: Option<(f64, Z, Hit)> = None;
                for &hit in &limits {
                    let (a, b) = (self.room(z, holds, hit), self.room(next, holds, hit));
                    if b >= 0.0 {
                        continue;
                    }
                    let from = axpy(z, h * (a.max(0.0) / (a.max(0.0) - b)), dir);
                    let at = self
                        .newton(from, holds, &|q| Some(self.room(q, holds, hit)))
                        .ok_or(Refusal::Grazing)?;
                    let along = dot4(dir, axpy(at, -1.0, z));
                    if first.as_ref().is_none_or(|f| along < f.0) {
                        first = Some((along, at, hit));
                    }
                }
                if let Some((_, at, hit)) = first {
                    break (at, hit);
                }
                z = next;
                dir = tangent;
                line.push(z);
                h = (h * 1.5).min(LONGEST);
            };
            // where the times meet, or all but, it is at another seed
            if at[1] - at[0] <= AT_SEED {
                let (which, other) = seeds
                    .iter()
                    .enumerate()
                    .find(|(i, s)| {
                        used.get(*i) == Some(&false) && len4(axpy(start(s), -1.0, at)) <= AT_SEED
                    })
                    .ok_or(Refusal::Grazing)?;
                line.push(start(other));
                let last = Node {
                    times: [other.time; 2],
                    points: [other.point; 2],
                    corners: [other.corner; 2],
                };
                out.push(self.fitted(holds, [node, last], line)?);
                return Ok(which);
            }
            line.push(at);
            let last = self.node(at, holds, Some(hit));
            out.push(self.fitted(holds, [node, last], line)?);
            // held the next way, whichever way along it leaves the limit
            let next = match hit {
                Hit::Corner(end, c) => {
                    let m = self.corners.len();
                    let k = match holds.get(end) {
                        Some(Hold::Edge(k)) if *k == c => wrapped(c + m - 1, m),
                        _ => wrapped(c, m),
                    };
                    (
                        end,
                        Hold::Edge(k),
                        Hit::Corner(end, if k == wrapped(c, m) { k } else { k + 1 }),
                    )
                }
                Hit::Side(end, k) => (end, Hold::Edge(k), Hit::Limit(end)),
                Hit::Limit(end) => {
                    let Some(Hold::Edge(k)) = holds.get(end).copied() else {
                        return Err(Refusal::Grazing);
                    };
                    (end, Hold::Limit, Hit::Side(end, k))
                }
                Hit::Meet => return Err(Refusal::Grazing),
            };
            if let Some(slot) = holds.get_mut(next.0) {
                *slot = next.1;
            }
            z = at;
            node = last;
            dir = self.tangent(z, holds).ok_or(Refusal::Grazing)?;
            let rate = Self::gradient(z, &|q| Some(self.room(q, holds, next.2)))
                .map(|g| dot4(g, dir))
                .ok_or(Refusal::Grazing)?;
            if rate.abs() <= 1e-9 {
                return Err(Refusal::Grazing);
            }
            dir = axpy([0.0; 4], rate.signum(), dir);
        }
        Err(Refusal::Grazing)
    }

    /// The place along edge `k` (a fraction of it) and the time of the chord's end `end`.
    fn place(&self, z: Z, end: usize, k: usize) -> [f64; 2] {
        let (a, d, l, _) = self.edge(k);
        [dot(d, sub(self.point(z, end), a)) / l, Self::time(z, end)]
    }

    /// The stretch through `line`, points of the crease in order, fitted: more points between
    /// them until the curve lies within the tolerance of both surfaces that cross along it.
    fn fitted(
        &self,
        holds: [Hold; 2],
        nodes: [Node; 2],
        mut line: Vec<Z>,
    ) -> Result<Crease, Refusal> {
        line.dedup_by(|a, b| len4(axpy(*a, -1.0, *b)) <= 1e-12);
        if line.len() < 2 {
            return Err(Refusal::Grazing);
        }
        loop {
            if line.len() > MOST_SPANS {
                return Err(Refusal::Fit);
            }
            // the parameter: the chords' lengths; the tangents: unit, the way it runs
            let mut knots = vec![0.0];
            for w in line.windows(2) {
                if let [a, b] = w {
                    let last = knots.last().copied().unwrap_or(0.0);
                    knots.push(last + len4(axpy(*b, -1.0, *a)));
                }
            }
            let mut tangents = Vec::new();
            for (i, z) in line.iter().enumerate() {
                let before = i.checked_sub(1).and_then(|j| line.get(j)).unwrap_or(z);
                let after = line.get(i + 1).unwrap_or(z);
                let t = self.tangent(*z, holds).ok_or(Refusal::Grazing)?;
                let way = dot4(t, axpy(*after, -1.0, *before));
                tangents.push(axpy([0.0; 4], if way < 0.0 { -1.0 } else { 1.0 }, t));
            }
            let along = |f: &dyn Fn(Z) -> V| -> (Vec<V>, Vec<V>) {
                line.iter()
                    .zip(&tangents)
                    .map(|(z, t)| {
                        let (a, b) = (f(axpy(*z, DIFFERENCE, *t)), f(axpy(*z, -DIFFERENCE, *t)));
                        (f(*z), mul(sub(a, b), 0.5 / DIFFERENCE))
                    })
                    .unzip()
            };
            let (pos, vel) = along(&|z| self.world(z));
            let place = |end: usize| -> Option<(Vec<V>, Vec<V>)> {
                match holds.get(end) {
                    Some(Hold::Edge(k)) => Some(along(&|z| {
                        let [s, t] = self.place(z, end, *k);
                        [s, t, 0.0]
                    })),
                    _ => None,
                }
            };
            let places = [place(0), place(1)];
            // each span at its quarters: on both surfaces
            let mut worst = 0.0f64;
            let mut more = Vec::new();
            for i in 0..line.len() - 1 {
                let span = |v: &(Vec<V>, Vec<V>), u: f64| -> Option<V> {
                    let h = knots.get(i + 1)? - knots.get(i)?;
                    Some(hermite_at(
                        v.0.get(i)?,
                        v.1.get(i)?,
                        v.0.get(i + 1)?,
                        v.1.get(i + 1)?,
                        h,
                        u,
                    ))
                };
                let space = (pos.clone(), vel.clone());
                let mut off = 0.0f64;
                for u in [0.25, 0.5, 0.75] {
                    let x = span(&space, u).ok_or(Refusal::Fit)?;
                    for (end, (hold, place)) in holds.iter().zip(&places).enumerate() {
                        let e = if let (Hold::Edge(k), Some(place)) = (hold, place) {
                            let q = span(place, u).ok_or(Refusal::Fit)?;
                            let (a, d, l, _) = self.edge(*k);
                            norm(sub(self.moves.at(add(a, mul(d, q[0] * l)), q[1]), x))
                        } else {
                            let t = if end == 0 { 0.0 } else { 1.0 };
                            dot(self.n, sub(self.moves.back(x, t), self.corner(0))).abs()
                        };
                        off = off.max(e);
                    }
                }
                if !off.is_finite() {
                    return Err(Refusal::Fit);
                }
                worst = worst.max(off);
                if off > self.tolerance {
                    more.push(i);
                }
            }
            if more.is_empty() {
                let flat = |v: &Option<(Vec<V>, Vec<V>)>| -> Option<Fit<2>> {
                    let (p, d) = v.as_ref()?;
                    let two = |v: &[V]| v.iter().map(|p| [p[0], p[1]]).collect::<Vec<_>>();
                    hermite(&knots, &two(p), &two(d))
                };
                return Ok(Crease {
                    holds,
                    nodes,
                    curve: hermite(&knots, &pos, &vel).ok_or(Refusal::Fit)?,
                    places: [flat(&places[0]), flat(&places[1])],
                    error: worst,
                });
            }
            let mut finer = Vec::new();
            for (i, z) in line.iter().enumerate() {
                finer.push(*z);
                if more.contains(&i) {
                    let next = *line.get(i + 1).ok_or(Refusal::Fit)?;
                    let chord = axpy(next, -1.0, *z);
                    let mid = axpy(*z, 0.5, chord);
                    finer.push(
                        self.newton(mid, holds, &|q| Some(dot4(chord, axpy(q, -1.0, mid))))
                            .ok_or(Refusal::Fit)?,
                    );
                }
            }
            line = finer;
        }
    }
}
