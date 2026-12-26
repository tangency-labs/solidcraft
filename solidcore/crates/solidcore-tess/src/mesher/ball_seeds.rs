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
use solidcore::math::det;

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

/// Most points a face is measured at to tell a ball: past them it is taken for none, and seeded
/// like any other face.
const MOST_MEASURED: usize = 40_000;

/// How much farther than at [`stations`] a surface of even weights can be off a ball between them:
/// the Lebesgue constant of Chebyshev interpolation, `1 + 2/π ln n`, once for each parameter, at
/// the most points a piece is measured at (51 for degree 25).
const BETWEEN: f64 = 12.3;

/// The largest of a surface's weights over its smallest, `None` where one is not positive.
fn weights(s: &EvalSurface) -> Option<f64> {
    let ctrl = match s {
        EvalSurface::Plane { .. } => return None,
        EvalSurface::Nurbs { ctrl, .. } => ctrl,
        EvalSurface::Revolved { profile, .. } => &profile.ctrl,
    };
    let (low, high) = ctrl.iter().fold((f64::INFINITY, 0.0f64), |(low, high), h| (low.min(h[3]), high.max(h[3])));
    (low > 0.0 && high.is_finite()).then(|| high / low)
}

/// Where along each parameter to measure `s` over `bbox` so that no part of it can leave a ball
/// unseen, `None` for a plane. A spline is one rational piece between two knots, of some degree
/// `p`: its squared distance from a point, less the radius squared and times its weight squared, is
/// a polynomial of degree `2p` there, which is zero everywhere if it is at `2p + 1` points. The
/// angle of a turned profile gives the same in the angle's sine and cosine: five points, in each
/// quarter turn. The points are Chebyshev's, so that what is small at them stays small between.
fn stations(s: &EvalSurface, bbox: [(f64, f64); 2]) -> Option<[Vec<f64>; 2]> {
    let period = super::uv::domain(s).period;
    let along = |d: usize, knots: &[f64], degree: usize| {
        let &(from, to) = bbox.get(d)?;
        // The knots inside the face, those of the turns either side of a closed surface's too.
        let turns = period.get(d).copied().flatten().map_or_else(|| vec![0.0], |p| vec![-p, 0.0, p]);
        let mut cuts = vec![from, to];
        cuts.extend(turns.iter().flat_map(|t| knots.iter().map(move |k| k + t)).filter(|k| *k > from && *k < to));
        cuts.sort_by(f64::total_cmp);
        cuts.dedup();
        measured(&cuts, 2 * degree + 1)
    };
    let angle = |d: usize| {
        let &(from, to) = bbox.get(d)?;
        let quarters = ((to - from) / std::f64::consts::FRAC_PI_2).ceil().max(1.0);
        if !(quarters < MOST_MEASURED as f64) {
            return None;
        }
        let cuts: Vec<f64> = (0..=quarters as usize).map(|k| from + (to - from) * k as f64 / quarters).collect();
        measured(&cuts, 5)
    };
    match s {
        EvalSurface::Plane { .. } => None,
        EvalSurface::Nurbs { knots: [ku, kv], degree: [pu, pv], .. } => Some([along(0, ku, *pu)?, along(1, kv, *pv)?]),
        EvalSurface::Revolved { profile, swap: false, .. } => Some([along(0, &profile.knots, profile.degree)?, angle(1)?]),
        EvalSurface::Revolved { profile, swap: true, .. } => Some([angle(0)?, along(1, &profile.knots, profile.degree)?]),
    }
}

/// `n` Chebyshev points between each two of `cuts`; `None` past [`MOST_MEASURED`].
fn measured(cuts: &[f64], n: usize) -> Option<Vec<f64>> {
    if cuts.len().saturating_mul(n) > MOST_MEASURED {
        return None;
    }
    let part = |k: usize| 0.5 - 0.5 * det::cos(std::f64::consts::PI * (k as f64 + 0.5) / n as f64);
    Some(cuts.iter().zip(cuts.iter().skip(1)).flat_map(|(a, b)| (0..n).map(move |k| a + (b - a) * part(k))).collect())
}

/// The ball `s` is a part of over `bbox`, `None` where it is none, or is not proved one: the centre
/// each of a few sampled normals points to is one point, and every piece of the surface is a radius
/// from it. A surface that leaves the ball anywhere is none, however small a part of it does: its
/// triangles there would be measured from the wrong surface and never come near it. What is
/// measured at the [`stations`] bounds what lies between them: `w² (|S - c|² - r²)` is at most
/// [`BETWEEN`] times its largest value there, so the surface is off the ball by at most that times
/// the square of its weights' ratio. That must be next to nothing beside the chord `tol`.
pub(super) fn ball(s: &EvalSurface, bbox: [(f64, f64); 2], tol: f64) -> Option<Ball> {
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
    if !(r.is_finite() && r != 0.0 && samples.iter().all(|(p, n)| (*p - *n * r).dist(centre) <= near)) {
        return None;
    }
    let ball = Ball { centre, radius: r.abs() };
    let [us, vs] = stations(s, bbox)?;
    if us.len().saturating_mul(vs.len()) > MOST_MEASURED {
        return None;
    }
    let most = near.min(0.02 * tol / (BETWEEN * det::powi(weights(s)?, 2)));
    let on = |u: f64, v: f64| s.derivs(u, v).map(crate::vec::k3).is_some_and(|(p, _, _)| ball.off(p) <= most);
    us.iter().all(|u| vs.iter().all(|v| on(*u, *v))).then_some(ball)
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
