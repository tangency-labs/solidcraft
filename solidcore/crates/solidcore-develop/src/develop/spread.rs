//! Laying a triangulated face that curves both ways flat, with the stretch spread as evenly as it
//! goes. Such a face has no flat of its own size, so this one is a compromise and says how much of
//! one ([`Spread::stretch`]).
//!
//! The flat minimises the symmetric Dirichlet energy: the area-weighted sum over the triangles of
//! `s1^2 + s2^2 + 1/s1^2 + 1/s2^2`, `s1` and `s2` the triangle's largest and smallest length ratio
//! (flat over face). It is least at 1 and 1, grows alike for stretching and shrinking, and has no
//! bound where a triangle folds over, so a flat that starts without folds keeps none. A face that
//! does lie flat comes out at its own size.
//!
//! Each step solves the reweighted quadratic problem of Rabinovich, Poranne, Panozzo and
//! Sorkine-Hornung, "Scalable Locally Injective Mappings" (ACM Transactions on Graphics, 2017), by
//! conjugate gradients, and goes along it as far as the energy falls and no triangle turns over.
// Every vertex index is below the vertex count, checked where a mesh comes in ([`spread`], [`disc`]), and
// every other index runs over a fixed size or the length of the row it reads.
#![allow(clippy::indexing_slicing)]
#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing comparisons, kept as written

use crate::math::{det, Vec3};

/// Why a mesh was not laid flat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpreadFailure {
    /// No triangle, an index out of range, or a coordinate that is not finite.
    Input,
    /// A triangle of the face without area.
    Degenerate,
    /// A mesh without an outline, in several pieces, or touching itself at a vertex.
    NoOutline,
    /// A direction with no part along the face.
    Direction,
    /// The chart to start from folds over at a triangle, or gives it no area.
    Folded,
}

/// A mesh laid flat.
#[derive(Clone, Debug)]
pub struct Spread {
    /// The flat place of each vertex.
    pub flat: Vec<[f64; 2]>,
    /// Each triangle's largest and smallest length ratio, flat over face: 1.02 is 2 % longer.
    pub stretch: Vec<[f64; 2]>,
    /// The flat's area over the face's.
    pub area: f64,
}

/// The steps after which the flat is taken as it is, and the relative fall of the energy below which
/// it is settled.
const STEPS: usize = 200;
const SETTLED: f64 = 1e-10;

/// A triangle: its corners, area, and the derivatives of the corners' linear functions along two
/// unit directions of its plane.
struct Tri {
    v: [usize; 3],
    area: f64,
    grad: [[f64; 2]; 3],
}

impl Tri {
    /// The triangle of side lengths `s`, from the first corner to the second and on round.
    fn new(v: [usize; 3], s: [f64; 3]) -> Result<Tri, SpreadFailure> {
        let long = s[0];
        let along = (s[0] * s[0] + s[2] * s[2] - s[1] * s[1]) / (2.0 * long);
        let across = (s[2] * s[2] - along * along).max(0.0).sqrt();
        let area = 0.5 * long * across;
        let shortest = across / long.max(s[2]);
        if !(area.is_finite() && shortest > 1e-9) {
            return Err(SpreadFailure::Degenerate);
        }
        // Corners at (0, 0), (long, 0) and (along, across).
        let b = [1.0 / long, -along / (long * across)];
        let c = [0.0, 1.0 / across];
        Ok(Tri {
            v,
            area,
            grad: [[-b[0] - c[0], -b[1] - c[1]], b, c],
        })
    }

    /// The map's derivative on the triangle, by rows x and y.
    fn jacobian(&self, at: &[[f64; 2]]) -> [[f64; 2]; 2] {
        let mut j = [[0.0; 2]; 2];
        for (v, g) in self.v.iter().zip(&self.grad) {
            for r in 0..2 {
                j[r][0] += at[*v][r] * g[0];
                j[r][1] += at[*v][r] * g[1];
            }
        }
        j
    }
}

fn length(v: [f64; 2]) -> f64 {
    det::hypot(v[0], v[1])
}

/// The signed area ratio of a derivative.
fn area_of(j: [[f64; 2]; 2]) -> f64 {
    j[0][0] * j[1][1] - j[0][1] * j[1][0]
}

/// The largest and smallest length ratio of a derivative that does not fold, and the rotation
/// nearest to it.
fn ratios(j: [[f64; 2]; 2]) -> ([f64; 2], [f64; 2]) {
    // The derivative is a turn and scaling (e, f) plus a mirrored one (g, h).
    let (e, f) = (0.5 * (j[0][0] + j[1][1]), 0.5 * (j[1][0] - j[0][1]));
    let (g, h) = (0.5 * (j[0][0] - j[1][1]), 0.5 * (j[1][0] + j[0][1]));
    let (q, r) = (det::hypot(e, f), det::hypot(g, h));
    ([q + r, area_of(j) / (q + r)], [e / q, f / q])
}

/// The energy per area of a derivative; without bound where it folds.
fn energy_of(j: [[f64; 2]; 2]) -> f64 {
    let d = area_of(j);
    if d > 0.0 {
        let n = j[0][0] * j[0][0] + j[0][1] * j[0][1] + j[1][0] * j[1][0] + j[1][1] * j[1][1];
        n * (1.0 + 1.0 / (d * d))
    } else {
        f64::INFINITY
    }
}

fn energy(tris: &[Tri], at: &[[f64; 2]]) -> f64 {
    tris.iter()
        .map(|t| t.area * energy_of(t.jacobian(at)))
        .sum()
}

/// The quadratic problem of one step: per triangle the symmetric weight and the rotation it draws to.
struct Step<'a> {
    tris: &'a [Tri],
    weight: Vec<[f64; 3]>,
    /// Keeps the flat's place, which the energy leaves open.
    hold: f64,
}

impl<'a> Step<'a> {
    /// The step at `at`, and the downhill direction there (minus the gradient).
    fn new(tris: &'a [Tri], at: &[[f64; 2]], hold: f64) -> (Step<'a>, Vec<[f64; 2]>) {
        let mut weight = Vec::with_capacity(tris.len());
        let mut down = vec![[0.0; 2]; at.len()];
        for t in tris {
            let j = t.jacobian(at);
            let ([s1, s2], [c, s]) = ratios(j);
            // d/ds (s^2 + s^-2) = 2 (s - s^-3), over 2 (s - 1): (s + 1)(s^2 + 1) / s^3.
            let w = |x: f64| (x + 1.0) * (x * x + 1.0) / (x * x * x);
            let (w1, w2) = (w(s1), w(s2));
            // j = (u1 s1 u1' + u2 s2 u2') rot: the symmetric part is (s1 + s2)/2 I + (s1 - s2)/2 M,
            // so any function of it is the same with the function's values.
            let sym = [
                j[0][0] * c - j[0][1] * s,
                j[0][0] * s + j[0][1] * c,
                j[1][0] * s + j[1][1] * c,
            ];
            let gap = s1 - s2;
            let m = if gap > 1e-12 * s1 {
                [(sym[0] - sym[2]) / gap, 2.0 * sym[1] / gap]
            } else {
                [0.0, 0.0]
            };
            let of = |a: f64, b: f64| {
                let (mid, half) = (0.5 * (a + b), 0.5 * (a - b));
                [mid + half * m[0], half * m[1], mid - half * m[0]]
            };
            weight.push(of(w1, w2).map(|x| x * t.area));
            // The gradient: 2 (s - s^-3) along each axis, times the rotation.
            let g = of(
                2.0 * (s1 - 1.0 / (s1 * s1 * s1)),
                2.0 * (s2 - 1.0 / (s2 * s2 * s2)),
            );
            let turn = [[c, -s], [s, c]];
            let dj = [0, 1].map(|k| {
                [
                    g[0] * turn[0][k] + g[1] * turn[1][k],
                    g[1] * turn[0][k] + g[2] * turn[1][k],
                ]
            });
            for (v, h) in t.v.iter().zip(&t.grad) {
                for r in 0..2 {
                    down[*v][r] -= t.area * (dj[0][r] * h[0] + dj[1][r] * h[1]);
                }
            }
        }
        (Step { tris, weight, hold }, down)
    }

    /// The quadratic form's matrix times `x`.
    fn times(&self, x: &[[f64; 2]], out: &mut [[f64; 2]]) {
        for (o, x) in out.iter_mut().zip(x) {
            *o = [self.hold * x[0], self.hold * x[1]];
        }
        for (t, w) in self.tris.iter().zip(&self.weight) {
            let j = t.jacobian(x);
            let k = [0, 1].map(|c| {
                [
                    w[0] * j[0][c] + w[1] * j[1][c],
                    w[1] * j[0][c] + w[2] * j[1][c],
                ]
            });
            for (v, h) in t.v.iter().zip(&t.grad) {
                for r in 0..2 {
                    out[*v][r] += 2.0 * (k[0][r] * h[0] + k[1][r] * h[1]);
                }
            }
        }
    }

    /// The solution for the right side `b` by conjugate gradients, each vertex scaled by its own
    /// 2 x 2 block.
    fn solve(&self, b: &[[f64; 2]]) -> Vec<[f64; 2]> {
        let mut own = vec![[self.hold, 0.0, self.hold]; b.len()];
        for (t, w) in self.tris.iter().zip(&self.weight) {
            for (v, h) in t.v.iter().zip(&t.grad) {
                let n = 2.0 * (h[0] * h[0] + h[1] * h[1]);
                for k in 0..3 {
                    own[*v][k] += n * w[k];
                }
            }
        }
        let scaled = |r: &[[f64; 2]]| -> Vec<[f64; 2]> {
            let one = |([a, b, c], [x, y]): (&[f64; 3], &[f64; 2])| {
                let d = a * c - b * b;
                [(c * x - b * y) / d, (a * y - b * x) / d]
            };
            own.iter().zip(r).map(one).collect()
        };
        let dot = |a: &[[f64; 2]], b: &[[f64; 2]]| {
            a.iter()
                .zip(b)
                .map(|(a, b)| a[0] * b[0] + a[1] * b[1])
                .sum::<f64>()
        };
        let mut x = vec![[0.0; 2]; b.len()];
        let mut r = b.to_vec();
        let mut z = scaled(&r);
        let mut p = z.clone();
        let mut q = x.clone();
        let mut rz = dot(&r, &z);
        let first = rz;
        for _ in 0..(20 + 4 * b.len()).min(4000) {
            if !(rz > first * 1e-4) {
                break;
            }
            self.times(&p, &mut q);
            let pq = dot(&p, &q);
            if !(pq > 0.0) {
                break;
            }
            let a = rz / pq;
            for i in 0..b.len() {
                for k in 0..2 {
                    x[i][k] += a * p[i][k];
                    r[i][k] -= a * q[i][k];
                }
            }
            z = scaled(&r);
            let next = dot(&r, &z);
            let along = next / rz;
            rz = next;
            for (p, z) in p.iter_mut().zip(&z) {
                *p = [z[0] + along * p[0], z[1] + along * p[1]];
            }
        }
        x
    }
}

/// How far along `way` the first triangle loses its area (at most `most`).
fn first_fold(tris: &[Tri], at: &[[f64; 2]], way: &[[f64; 2]], most: f64) -> f64 {
    let mut free = most;
    for t in tris {
        let (j, d) = (t.jacobian(at), t.jacobian(way));
        // area_of(j + x d) = a x^2 + b x + c, with c > 0.
        let (a, c) = (area_of(d), area_of(j));
        let b = j[0][0] * d[1][1] + j[1][1] * d[0][0] - j[0][1] * d[1][0] - j[1][0] * d[0][1];
        let under = b * b - 4.0 * a * c;
        if under < 0.0 {
            continue;
        }
        // The smallest root above 0, in the form that does not cancel.
        let q = if b < 0.0 {
            -b + under.sqrt()
        } else {
            -b - under.sqrt()
        };
        for root in [2.0 * c / q, q / (2.0 * a)] {
            if root > 0.0 && root < free {
                free = root;
            }
        }
    }
    free
}

/// A face's `triangles` laid flat, `sides` their side lengths on the face (from the first corner to the
/// second and on round), from the chart `start` of its vertices
/// (such as their surface parameters): each triangle of the chart must turn left, as it does seen
/// from the side the flat is seen from.
///
/// The flat has the chart's middle at its own; turning and moving it is the caller's.
///
/// # Errors
/// [`SpreadFailure`].
pub fn spread(
    sides: &[[f64; 3]],
    triangles: &[[usize; 3]],
    start: &[[f64; 2]],
) -> Result<Spread, SpreadFailure> {
    let finite = sides
        .iter()
        .flatten()
        .chain(start.iter().flatten())
        .all(|x| x.is_finite());
    if !finite
        || triangles.is_empty()
        || sides.len() != triangles.len()
        || triangles.iter().flatten().any(|v| *v >= start.len())
    {
        return Err(SpreadFailure::Input);
    }
    let tris = triangles
        .iter()
        .zip(sides)
        .map(|(t, s)| Tri::new(*t, *s))
        .collect::<Result<Vec<_>, _>>()?;
    // A chart at the face's scale: one factor per chart direction, from the area-weighted mean
    // lengths.
    let mut at = start.to_vec();
    let whole: f64 = tris.iter().map(|t| t.area).sum();
    for k in 0..2 {
        let mean = tris
            .iter()
            .map(|t| t.area * length(t.jacobian(&at)[k]))
            .sum::<f64>()
            / whole;
        if !(mean.is_finite() && mean > 0.0) {
            return Err(SpreadFailure::Folded);
        }
        for p in &mut at {
            p[k] /= mean;
        }
    }
    if tris.iter().any(|t| !(area_of(t.jacobian(&at)) > 0.0)) {
        return Err(SpreadFailure::Folded);
    }
    let mut now = energy(&tris, &at);
    for _ in 0..STEPS {
        // Far less than any triangle's own weight, so it only holds the place.
        let (step, down) = Step::new(&tris, &at, 1e-9);
        let way = step.solve(&down);
        let fall: f64 = way
            .iter()
            .zip(&down)
            .map(|(a, b)| a[0] * b[0] + a[1] * b[1])
            .sum();
        if !(fall > 0.0) {
            break;
        }
        let mut far = (0.9 * first_fold(&tris, &at, &way, 2.0)).min(1.0);
        let mut next = None;
        for _ in 0..40 {
            let tried: Vec<_> = at
                .iter()
                .zip(&way)
                .map(|(p, w)| [p[0] + far * w[0], p[1] + far * w[1]])
                .collect();
            let e = energy(&tris, &tried);
            if e <= now - 1e-4 * far * fall {
                next = Some((tried, e));
                break;
            }
            far *= 0.5;
        }
        let Some((tried, e)) = next else { break };
        let settled = now - e <= SETTLED * now;
        (at, now) = (tried, e);
        if settled {
            break;
        }
    }
    let stretch = tris.iter().map(|t| ratios(t.jacobian(&at)).0).collect();
    let laid: f64 = tris.iter().map(|t| t.area * area_of(t.jacobian(&at))).sum();
    Ok(Spread {
        flat: at,
        stretch,
        area: laid / whole,
    })
}

/// A chart to start [`spread`] from, for any face mesh with one outline and any holes: the outline
/// on a circle by its lengths and every other vertex in the middle of its neighbours, which never
/// folds (W. T. Tutte, "How to Draw a Graph", 1963). A hole is held open by a vertex of its own.
///
/// # Errors
/// [`SpreadFailure::Input`] for bad indices, [`SpreadFailure::NoOutline`] for a mesh that is closed,
/// in several pieces or touches itself at a vertex.
pub fn disc(points: &[[f64; 3]], triangles: &[[usize; 3]]) -> Result<Vec<[f64; 2]>, SpreadFailure> {
    if triangles.is_empty() || triangles.iter().flatten().any(|v| *v >= points.len()) {
        return Err(SpreadFailure::Input);
    }
    let loops = outlines(points.len(), triangles).ok_or(SpreadFailure::NoOutline)?;
    let gap = |a: usize, b: usize| {
        let (p, q) = (points[a], points[b]);
        Vec3::new(p[0] - q[0], p[1] - q[1], p[2] - q[2]).length()
    };
    let long = |l: &Vec<usize>| -> f64 {
        l.iter()
            .zip(l.iter().cycle().skip(1))
            .map(|(a, b)| gap(*a, *b))
            .sum()
    };
    let outer = (0..loops.len())
        .max_by(|a, b| long(&loops[*a]).total_cmp(&long(&loops[*b])))
        .ok_or(SpreadFailure::NoOutline)?;
    // Each vertex's neighbours, a hole's own vertex joined to its rim.
    let mut near = vec![Vec::new(); points.len() + loops.len()];
    for t in triangles {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            near[a].push(b);
            near[b].push(a);
        }
    }
    for (i, l) in loops.iter().enumerate().filter(|(i, _)| *i != outer) {
        for v in l {
            near[points.len() + i].push(*v);
            near[*v].push(points.len() + i);
        }
    }
    let mut at = vec![[0.0; 2]; near.len()];
    let mut fixed = vec![false; near.len()];
    let rim = &loops[outer];
    let whole = long(rim);
    let mut run = 0.0;
    for (a, b) in rim.iter().zip(rim.iter().cycle().skip(1)) {
        let angle = std::f64::consts::TAU * run / whole;
        let (sin, cos) = det::sin_cos(angle);
        at[*a] = [cos, sin];
        fixed[*a] = true;
        run += gap(*a, *b);
    }
    // One system for both coordinates: degree x own - sum of the neighbours = 0, by conjugate
    // gradients from the fixed rim.
    let residual = |at: &[[f64; 2]]| -> Vec<[f64; 2]> {
        near.iter()
            .enumerate()
            .map(|(i, n)| {
                if fixed[i] {
                    return [0.0; 2];
                }
                let mut r = [0.0; 2];
                for v in n {
                    r[0] += at[*v][0] - at[i][0];
                    r[1] += at[*v][1] - at[i][1];
                }
                r
            })
            .collect()
    };
    let dot = |a: &[[f64; 2]], b: &[[f64; 2]]| {
        a.iter()
            .zip(b)
            .map(|(a, b)| a[0] * b[0] + a[1] * b[1])
            .sum::<f64>()
    };
    let scaled = |r: &[[f64; 2]]| -> Vec<[f64; 2]> {
        r.iter()
            .zip(&near)
            .map(|(r, n)| {
                let d = n.len().max(1) as f64;
                [r[0] / d, r[1] / d]
            })
            .collect()
    };
    let mut r = residual(&at);
    let mut z = scaled(&r);
    let mut p = z.clone();
    let mut rz = dot(&r, &z);
    let first = rz;
    for _ in 0..(50 + 4 * near.len()).min(20_000) {
        if !(rz > first * 1e-26) {
            break;
        }
        let q = residual(&p);
        let pq = -dot(&p, &q);
        if !(pq > 0.0) {
            break;
        }
        let a = rz / pq;
        for i in 0..at.len() {
            for k in 0..2 {
                at[i][k] += a * p[i][k];
                r[i][k] += a * q[i][k];
            }
        }
        z = scaled(&r);
        let next = dot(&r, &z);
        let along = next / rz;
        rz = next;
        for (p, z) in p.iter_mut().zip(&z) {
            *p = [z[0] + along * p[0], z[1] + along * p[1]];
        }
    }
    at.truncate(points.len());
    Ok(at)
}

/// The loops of a mesh's open sides, each running with its triangles on the left; `None` for a mesh
/// that is not one piece with an outline, every vertex once on it.
pub(crate) fn outlines(count: usize, triangles: &[[usize; 3]]) -> Option<Vec<Vec<usize>>> {
    let mut sides = std::collections::BTreeSet::new();
    let mut root: Vec<usize> = (0..count).collect();
    let find = |root: &mut Vec<usize>, mut v: usize| {
        while root[v] != v {
            root[v] = root[root[v]];
            v = root[v];
        }
        v
    };
    for t in triangles {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            if a == b || !sides.insert((a, b)) {
                return None;
            }
            let (a, b) = (find(&mut root, a), find(&mut root, b));
            root[a] = b;
        }
    }
    let piece = find(&mut root, triangles.first()?[0]);
    if triangles.iter().any(|t| find(&mut root, t[0]) != piece) {
        return None;
    }
    let mut next = std::collections::BTreeMap::new();
    for (a, b) in &sides {
        if !sides.contains(&(*b, *a)) && next.insert(*a, *b).is_some() {
            return None;
        }
    }
    // One piece with h holes on a disc: vertices - sides + triangles = 1 - h.
    let vertices = triangles
        .iter()
        .flatten()
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    let edges = (sides.len() + next.len()) / 2;
    let mut loops = Vec::new();
    while let Some((&start, _)) = next.iter().next() {
        let mut l = Vec::new();
        let mut v = start;
        while let Some(n) = next.remove(&v) {
            l.push(v);
            v = n;
        }
        if v != start {
            return None;
        }
        loops.push(l);
    }
    (!loops.is_empty() && vertices + triangles.len() + loops.len() == edges + 2).then_some(loops)
}
