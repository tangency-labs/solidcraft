//! Points the relief's shape does not need taken out. The face was meshed fine wherever the image
//! has a slope, but a level top, an even slope and a straight wall are as true with a few large
//! triangles. A point goes by being drawn along one of its sides into the point at the other end,
//! which takes its triangles; it goes only if the surface then still passes within the tolerance
//! of it and of every point taken out before it there. So however many go, each point of the mesh
//! as it was lies within the tolerance of the mesh that is left, and the points left are its own.
//! Nor may a triangle lean from the surface's direction at those points by more than a little: a
//! soft slope in large facets shows long before it is off by the tolerance.
//!
//! The order is by quadric error (Garland and Heckbert, "Surface Simplification Using Quadric
//! Error Metrics", SIGGRAPH 1997): the point whose going moves the surface least goes first.

#![allow(clippy::neg_cmp_op_on_partial_ord)] // `!(x > y)`: a NaN must take the refusing branch

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use crate::det;
use crate::simplify::nearest::closest_on_triangle;
use crate::vec_geom::Vec3Geom as _;
use cad_values::Vec3;

/// How far the surface left may lie from a point taken out, as a share of the resolution: what the
/// mesh of a curved face may lie off it.
const TOLERANCE: f64 = 0.05;

/// How far a triangle may lean from the surface at a point it touches or answers for (degrees),
/// where the mesh as it was is smooth: two that meet there then turn by at most twice this, which
/// keeps a soft slope looking soft.
const LEAN: f64 = 1.0;

/// Where the mesh as it was is rougher, as along a wall's foot, how many times farther than its
/// own triangles did a triangle may lean there: enough to run straight along a wall whose
/// triangles zigzagged, not enough for a splinter across it.
const ROUGHER: f64 = 1.5;

/// The farthest a triangle may lean, however rough the mesh was (degrees): always to the side the
/// surface faces.
const MOST_LEAN: f64 = 85.0;

/// The narrowest a triangle may become: its height over its longest side (0.87 in an equilateral
/// one). Beside a narrower one, as narrow as that.
const NARROWEST: f64 = 0.02;

/// How much a short side is preferred to a long one between points that move the surface as
/// little: the share of the tolerance, squared, that a millimetre of side weighs.
const SHORT_FIRST: f64 = 1e-4;

/// The summed squared distances to planes, each by its triangle's area: the upper half of a
/// symmetric 4 × 4 matrix, row by row.
#[derive(Clone, Copy, Default)]
struct Quadric([f64; 10]);

impl Quadric {
    fn of(a: Vec3, b: Vec3, c: Vec3) -> Quadric {
        let n = (b - a).cross(c - a);
        let l = n.len();
        if !(l > 0.0) {
            return Quadric::default();
        }
        let (u, area) = (n * (1.0 / l), l / 2.0);
        let d = -u.dot(a);
        let v = [u.x, u.y, u.z, d];
        Quadric([
            v[0] * v[0] * area,
            v[0] * v[1] * area,
            v[0] * v[2] * area,
            v[0] * v[3] * area,
            v[1] * v[1] * area,
            v[1] * v[2] * area,
            v[1] * v[3] * area,
            v[2] * v[2] * area,
            v[2] * v[3] * area,
            v[3] * v[3] * area,
        ])
    }

    fn add(&mut self, o: &Quadric) {
        for (a, b) in self.0.iter_mut().zip(&o.0) {
            *a += b;
        }
    }

    fn at(&self, p: Vec3) -> f64 {
        let q = &self.0;
        let s = q[0] * p.x * p.x
            + q[4] * p.y * p.y
            + q[7] * p.z * p.z
            + q[9]
            + 2.0
                * (q[1] * p.x * p.y
                    + q[2] * p.x * p.z
                    + q[3] * p.x
                    + q[5] * p.y * p.z
                    + q[6] * p.y
                    + q[8] * p.z);
        s.max(0.0)
    }
}

struct Thinner<'a, F> {
    /// The points before the relief moved them, and after.
    from: &'a [Vec3],
    to: &'a [Vec3],
    /// `None` for a triangle that went.
    triangles: Vec<Option<[u32; 3]>>,
    /// Each point's triangles.
    round: Vec<Vec<u32>>,
    quadrics: Vec<Quadric>,
    /// The points taken out that each triangle answers for.
    gone: Vec<Vec<u32>>,
    tolerance: f64,
    /// Each point's normal on the mesh as it was (its triangles', by their areas), and the least
    /// cosine a triangle's normal may make with it.
    normals: Vec<(Vec3, f64)>,
    /// Whether a triangle (its corners before and after the move) does not fold.
    unfolded: F,
    /// The least point coordinates: quadrics are summed from here, to lose no digits far out.
    origin: Vec3,
}

/// A point that may be taken out.
struct Going {
    v: u32,
    /// Its triangles, each with its normal before the move (as long as twice its area).
    star: Vec<(u32, [u32; 3], Vec3)>,
    /// The points beside it, in order.
    beside: Vec<u32>,
    /// The narrowest a triangle made there may be.
    narrowest: f64,
    /// It, and the points taken out that its triangles answer for.
    gone: Vec<u32>,
}

/// The corners of the triangle `t` at the points `ps`.
fn corners(ps: &[Vec3], t: [u32; 3]) -> Option<[Vec3; 3]> {
    Some([
        *ps.get(t[0] as usize)?,
        *ps.get(t[1] as usize)?,
        *ps.get(t[2] as usize)?,
    ])
}

/// A triangle's height over its longest side.
fn shape([a, b, c]: [Vec3; 3]) -> f64 {
    let n = (b - a).cross(c - a);
    let longest = [b - a, c - b, a - c]
        .iter()
        .map(|s| (*s).dot(*s))
        .fold(0.0, f64::max);
    if longest > 0.0 {
        n.len() / longest
    } else {
        0.0
    }
}

impl<F: Fn([Vec3; 3], [Vec3; 3]) -> bool> Thinner<'_, F> {
    fn star(&self, v: u32) -> impl Iterator<Item = (u32, [u32; 3])> + '_ {
        self.round
            .get(v as usize)
            .into_iter()
            .flatten()
            .filter_map(|&t| Some((t, (*self.triangles.get(t as usize)?)?)))
    }

    fn neighbours(&self, v: u32) -> Vec<u32> {
        let mut out: Vec<u32> = self
            .star(v)
            .flat_map(|(_, t)| t)
            .filter(|&i| i != v)
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// What drawing `v` into each point beside it would move the surface by, with that point.
    fn targets(&self, v: u32) -> Vec<(f64, u32)> {
        let (Some(&p), Some(q)) = (self.to.get(v as usize), self.quadrics.get(v as usize)) else {
            return Vec::new();
        };
        let short = SHORT_FIRST * self.tolerance * self.tolerance;
        self.neighbours(v)
            .into_iter()
            .filter_map(|w| {
                let o = *self.to.get(w as usize)?;
                Some((q.at(o - self.origin) + short * (o - p).len2(), w))
            })
            .collect()
    }

    /// Whether a triangle of unit normal `u` leans little enough from the surface at point `i`.
    fn leans(&self, i: u32, u: Vec3) -> bool {
        self.normals
            .get(i as usize)
            .is_some_and(|(n, least)| (*n).dot(u) >= *least)
    }

    /// What [`Thinner::draw`] needs of `v`, whichever point it is drawn into.
    fn going(&self, v: u32) -> Option<Going> {
        let mut g = Going {
            v,
            star: Vec::new(),
            beside: self.neighbours(v),
            narrowest: NARROWEST,
            gone: vec![v],
        };
        for (id, t) in self.star(v) {
            let [a, b, c] = corners(self.from, t)?;
            g.narrowest = g.narrowest.min(shape(corners(self.to, t)?));
            g.gone.extend(self.gone.get(id as usize)?);
            g.star.push((id, t, (b - a).cross(c - a)));
        }
        Some(g)
    }

    /// Draws the point `g` into `w` if the surface stays true; `false` (and nothing changed) if not.
    fn draw(&mut self, g: &Going, w: u32) -> bool {
        let Going {
            v,
            star,
            beside,
            narrowest,
            gone,
        } = g;
        let v = *v;
        let mut kept: Vec<(u32, [u32; 3], [Vec3; 3], Vec3)> = Vec::with_capacity(star.len());
        for &(id, t, n) in star {
            if t.contains(&w) {
                continue;
            }
            let new = t.map(|i| if i == v { w } else { i });
            let (Some(flat), Some(up)) = (corners(self.from, new), corners(self.to, new)) else {
                return false;
            };
            // It faces as the one it takes the place of did before the move, leans little, is no
            // splinter, and does not fold.
            let square = |[a, b, c]: [Vec3; 3]| (b - a).cross(c - a);
            let m = square(flat);
            if !(n.dot(m) > 1e-6 * (n.dot(n) * m.dot(m)).sqrt()) {
                return false;
            }
            let Some(u) = square(up).normalized() else {
                return false;
            };
            if !new.iter().all(|&i| self.leans(i, u))
                || shape(up) < *narrowest
                || !(self.unfolded)(flat, up)
            {
                return false;
            }
            kept.push((id, new, up, u));
        }
        // The two points share only the two points across their side: else the surface would
        // meet itself.
        let others = self.neighbours(w);
        if beside
            .iter()
            .filter(|i| others.binary_search(i).is_ok())
            .count()
            != 2
        {
            return false;
        }
        // `v`, and every point taken out there before, against the triangles that would be left.
        let within = self.tolerance * self.tolerance;
        let mut answers: Vec<(u32, usize)> = Vec::with_capacity(gone.len());
        for &i in gone {
            let Some(&p) = self.to.get(i as usize) else {
                return false;
            };
            let mut best = (f64::INFINITY, 0usize);
            for (k, (_, _, [a, b, c], _)) in kept.iter().enumerate() {
                let q = closest_on_triangle(p, *a, *b, *c);
                let d = (q - p).len2();
                if d < best.0 {
                    best = (d, k);
                }
                if d <= 1e-12 * within {
                    break;
                }
            }
            if !(best.0 <= within) || !kept.get(best.1).is_some_and(|k| self.leans(i, k.3)) {
                return false;
            }
            answers.push((i, best.1));
        }
        for &(id, t, _) in star {
            if let Some(g) = self.gone.get_mut(id as usize) {
                g.clear();
            }
            if t.contains(&w) {
                if let Some(s) = self.triangles.get_mut(id as usize) {
                    *s = None;
                }
                for i in t {
                    if let Some(r) = self.round.get_mut(i as usize) {
                        r.retain(|&u| u != id);
                    }
                }
            }
        }
        for &(id, t, _, _) in &kept {
            if let Some(s) = self.triangles.get_mut(id as usize) {
                *s = Some(t);
            }
            if let Some(r) = self.round.get_mut(w as usize) {
                r.push(id);
            }
        }
        for (i, k) in answers {
            if let Some(g) = kept
                .get(k)
                .and_then(|(id, _, _, _)| self.gone.get_mut(*id as usize))
            {
                g.push(i);
            }
        }
        if let Some(r) = self.round.get_mut(v as usize) {
            r.clear();
        }
        let q = self.quadrics.get(v as usize).copied().unwrap_or_default();
        if let Some(s) = self.quadrics.get_mut(w as usize) {
            s.add(&q);
        }
        true
    }
}

/// Takes the points the moved surface `to` does not need out of the triangles `on` (one flag per
/// triangle; `from`: the points before the move), and returns the triangles left, in their order.
/// Every point taken out lies within [`TOLERANCE`] of `resolution` of them. A point on any other
/// triangle stays, and one that `may_go` refuses; no triangle is made that `unfolded` (given its
/// corners before and after the move) refuses. Once `stop` says so, no more points go: the
/// triangles are returned as far as they got.
pub fn thin(
    from: &[Vec3],
    to: &[Vec3],
    triangles: &[[u32; 3]],
    on: &[bool],
    resolution: f64,
    may_go: impl Fn(usize) -> bool,
    unfolded: impl Fn([Vec3; 3], [Vec3; 3]) -> bool,
    stop: impl Fn() -> bool,
) -> Vec<[u32; 3]> {
    let far = Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
    let mut s = Thinner {
        from,
        to,
        triangles: triangles
            .iter()
            .zip(on)
            .map(|(t, &on)| on.then_some(*t))
            .collect(),
        round: vec![Vec::new(); to.len()],
        quadrics: vec![Quadric::default(); to.len()],
        gone: vec![Vec::new(); triangles.len()],
        tolerance: TOLERANCE * resolution,
        normals: vec![(Vec3::ZERO, LEAN.to_radians()); to.len()],
        unfolded,
        origin: to.iter().fold(far, |m, p| {
            Vec3::new(m.x.min(p.x), m.y.min(p.y), m.z.min(p.z))
        }),
    };
    let mut free: Vec<bool> = (0..to.len()).map(may_go).collect();
    for (i, (t, &on)) in (0u32..).zip(triangles.iter().zip(on)) {
        let square = corners(to, *t).map(|[a, b, c]| {
            (
                (b - a).cross(c - a),
                Quadric::of(a - s.origin, b - s.origin, c - s.origin),
            )
        });
        for v in t.map(|v| v as usize) {
            if !on {
                if let Some(f) = free.get_mut(v) {
                    *f = false;
                }
                continue;
            }
            if let Some(r) = s.round.get_mut(v) {
                r.push(i);
            }
            if let (Some((n, q)), Some(normal), Some(quadric)) =
                (&square, s.normals.get_mut(v), s.quadrics.get_mut(v))
            {
                normal.0 += *n;
                quadric.add(q);
            }
        }
    }
    // How far the mesh as it was leans from each point's normal, and so how far it may now.
    for n in &mut s.normals {
        n.0 = n.0.normalized().unwrap_or(n.0);
    }
    for (t, _) in triangles.iter().zip(on).filter(|(_, on)| **on) {
        let Some(u) = corners(to, *t).and_then(|[a, b, c]| (b - a).cross(c - a).normalized())
        else {
            continue;
        };
        for v in t {
            if let Some(n) = s.normals.get_mut(*v as usize) {
                n.1 = n.1.max(ROUGHER * det::acos(n.0.dot(u).clamp(-1.0, 1.0)));
            }
        }
    }
    for n in &mut s.normals {
        n.1 = det::cos(n.1.min(MOST_LEAN.to_radians()));
    }
    // A point whose triangles do not go once round it stays too.
    for (v, f) in (0u32..).zip(&mut free) {
        let n = s.round.get(v as usize).map_or(0, Vec::len);
        *f = *f && n >= 3 && s.neighbours(v).len() == n;
    }

    // The cheapest first; an entry whose point's neighbours changed since (its `turn` moved on)
    // is passed over for the newer one.
    let cheapest = |s: &Thinner<'_, _>, v: u32| {
        s.targets(v)
            .into_iter()
            .map(|(cost, _)| cost)
            .min_by(f64::total_cmp)
            .map(f64::to_bits)
    };
    let mut turn = vec![0u32; to.len()];
    let mut next: BinaryHeap<Reverse<(u64, u32, u32)>> = (0u32..)
        .zip(&free)
        .filter(|(_, f)| **f)
        .filter_map(|(v, _)| Some(Reverse((cheapest(&s, v)?, v, 0))))
        .collect();
    // Asked to stop, the caller drops what is left.
    while let Some(Reverse((_, v, when))) = next.pop() {
        if stop() {
            break;
        }
        if turn.get(v as usize) != Some(&when) {
            continue;
        }
        let mut targets = s.targets(v);
        targets.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let Some(going) = s.going(v) else { continue };
        if !targets.iter().any(|&(_, w)| s.draw(&going, w)) {
            continue;
        }
        for (_, w) in targets {
            if !free.get(w as usize).copied().unwrap_or(false) {
                continue;
            }
            if let (Some(t), Some(cost)) = (turn.get_mut(w as usize), cheapest(&s, w)) {
                *t += 1;
                next.push(Reverse((cost, w, *t)));
            }
        }
    }
    triangles
        .iter()
        .zip(&s.triangles)
        .zip(on)
        .filter_map(|((t, left), &on)| if on { *left } else { Some(*t) })
        .collect()
}

/// The points `triangles` use, in their order, and the triangles on them.
#[must_use]
pub fn used(positions: &[Vec3], triangles: &[[u32; 3]]) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let mut place: Vec<Option<u32>> = vec![None; positions.len()];
    for v in triangles.iter().flatten() {
        if let Some(p) = place.get_mut(*v as usize) {
            *p = Some(0);
        }
    }
    let mut left = Vec::new();
    for (p, at) in positions
        .iter()
        .zip(&mut place)
        .filter(|(_, at)| at.is_some())
    {
        *at = u32::try_from(left.len()).ok();
        left.push(*p);
    }
    let at = |v: u32| place.get(v as usize).copied().flatten();
    let triangles = triangles
        .iter()
        .filter_map(|t| Some([at(t[0])?, at(t[1])?, at(t[2])?]))
        .collect();
    (left, triangles)
}
