//! The mesh path's seeds of a ball's face ([`super::Purpose::Mesh`]): points in rings of latitude,
//! about equilateral at the side the chord tolerance asks for.
//!
//! The lattice every other face takes ([`super::mesh_seeds`]) is a face's side apart, which is up
//! to twice the chord's side and never under a quarter of the body's longest: right for a surface
//! straight one way, where long triangles are exact. A ball bends alike both ways, so its lattice
//! was refined over and over, at the middles of its triangles, to several times the triangles the
//! chord needs, and those crowded its seam, whose sides then split round after round with the
//! whole face planned again each time.
//!
//! Only the seeds differ: the refinement and the shaping still check every triangle after.

use solidcore::Vec3;
use solidcore::eval::plan::EvalSurface;

use crate::vec::VecExt as _;

/// The circumradius of the widest triangle between two rows of points a side apart, the rows
/// `√3/2` of a side apart, over the side: where the two rows' points face each other, half the
/// diagonal of a rectangle of 1 by `√3/2`.
const WIDEST: f64 = 0.661_437_827_766_147_6;
/// The part of the chord's side the seeds take, for the rows' and columns' rounding.
const ROOM: f64 = 0.95;
/// How much the side may grow per mm away from a pole's ring, whose sides are shorter.
const GROWTH: f64 = 0.5;
/// How near a boundary node a seed may lie, over the side there.
const GAP: f64 = 0.5;
/// Samples of a row's or the column's length.
const SAMPLES: usize = 512;
/// Most seeds of one face (as [`super::cdt`]'s lattice).
const MAX_SEEDS: f64 = 200_000.0;

/// A ball: a surface at one distance from one point.
#[derive(Clone, Copy, Debug)]
pub(super) struct Ball {
    centre: Vec3,
    radius: f64,
}

impl Ball {
    /// How far `p` lies off the ball.
    pub(super) fn off(&self, p: Vec3) -> f64 {
        (p.dist(self.centre) - self.radius).abs()
    }

    /// How far the flat triangle of three points on the ball lies off it at its circumcentre, its
    /// deepest point, where that is inside it; 0 where it is not, and the middle of its longest
    /// side is deepest.
    pub(super) fn depth(&self, a: Vec3, b: Vec3, c: Vec3) -> f64 {
        let acute = [(a, b, c), (b, c, a), (c, a, b)].iter().all(|(o, p, q)| (*p - *o).dot(*q - *o) > 0.0);
        let n = (b - a).cross(c - a);
        if !acute || !(n.len() > 0.0) {
            return 0.0;
        }
        self.radius - (a - self.centre).dot(n).abs() / n.len()
    }
}

/// The ball `s` is a part of over `bbox`, `None` where it is none: the centre each sampled normal
/// points to is one point, a radius from every sample.
pub(super) fn ball(s: &EvalSurface, bbox: [(f64, f64); 2]) -> Option<Ball> {
    const GRID: usize = 5;
    let mut samples: Vec<(Vec3, Vec3)> = Vec::new();
    for i in 0..GRID {
        for j in 0..GRID {
            let at = |(a, b): (f64, f64), k: usize| a + (b - a) * (k as f64 + 0.5) / GRID as f64;
            let (p, su, sv) = crate::vec::k3(s.derivs(at(bbox[0], i), at(bbox[1], j))?);
            samples.push((p, su.cross(sv).normalized()?));
        }
    }
    let &(p, n) = samples.first()?;
    let &(q, m) = samples.iter().max_by(|a, b| a.0.dist(p).total_cmp(&b.0.dist(p)))?;
    let turn = (m - n).len();
    if !(turn > 1e-3) {
        return None;
    }
    // Signed: the normal may point inward.
    let r = (q - p).dot(m - n) / (turn * turn);
    let centre = p - n * r;
    let near = 1e-7 * r.abs();
    (r.is_finite() && r != 0.0 && samples.iter().all(|(p, n)| (*p - *n * r).dist(centre) <= near)).then_some(Ball { centre, radius: r.abs() })
}

/// `n` steps of equal weight along `[from, to]`, `weight` a parameter's (mm, or sides, per unit):
/// the running total at [`SAMPLES`] steps.
fn running(from: f64, to: f64, weight: &dyn Fn(f64) -> Option<f64>) -> Option<Vec<f64>> {
    let step = (to - from) / SAMPLES as f64;
    let mut total = Vec::with_capacity(SAMPLES);
    let mut sum = 0.0;
    for i in 0..SAMPLES {
        let w = weight(from + step * (i as f64 + 0.5))?;
        if !(w.is_finite() && w >= 0.0) {
            return None;
        }
        sum += w * step;
        total.push(sum);
    }
    Some(total)
}

/// The parameter in `[from, to]` where [`running`]'s total reaches `want`.
fn reached(total: &[f64], from: f64, to: f64, want: f64) -> f64 {
    let k = total.partition_point(|t| *t < want);
    let before = k.checked_sub(1).and_then(|i| total.get(i)).copied().unwrap_or(0.0);
    let here = total.get(k).copied().unwrap_or(before);
    let part = if here > before { (want - before) / (here - before) } else { 0.0 };
    from + (to - from) * (k as f64 + part) / SAMPLES as f64
}

/// The seeds of `s`, the ball `ball`, over `bbox`, inside the loops `polys` (even-odd) and clear of the boundary
/// nodes `fixed`, where the chord `tol` asks for a side under the face's `h`;
/// `None` otherwise. `rings`: each pole's ring on the face, as the pole, the ring's radius and its
/// longest side: the seeds grow from that side up to the chord's.
#[allow(clippy::too_many_arguments)]
pub(super) fn seeds(
    s: &EvalSurface,
    ball: &Ball,
    bbox: [(f64, f64); 2],
    h: f64,
    tol: f64,
    polys: &[&[[f64; 2]]],
    fixed: &[Vec3],
    rings: &[(Vec3, f64, f64)],
) -> Option<Vec<[f64; 2]>> {
    let r = ball.radius;
    // A triangle of circumradius c sags c²/2r off the ball.
    let side = ROOM * (2.0 * r * tol).sqrt() / WIDEST;
    if !(side < h && side < 0.5 * r) {
        return None;
    }
    let [(u0, u1), (v0, v1)] = bbox;
    let point = |u: f64, v: f64| s.derivs(u, v).map(crate::vec::k3);
    let local = |p: Vec3| {
        rings
            .iter()
            .map(|(pole, radius, ring)| ring + GROWTH * (p.dist(*pole) - radius).max(0.0))
            .fold(side, f64::min)
    };
    let middle = 0.5 * (u0 + u1);
    // Rows, from the ring round a pole at either end of the face to the other.
    let inside = |p: Vec3| rings.iter().all(|(pole, radius, _)| p.dist(*pole) > *radius);
    let rows = running(v0, v1, &|v| {
        let (p, _, sv) = point(middle, v)?;
        Some(if inside(p) { sv.len() / (0.75f64.sqrt() * local(p)) } else { 0.0 })
    })?;
    let count = rows.last()?.round().max(1.0);
    if !(count < MAX_SEEDS) {
        return None;
    }
    let every = rows.last()? / count;
    // The boundary nodes by cell of a grid a side wide.
    let cell = |p: Vec3| [p.x, p.y, p.z].map(|x| (x / side).floor() as i64);
    let mut nodes: crate::hash::BitsMap<[i64; 3], Vec<Vec3>> = crate::hash::BitsMap::default();
    for p in fixed {
        nodes.entry(cell(*p)).or_default().push(*p);
    }
    let clear = |p: Vec3, gap: f64| {
        let [x, y, z] = cell(p);
        !(-1..=1).any(|i| {
            (-1..=1).any(|j| {
                (-1..=1).any(|k| nodes.get(&[x + i, y + j, z + k]).is_some_and(|ps| ps.iter().any(|o| o.dist(p) < gap)))
            })
        })
    };
    let mut out: Vec<[f64; 2]> = Vec::new();
    let mut crossings: Vec<f64> = Vec::new();
    for j in 1..count as usize {
        let v = reached(&rows, v0, v1, every * j as f64);
        // The runs of the row inside the face.
        crossings.clear();
        for poly in polys {
            for (a, b) in poly.iter().zip(poly.iter().cycle().skip(1)) {
                if (a[1] > v) != (b[1] > v) {
                    crossings.push(a[0] + (v - a[1]) * (b[0] - a[0]) / (b[1] - a[1]));
                }
            }
        }
        crossings.sort_by(f64::total_cmp);
        for &[a, b] in crossings.as_chunks::<2>().0 {
            // On a row the ball's speed is one speed where u is its angle; a rational row's is not.
            let length = running(a, b, &|u| point(u, v).map(|d| d.1.len()))?;
            let side = local(point(0.5 * (a + b), v)?.0);
            let total = *length.last()?;
            let n = (total / side).round();
            if !(n >= 1.0) {
                continue;
            }
            if !(out.len() as f64 + n < MAX_SEEDS) {
                return None;
            }
            let shift = if j % 2 == 1 { 0.5 } else { 0.0 };
            for i in 0..n as usize {
                let at = i as f64 + shift;
                if at == 0.0 {
                    continue;
                }
                let u = reached(&length, a, b, total * at / n);
                if clear(point(u, v)?.0, GAP * side) {
                    out.push([u, v]);
                }
            }
        }
    }
    Some(out)
}
