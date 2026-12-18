//! The region a polygon sweeps in its own plane under [`Moves`] that keep it there (turns about
//! axes square to the plane, slides along it): as pieces whose union is the region, each a
//! closed loop of straight segments and fitted cubic Béziers, counter-clockwise.
//!
//! Every point the polygon passes over lies in it where it starts or is crossed by one of its
//! edges, so the region is the polygon at its start with what each edge sweeps. The motion is
//! cut into intervals short enough that an edge's sweep over one covers no point twice
//! ([`TURN_PER_INTERVAL`]). Over an interval an edge `a + s (b − a)` sweeps the patch
//! `(s, t) ↦ M(t)(a + s (b − a))`. Its Jacobian `e × v` (`e` the edge, `v` the velocity) is
//! linear in `s`, so it vanishes at most at one `s*(t)`: the edge's point where the motion runs
//! along it, whose path is the envelope of the edge's line. Where `s*` lies off the edge, the
//! patch is one piece, bounded by the edge at both times and its ends' paths; where it lies on
//! it, two, split along the envelope. The intervals are cut again where `s*` enters or leaves
//! the edge (at an end, where `e × v` changes sign).
//!
//! The ends' paths and the envelopes are transcendental (trochoids), so they are fitted:
//! cubic Hermite pieces through exact points with their tangents (by central differences),
//! each piece halved until the exact point at its middle and quarters lies within the
//! tolerance of it at the same time. The largest distance measured is returned.
//!
//! Upstream: none (not in SMLib).
//!
//! Deviations: no upstream counterpart.

use super::moves::Moves;
use super::{cross, dot, norm, sub, Motion, Refusal, V};

/// The most turn, radians, one interval of the motion makes (summed over its turning steps):
/// short enough that an edge's sweep over it is one-to-one away from its envelope.
const TURN_PER_INTERVAL: f64 = core::f64::consts::PI / 12.0;
/// The fewest intervals.
const LEAST_INTERVALS: usize = 8;
/// The most intervals.
const MOST_INTERVALS: usize = 4096;
/// Samples of an edge's `e × v` at its ends over one interval, before each sign change is
/// bisected.
const SIGN_SAMPLES: usize = 16;
/// Bisections of a sign change, and the deepest a fitted piece is halved.
const BISECTIONS: usize = 60;
const DEEPEST: usize = 40;

/// The shortest segment a piece keeps (a profile's segments must have ends apart).
const SHORTEST: f64 = 1e-9;

type P2 = [f64; 2];

/// A segment of a piece's loop in the plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    /// From the first point to the second.
    Line(P2, P2),
    /// A cubic Bézier through its four control points.
    Cubic([P2; 4]),
}

impl Seg {
    fn reversed(self) -> Seg {
        match self {
            Seg::Line(a, b) => Seg::Line(b, a),
            Seg::Cubic([a, b, c, d]) => Seg::Cubic([d, c, b, a]),
        }
    }
    fn start(&self) -> P2 {
        match self {
            Seg::Line(a, _) | Seg::Cubic([a, _, _, _]) => *a,
        }
    }
}

/// The swept region's pieces and the largest distance measured between a fitted curve and the
/// exact path it stands for.
#[derive(Clone, Debug)]
pub struct Region {
    /// Closed loops, counter-clockwise in the plane's `(x, y)`.
    pub pieces: Vec<Vec<Seg>>,
    /// The largest distance measured.
    pub error: f64,
}

/// The plane the polygon lies in: its origin and two unit axes square to each other.
#[derive(Clone, Copy, Debug)]
pub struct Plane {
    /// The origin.
    pub origin: V,
    /// The unit x axis.
    pub x: V,
    /// The unit y axis.
    pub y: V,
}

impl Plane {
    fn lift(&self, q: P2) -> V {
        let mut p = self.origin;
        for k in 0..3 {
            if let (Some(pk), Some(xk), Some(yk)) = (p.get_mut(k), self.x.get(k), self.y.get(k)) {
                *pk += q[0] * xk + q[1] * yk;
            }
        }
        p
    }
    fn flat(&self, p: V) -> P2 {
        let d = sub(p, self.origin);
        [dot(d, self.x), dot(d, self.y)]
    }
    fn flat_vector(&self, v: V) -> P2 {
        [dot(v, self.x), dot(v, self.y)]
    }
}

fn cross2(a: P2, b: P2) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn lerp2(a: P2, b: P2, s: f64) -> P2 {
    [a[0] + (b[0] - a[0]) * s, a[1] + (b[1] - a[1]) * s]
}

fn dist2(a: P2, b: P2) -> f64 {
    norm([a[0] - b[0], a[1] - b[1], 0.0])
}

/// Whether `moves` keeps the plane with normal `n` on itself: every turn about an axis along
/// `n`, every slide square to it, and no screw rises.
fn keeps_plane(moves: &Moves, n: V) -> bool {
    let along = |a: V| norm(cross(a, n)) <= 1e-12 * norm(a);
    moves.steps.iter().all(|m| match *m {
        Motion::Slide { by } => dot(by, n).abs() <= 1e-12 * norm(by),
        Motion::Turn { axis, .. } => along(axis),
        Motion::Screw { axis, rise, .. } => along(axis) && rise == 0.0,
    })
}

/// The motion as seen in the plane.
struct Flat<'a> {
    moves: &'a Moves,
    plane: Plane,
}

impl Flat<'_> {
    fn at(&self, q: P2, t: f64) -> P2 {
        self.plane.flat(self.moves.at(self.plane.lift(q), t))
    }
    fn at_with_velocity(&self, q: P2, t: f64) -> (P2, P2) {
        let (p, v) = self.moves.at_with_velocity(self.plane.lift(q), t);
        (self.plane.flat(p), self.plane.flat_vector(v))
    }
    /// `e × v` at the edge's ends at `t`.
    fn jacobians(&self, a: P2, b: P2, t: f64) -> [f64; 2] {
        let (pa, va) = self.at_with_velocity(a, t);
        let (pb, vb) = self.at_with_velocity(b, t);
        let e = [pb[0] - pa[0], pb[1] - pa[1]];
        [cross2(e, va), cross2(e, vb)]
    }
    /// The envelope's fraction along the edge at `t`, `None` off it.
    fn envelope(&self, a: P2, b: P2, t: f64) -> Option<f64> {
        let [ja, jb] = self.jacobians(a, b, t);
        if (ja > 0.0) == (jb > 0.0) || ja == jb {
            return None;
        }
        Some(ja / (ja - jb))
    }
}

/// The curve `f` over `[t0, t1]` as cubic Hermite pieces through its exact points, their
/// tangents by central differences, each halved until it lies within `tolerance` of `f` at its
/// middle and quarters (at the same parameter). The pieces and the largest distance measured.
fn fitted(f: &impl Fn(f64) -> P2, t0: f64, t1: f64, tolerance: f64) -> Option<(Vec<Seg>, f64)> {
    // central differences inside the curve's interval; one-sided (second order) at its ends,
    // where the curve may not run on
    let derivative = |t: f64, span: f64| -> P2 {
        let h = 1e-6 * span;
        let d = |p: P2, q: P2, r: P2, k: f64| {
            [
                (p[0] - q[0] * 4.0 + r[0] * 3.0) * k,
                (p[1] - q[1] * 4.0 + r[1] * 3.0) * k,
            ]
        };
        if t - h < t0 {
            // forward: (−3 f(t) + 4 f(t + h) − f(t + 2h)) / 2h
            let (a, b, c) = (f(t + 2.0 * h), f(t + h), f(t));
            return d(a, b, c, -1.0 / (2.0 * h));
        }
        if t + h > t1 {
            // backward: (3 f(t) − 4 f(t − h) + f(t − 2h)) / 2h
            let (a, b, c) = (f(t - 2.0 * h), f(t - h), f(t));
            return d(a, b, c, 1.0 / (2.0 * h));
        }
        let (p, q) = (f(t + h), f(t - h));
        [(p[0] - q[0]) / (2.0 * h), (p[1] - q[1]) / (2.0 * h)]
    };
    let mut out = Vec::new();
    let mut worst = 0.0f64;
    // spans to do, last first
    let mut todo: Vec<(f64, f64, usize)> = (0..4_i32)
        .rev()
        .map(|k| {
            let (a, b) = (f64::from(k) / 4.0, f64::from(k + 1) / 4.0);
            (t0 + (t1 - t0) * a, t0 + (t1 - t0) * b, 0)
        })
        .collect();
    while let Some((a, b, depth)) = todo.pop() {
        let span = b - a;
        let (p0, p3) = (f(a), f(b));
        let (d0, d3) = (derivative(a, span), derivative(b, span));
        let bez = [
            p0,
            [p0[0] + d0[0] * span / 3.0, p0[1] + d0[1] * span / 3.0],
            [p3[0] - d3[0] * span / 3.0, p3[1] - d3[1] * span / 3.0],
            p3,
        ];
        let mut far = 0.0f64;
        for u in [0.25, 0.5, 0.75] {
            far = far.max(dist2(bezier(&bez, u), f(a + span * u)));
        }
        if far > tolerance && depth < DEEPEST {
            let m = 0.5 * (a + b);
            todo.push((m, b, depth + 1));
            todo.push((a, m, depth + 1));
            continue;
        }
        if far > tolerance {
            return None;
        }
        worst = worst.max(far);
        out.push(Seg::Cubic(bez));
    }
    Some((out, worst))
}

fn bezier(b: &[P2; 4], u: f64) -> P2 {
    let v = 1.0 - u;
    let w = [v * v * v, 3.0 * v * v * u, 3.0 * v * u * u, u * u * u];
    let mut p = [0.0; 2];
    for (wk, bk) in w.iter().zip(b) {
        p[0] += wk * bk[0];
        p[1] += wk * bk[1];
    }
    p
}

/// The times in `(t0, t1)` where `g` changes sign, bisected, in order.
fn sign_changes(g: &impl Fn(f64) -> f64, t0: f64, t1: f64) -> Vec<f64> {
    let mut out = Vec::new();
    #[allow(clippy::cast_precision_loss)]
    let at = |k: usize| t0 + (t1 - t0) * k as f64 / SIGN_SAMPLES as f64;
    let mut prev = g(t0);
    for k in 1..=SIGN_SAMPLES {
        let (a, b) = (at(k - 1), at(k));
        let now = g(b);
        if prev != 0.0 && now != 0.0 && (prev > 0.0) != (now > 0.0) {
            let (mut lo, mut hi) = (a, b);
            for _ in 0..BISECTIONS {
                let m = 0.5 * (lo + hi);
                if (g(m) > 0.0) == (prev > 0.0) {
                    lo = m;
                } else {
                    hi = m;
                }
            }
            out.push(0.5 * (lo + hi));
        }
        prev = now;
    }
    out
}

/// A loop's signed area by its segments' control polygons (exact for lines; for a Bézier, the
/// area under its control polygon, which has its sign wherever the loop is not a sliver).
fn signed_area(lp: &[Seg]) -> f64 {
    let mut s = 0.0;
    for seg in lp {
        let pts: Vec<P2> = match seg {
            Seg::Line(a, b) => vec![*a, *b],
            Seg::Cubic(c) => c.to_vec(),
        };
        for w in pts.windows(2) {
            if let [a, b] = w {
                s += cross2(*a, *b);
            }
        }
    }
    0.5 * s
}

/// The region `polygon` (corners in `plane`'s `(x, y)`, in order round it) sweeps in its plane
/// under `moves`, as pieces (module docs), fitted to `tolerance`.
///
/// # Errors
/// [`Refusal::Motion`] for a motion that does not keep the plane on itself or a curve that does
/// not fit; [`Refusal::SurfaceKind`] for fewer than three corners.
pub fn region(
    moves: &Moves,
    plane: Plane,
    polygon: &[P2],
    tolerance: f64,
) -> Result<Region, Refusal> {
    let moves = moves.checked()?;
    let n = cross(plane.x, plane.y);
    if polygon.len() < 3 || !keeps_plane(&moves, n) {
        return Err(if polygon.len() < 3 {
            Refusal::SurfaceKind
        } else {
            Refusal::Motion
        });
    }
    let flat = Flat {
        moves: &moves,
        plane,
    };
    let turning: f64 = moves
        .steps
        .iter()
        .map(|m| match *m {
            Motion::Turn { angle, .. } | Motion::Screw { angle, .. } => angle.abs(),
            Motion::Slide { .. } => 0.0,
        })
        .sum();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // bounded below
    let count =
        ((turning / TURN_PER_INTERVAL).ceil() as usize).clamp(LEAST_INTERVALS, MOST_INTERVALS);
    let mut out = Region {
        pieces: Vec::new(),
        error: 0.0,
    };
    // a convex polygon: one loop per stretch of the motion, its outline
    if convex(polygon) {
        let polygon = counter_clockwise(polygon);
        for k in 0..count {
            #[allow(clippy::cast_precision_loss)]
            let (t0, t1) = (k as f64 / count as f64, (k + 1) as f64 / count as f64);
            // cut where any corner's side changes on either of its edges
            let mut cuts = vec![t0, t1];
            for (i, a) in polygon.iter().enumerate() {
                let b = *polygon
                    .get((i + 1) % polygon.len())
                    .ok_or(Refusal::SurfaceKind)?;
                for end in 0..2 {
                    let g = |t: f64| flat.jacobians(*a, b, t).get(end).copied().unwrap_or(0.0);
                    cuts.extend(sign_changes(&g, t0, t1));
                }
            }
            cuts.sort_by(f64::total_cmp);
            for w in cuts.windows(2) {
                let [s0, s1] = [
                    *w.first().ok_or(Refusal::Motion)?,
                    *w.get(1).ok_or(Refusal::Motion)?,
                ];
                if s1 - s0 <= 0.0 {
                    continue;
                }
                outline(&flat, &polygon, s0, s1, tolerance, &mut out)?;
            }
        }
        return Ok(out);
    }
    // the polygon where it starts and where it ends
    for t in [0.0, 1.0] {
        let corners: Vec<P2> = polygon.iter().map(|q| flat.at(*q, t)).collect();
        let lp: Vec<Seg> = corners
            .iter()
            .zip(corners.iter().cycle().skip(1))
            .map(|(a, b)| Seg::Line(*a, *b))
            .collect();
        push_oriented(&mut out.pieces, lp, tolerance);
    }
    for (i, a) in polygon.iter().enumerate() {
        let b = *polygon
            .get((i + 1) % polygon.len())
            .ok_or(Refusal::SurfaceKind)?;
        let a = *a;
        for k in 0..count {
            #[allow(clippy::cast_precision_loss)]
            let (t0, t1) = (k as f64 / count as f64, (k + 1) as f64 / count as f64);
            // cut where the envelope enters or leaves the edge
            let mut cuts = vec![t0];
            for end in 0..2 {
                let g = |t: f64| flat.jacobians(a, b, t).get(end).copied().unwrap_or(0.0);
                cuts.extend(sign_changes(&g, t0, t1));
            }
            cuts.push(t1);
            cuts.sort_by(f64::total_cmp);
            for w in cuts.windows(2) {
                let [s0, s1] = [
                    *w.first().ok_or(Refusal::Motion)?,
                    *w.get(1).ok_or(Refusal::Motion)?,
                ];
                if s1 - s0 <= 0.0 {
                    continue;
                }
                patch(&flat, a, b, s0, s1, tolerance, &mut out)?;
            }
        }
    }
    Ok(out)
}

/// Whether the polygon turns one way at every corner.
fn convex(polygon: &[P2]) -> bool {
    let n = polygon.len();
    let mut sign = 0.0f64;
    for i in 0..n {
        let (Some(a), Some(b), Some(c)) = (
            polygon.get(i),
            polygon.get((i + 1) % n),
            polygon.get((i + 2) % n),
        ) else {
            return false;
        };
        let z = cross2([b[0] - a[0], b[1] - a[1]], [c[0] - b[0], c[1] - b[1]]);
        if z == 0.0 {
            continue;
        }
        if sign == 0.0 {
            sign = z.signum();
        } else if z.signum() != sign {
            return false;
        }
    }
    sign != 0.0
}

/// The polygon's corners counter-clockwise.
fn counter_clockwise(polygon: &[P2]) -> Vec<P2> {
    let mut area = 0.0;
    for (i, a) in polygon.iter().enumerate() {
        if let Some(b) = polygon.get((i + 1) % polygon.len()) {
            area += cross2(*a, *b);
        }
    }
    if area >= 0.0 {
        polygon.to_vec()
    } else {
        polygon.iter().rev().copied().collect()
    }
}

/// The outline of what the convex, counter-clockwise `polygon` sweeps over `[t0, t1]` (on which
/// no corner's side changes), added to `out` as one loop: round the polygon, each edge moving
/// into the polygon (`e × v > 0` at both ends) where it is at `t0`, each moving out of it where
/// it is at `t1`, an edge whose ends move either way at `t0` to its envelope, the envelope's path
/// and on at `t1` (or back); and between two edges that take a corner at different times, the
/// corner's path between them.
fn outline(
    flat: &Flat<'_>,
    polygon: &[P2],
    t0: f64,
    t1: f64,
    tolerance: f64,
    out: &mut Region,
) -> Result<(), Refusal> {
    let tm = 0.5 * (t0 + t1);
    let n = polygon.len();
    let mut lp: Vec<Seg> = Vec::new();
    // the time each edge takes its start corner and its end corner
    let mut times: Vec<[f64; 2]> = Vec::with_capacity(n);
    for i in 0..n {
        let (a, b) = (
            *polygon.get(i).ok_or(Refusal::SurfaceKind)?,
            *polygon.get((i + 1) % n).ok_or(Refusal::SurfaceKind)?,
        );
        let [ja, jb] = flat.jacobians(a, b, tm);
        let at = |j: f64| if j < 0.0 { t1 } else { t0 };
        times.push([at(ja), at(jb)]);
    }
    for i in 0..n {
        let (a, b) = (
            *polygon.get(i).ok_or(Refusal::SurfaceKind)?,
            *polygon.get((i + 1) % n).ok_or(Refusal::SurfaceKind)?,
        );
        let [ta, tb] = *times.get(i).ok_or(Refusal::SurfaceKind)?;
        if ta == tb {
            lp.push(Seg::Line(flat.at(a, ta), flat.at(b, tb)));
        } else {
            let env = |t: f64| {
                let [ja, jb] = flat.jacobians(a, b, t);
                let s = if ja == jb {
                    0.5
                } else {
                    (ja / (ja - jb)).clamp(0.0, 1.0)
                };
                flat.at(lerp2(a, b, s), t)
            };
            lp.push(Seg::Line(flat.at(a, ta), env(ta)));
            let (ce, ee) = fitted(&env, t0, t1, tolerance).ok_or(Refusal::Motion)?;
            out.error = out.error.max(ee);
            if ta < tb {
                lp.extend(ce);
            } else {
                lp.extend(ce.iter().rev().map(|s| s.reversed()));
            }
            lp.push(Seg::Line(env(tb), flat.at(b, tb)));
        }
        // the corner b, from this edge's time to the next edge's
        let [next, _] = *times.get((i + 1) % n).ok_or(Refusal::SurfaceKind)?;
        if next != tb {
            let path = |t: f64| flat.at(b, t);
            let (cb, eb) = fitted(&path, t0, t1, tolerance).ok_or(Refusal::Motion)?;
            out.error = out.error.max(eb);
            if tb < next {
                lp.extend(cb);
            } else {
                lp.extend(cb.iter().rev().map(|s| s.reversed()));
            }
        }
    }
    push_oriented(&mut out.pieces, lp, tolerance);
    Ok(())
}

/// What the edge `a b` sweeps over `[t0, t1]` (on which its envelope is wholly on or off it),
/// added to `out` as one piece or two.
fn patch(
    flat: &Flat<'_>,
    a: P2,
    b: P2,
    t0: f64,
    t1: f64,
    tolerance: f64,
    out: &mut Region,
) -> Result<(), Refusal> {
    let path_a = |t: f64| flat.at(a, t);
    let path_b = |t: f64| flat.at(b, t);
    let (ca, ea) = fitted(&path_a, t0, t1, tolerance).ok_or(Refusal::Motion)?;
    let (cb, eb) = fitted(&path_b, t0, t1, tolerance).ok_or(Refusal::Motion)?;
    out.error = out.error.max(ea).max(eb);
    let rev = |c: &[Seg]| -> Vec<Seg> { c.iter().rev().map(|s| s.reversed()).collect() };
    let tm = 0.5 * (t0 + t1);
    let Some(_) = flat.envelope(a, b, tm) else {
        // one piece: the edge at t0, b's path, the edge at t1 back, a's path back
        let mut lp = vec![Seg::Line(path_a(t0), path_b(t0))];
        lp.extend(cb.iter().copied());
        lp.push(Seg::Line(path_b(t1), path_a(t1)));
        lp.extend(rev(&ca));
        push_oriented(&mut out.pieces, lp, tolerance);
        return Ok(());
    };
    // two pieces either side of the envelope
    // the envelope's fraction carried on to the sub-interval's ends, where it reaches the
    // edge's end (the cut there is bisected, so it may read a hair past it)
    let env = |t: f64| {
        let [ja, jb] = flat.jacobians(a, b, t);
        let s = if ja == jb {
            0.5
        } else {
            (ja / (ja - jb)).clamp(0.0, 1.0)
        };
        flat.at(lerp2(a, b, s), t)
    };
    let (ce, ee) = fitted(&env, t0, t1, tolerance).ok_or(Refusal::Motion)?;
    out.error = out.error.max(ee);
    let mut lp = vec![Seg::Line(path_a(t0), env(t0))];
    lp.extend(ce.iter().copied());
    lp.push(Seg::Line(env(t1), path_a(t1)));
    lp.extend(rev(&ca));
    push_oriented(&mut out.pieces, lp, tolerance);
    let mut lp = vec![Seg::Line(env(t0), path_b(t0))];
    lp.extend(cb.iter().copied());
    lp.push(Seg::Line(path_b(t1), env(t1)));
    lp.extend(rev(&ce));
    push_oriented(&mut out.pieces, lp, tolerance);
    Ok(())
}

/// `lp` added counter-clockwise, without its segments of no length; a loop of no area (an edge
/// that only slides along itself) is left out.
fn push_oriented(pieces: &mut Vec<Vec<Seg>>, lp: Vec<Seg>, tolerance: f64) {
    // a segment shorter than a profile takes (an envelope's end met at an edge's end) is left
    // out: the gap it leaves is far inside the loop's closure tolerance
    let lp: Vec<Seg> = lp
        .into_iter()
        .filter(|s| match s {
            Seg::Line(a, b) | Seg::Cubic([a, _, _, b]) => dist2(*a, *b) > SHORTEST,
        })
        .collect();
    let area = signed_area(&lp);
    let size = lp
        .iter()
        .map(|s| {
            let p = s.start();
            p[0].abs().max(p[1].abs())
        })
        .fold(1.0, f64::max);
    if area.abs() <= tolerance * size {
        return;
    }
    if area > 0.0 {
        pieces.push(lp);
    } else {
        pieces.push(lp.into_iter().rev().map(Seg::reversed).collect());
    }
}

/// How far the polygon's corners reach from `from`: its size, for the tolerance.
#[must_use]
pub fn reach(polygon: &[P2], from: P2) -> f64 {
    polygon.iter().map(|p| dist2(*p, from)).fold(0.0, f64::max)
}

/// A prism's section: the plane of one of its two end faces, its corners there in order, and
/// the heights along the plane's normal (`x × y`) its corners span. `faces` are the body's
/// faces, each its surface and its outer loop's corners in order. `None` unless two faces are
/// planes with one normal (the ends) and every other face is a plane along that normal (a
/// side), so that every slice square to it is the same polygon, and `moves` keeps the ends'
/// planes on themselves.
#[must_use]
pub fn prism_of(
    faces: &[(crate::eval::geometry::Surface, Vec<V>)],
    moves: &Moves,
) -> Option<(Plane, Vec<P2>, [f64; 2])> {
    use crate::eval::geometry::Surface;
    let normal = |s: &Surface| -> Option<(V, V, V)> {
        match s {
            Surface::Plane {
                origin,
                u_axis,
                v_axis,
            } => {
                let n = super::unit(cross(*u_axis, *v_axis))?;
                Some((*origin, super::unit(*u_axis)?, n))
            }
            Surface::PlaneThrough {
                origin,
                u_point,
                v_point,
            } => {
                let (u, v) = (sub(*u_point, *origin), sub(*v_point, *origin));
                Some((*origin, super::unit(u)?, super::unit(cross(u, v))?))
            }
            _ => None,
        }
    };
    let planes: Vec<(V, V, V)> = faces
        .iter()
        .map(|(s, _)| normal(s))
        .collect::<Option<_>>()?;
    // the ends: two faces whose normals are one line; every other face along it
    let along = |a: V, b: V| norm(cross(a, b)) <= 1e-9;
    let square = |a: V, b: V| dot(a, b).abs() <= 1e-9;
    let (end, &(origin, x, n)) = planes.iter().enumerate().find(|&(i, &(_, _, n))| {
        keeps_plane(moves, n)
            && planes
                .iter()
                .enumerate()
                .all(|(j, &(_, _, m))| j == i || along(m, n) || square(m, n))
            && planes.iter().filter(|&&(_, _, m)| along(m, n)).count() == 2
    })?;
    let y = cross(n, x);
    let plane = Plane { origin, x, y };
    let (_, corners) = faces.get(end)?;
    let polygon: Vec<P2> = corners.iter().map(|p| plane.flat(*p)).collect();
    let mut heights = [f64::INFINITY, f64::NEG_INFINITY];
    for (_, cs) in faces {
        for p in cs {
            let h = dot(sub(*p, origin), n);
            heights = [heights[0].min(h), heights[1].max(h)];
        }
    }
    (polygon.len() >= 3 && heights[0] < heights[1]).then_some((plane, polygon, heights))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(r: &Region) -> f64 {
        r.pieces.iter().map(|lp| signed_area(lp)).sum()
    }

    /// A square slid along x by twice its side: the pieces' areas add to more than the region's
    /// (they overlap), and every piece is counter-clockwise.
    #[test]
    fn a_slid_square_s_pieces_are_counter_clockwise() {
        let moves = Moves {
            steps: vec![Motion::Slide {
                by: [4.0, 0.0, 0.0],
            }],
        };
        let plane = Plane {
            origin: [0.0; 3],
            x: [1.0, 0.0, 0.0],
            y: [0.0, 1.0, 0.0],
        };
        let square = [[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]];
        let r = region(&moves, plane, &square, 1e-9).unwrap();
        assert!(r.pieces.iter().all(|lp| signed_area(lp) > 0.0));
        // the region is 6 × 2 = 12; the pieces cover it, overlapping
        assert!(area(&r) >= 12.0 - 1e-9, "{}", area(&r));
    }
}
