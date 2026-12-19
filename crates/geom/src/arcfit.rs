//! Arc fitting: free-form segments (conics, cubic and higher Béziers) as chains of circular
//! arcs and lines within a tolerance, tangent-continuous inside each segment (biarcs).
//!
//! Code that works on lines and arcs alone (planar booleans, the folded sheet-metal solid)
//! keeps smooth curves this way with far fewer pieces than a chord polyline of the same
//! tolerance: a biarc's error falls with the cube of its length, a chord's with the square.
//!
//! Each candidate span is checked one of two ways, as the caller asks. Sampled (`fit_arcs`, and
//! `fit_arcs_within` with `certify` off, what Certify Geometry off asks for): the span's samples
//! near the pieces and the pieces' quarter points near the span. Proved (`certify` on): a span
//! whose samples pass is then proved, so proving costs only the spans that are kept; the
//! curve's homogeneous Bernstein controls bound, over the whole span, how far it lies from each
//! arc's circle (|B - c|^2 - r^2 is a polynomial in the curve's parameter) and on which side of each
//! arc's end rays it lies, cell by cell in parameter order; the pieces are accepted only when they
//! start and end where the curve does, every cell is within the tolerance of the piece it is
//! given, and the cells take the pieces in order (`certified_cut`). The span is cut first where
//! the curve meets the biarc's joint, so most cells lie along one piece and few are needed.

use crate::prelude::*;
use cad_geom::det::DetMath;
use std::f64::consts::{PI, TAU};

use cad_values::{Loop2, Region2, Seg2, Vec2};
use solidcraft_math::MAX_BEZIER_DEGREE;

/// Most pieces one segment is fitted with.
pub const MAX_FIT_PIECES: usize = 2048;
/// Deepest subdivision of one segment.
const MAX_DEPTH: u32 = 30;
/// Samples inside each candidate span that must lie within the tolerance when the fit is sampled.
const SAMPLES: usize = 12;
/// Deepest halving of a span's parameter while proving its pieces ([`certified_cut`]).
const MAX_CELL_DEPTH: u32 = 12;

/// Distance from `p` to a line or arc segment (other segments: to their closest point).
fn dist_to(s: &Seg2, p: Vec2) -> f64 {
    match *s {
        Seg2::Line { a, b } => {
            let d = b - a;
            let l2 = d.len2();
            let t = if l2 > 1e-300 { ((p - a).dot(d) / l2).clamp(0.0, 1.0) } else { 0.0 };
            (a + d * t).dist(p)
        }
        Seg2::Arc { center, radius, start, sweep } => {
            let ang = (p - center).angle();
            let delta = if sweep >= 0.0 { (ang - start).rem_euclid(TAU) } else { (start - ang).rem_euclid(TAU) };
            if delta <= sweep.abs() { (p.dist(center) - radius).abs() } else { p.dist(s.start()).min(p.dist(s.end())) }
        }
        _ => s.point_at(s.closest_param(p)).dist(p),
    }
}

/// The two arcs (or lines) from `p0` leaving along unit `d0` to `p1` arriving along unit `d1`,
/// meeting tangentially: the tangent lines from both ends are cut at one length `d`, and the
/// arcs join at the middle of the line between the two cut points (which is `2 d` long).
fn biarc(p0: Vec2, d0: Vec2, p1: Vec2, d1: Vec2) -> Option<Vec<Seg2>> {
    let v = p1 - p0;
    let vv = v.dot(v);
    if vv < 1e-24 {
        return None;
    }
    let len = vv.sqrt();
    let chord = v / len;
    if d0.cross(chord).abs() < 1e-12 && d1.cross(chord).abs() < 1e-12 && d0.dot(chord) > 0.0 && d1.dot(chord) > 0.0 {
        return Some(vec![Seg2::Line { a: p0, b: p1 }]);
    }
    // |v − d (d0 + d1)| = 2 d, the positive root.
    let t = d0 + d1;
    let vt = v.dot(t);
    let a = 2.0 * (1.0 - d0.dot(d1));
    let d = if a < 1e-12 {
        if vt <= 1e-12 * len {
            return None;
        }
        vv / (2.0 * vt)
    } else {
        (-vt + (vt * vt + a * vv).max(0.0).sqrt()) / a
    };
    if !(d.is_finite() && d > 0.0) {
        return None;
    }
    let j = ((p0 + d0 * d) + (p1 - d1 * d)) * 0.5;
    let mut out = Vec::with_capacity(2);
    if j.dist(p0) > 1e-12 {
        out.push(arc_from(p0, d0, j)?);
    }
    if j.dist(p1) > 1e-12 {
        out.push(arc_from(p1, -d1, j)?.reversed());
    }
    (!out.is_empty()).then_some(out)
}

/// The arc leaving `p` along unit `d` that ends at `q` (a line when `q` lies straight ahead).
fn arc_from(p: Vec2, d: Vec2, q: Vec2) -> Option<Seg2> {
    let c = q - p;
    let cc = c.dot(c);
    let n = d.perp();
    let h = n.dot(c);
    // Sagitta of the arc over the chord: a line when the bulge is negligible.
    if h.abs() * cc.sqrt() < 1e-12 * cc || (cc / (2.0 * h)).abs() > 1e7 {
        return (d.dot(c) > 0.0).then_some(Seg2::Line { a: p, b: q });
    }
    let r = cc / (2.0 * h);
    let center = p + n * r;
    let start = (p - center).angle();
    let mut sweep = (q - center).angle() - start;
    if r > 0.0 {
        while sweep <= 0.0 {
            sweep += TAU;
        }
    } else {
        while sweep >= 0.0 {
            sweep -= TAU;
        }
    }
    (sweep.is_finite() && sweep.abs() <= TAU).then_some(Seg2::Arc { center, radius: r.abs(), start, sweep })
}

/// `s` moved to start exactly at `p` (an arc keeps its centre; `p` is within a rounding error).
fn with_start(s: Seg2, p: Vec2) -> Seg2 {
    match s {
        Seg2::Line { b, .. } => Seg2::Line { a: p, b },
        other => other,
    }
}

/// `s` moved to end exactly at `p`.
fn with_end(s: Seg2, p: Vec2) -> Seg2 {
    match s {
        Seg2::Line { a, .. } => Seg2::Line { a, b: p },
        other => other,
    }
}

/// Arcs and lines fitted to a profile segment ([`Seg2`]).
pub trait Seg2ArcFit {
    /// A straight line or a circular arc (what [`Seg2::fit_arcs`] produces).
    fn is_line_or_arc(&self) -> bool;
    /// Lines and circular arcs that follow the segment within `tol` (mm), in order, the first
    /// starting at the segment's start and the last ending at its end; consecutive pieces share
    /// their end points and tangents. Lines and arcs come back unchanged. `None` when the
    /// segment is not finite or would need more than [`MAX_FIT_PIECES`] pieces. Checked by sampling
    /// ([`Seg2ArcFit::fit_arcs_within`] with `certify` off).
    fn fit_arcs(&self, tol: f64) -> Option<Vec<Seg2>>;
    /// [`Seg2ArcFit::fit_arcs`] with at most `cap` pieces, or with no limit for `None` (a fit that
    /// must never be refused for its size, a weld along a long, wiggly sketch spline), each span
    /// proved within `tol` when `certify` is on (Certify Geometry: the kernel's rigor is
    /// certified) and sampled when it is off. `None` comes back only for a segment that is not
    /// finite, cannot be fitted at all, or needs more than `cap` pieces.
    fn fit_arcs_within(&self, tol: f64, cap: Option<usize>, certify: bool) -> Option<Vec<Seg2>>;
}

impl Seg2ArcFit for Seg2 {
    fn is_line_or_arc(&self) -> bool {
        matches!(self, Seg2::Line { .. } | Seg2::Arc { .. })
    }
    fn fit_arcs(&self, tol: f64) -> Option<Vec<Seg2>> {
        self.fit_arcs_within(tol, Some(MAX_FIT_PIECES), false)
    }
    fn fit_arcs_within(&self, tol: f64, cap: Option<usize>, certify: bool) -> Option<Vec<Seg2>> {
        if self.is_line_or_arc() {
            return Some(vec![*self]);
        }
        if !(tol.is_finite() && tol > 0.0) {
            return None;
        }
        let tol = tol.max(1e-9);
        let mut out: Vec<Seg2> = Vec::new();
        // Spans still to fit; the last pushed is fitted first, so pushing the right half before
        // the left one keeps the output in parameter order.
        let mut todo = vec![(0.0f64, 1.0f64, 0u32)];
        let mut steps = 0usize;
        while let Some((t0, t1, depth)) = todo.pop() {
            steps += 1;
            if cap.is_some_and(|cap| steps > cap.saturating_mul(4)) {
                return None;
            }
            let (p0, p1) = (self.point_at(t0), self.point_at(t1));
            if !(p0.is_finite() && p1.is_finite()) {
                return None;
            }
            if p0.dist(p1) < 1e-12 && self.span_extent(t0, t1) < tol {
                continue;
            }
            let fit = match (self.tangent_out(t0, t1), self.tangent_in(t0, t1)) {
                (Some(d0), Some(d1)) => biarc(p0, d0, p1, d1).filter(|arcs| self.within(arcs, t0, t1, tol, certify)),
                _ => None,
            };
            match fit {
                Some(arcs) => {
                    out.extend(arcs);
                    if cap.is_some_and(|cap| out.len() > cap) {
                        return None;
                    }
                }
                None if depth < MAX_DEPTH => {
                    let tm = 0.5 * (t0 + t1);
                    todo.push((tm, t1, depth + 1));
                    todo.push((t0, tm, depth + 1));
                }
                None => {
                    // Too fine to split further (a cusp): the chord is within the tolerance
                    // here or nothing is.
                    let chord = [Seg2::Line { a: p0, b: p1 }];
                    if !self.within(&chord, t0, t1, tol, certify) {
                        return None;
                    }
                    out.push(chord[0]);
                }
            }
        }
        // The pieces join where their spans meet; pin the outer ends to the segment's own.
        if let Some(first) = out.first_mut() {
            *first = with_start(*first, self.start());
        }
        if let Some(last) = out.last_mut() {
            *last = with_end(*last, self.end());
        }
        Some(out)
    }
}

/// What fitting a segment reads of a span of it.
trait Span {
    /// Unit direction of travel leaving `t` towards `t1`.
    fn tangent_out(&self, t: f64, t1: f64) -> Option<Vec2>;
    /// Unit direction of travel arriving at `t1` from `t0`.
    fn tangent_in(&self, t0: f64, t1: f64) -> Option<Vec2>;
    /// Largest distance of the span's sample points from its start (a loop's size).
    fn span_extent(&self, t0: f64, t1: f64) -> f64;
    /// Do `pieces` follow the span `t0..t1` within `tol` both ways? Sampled; when `certify` is on,
    /// a span whose samples pass is then proved ([`certified_cut`]).
    fn within(&self, pieces: &[Seg2], t0: f64, t1: f64, tol: f64, certify: bool) -> bool;
    /// Distance from `q` to the span `t0..t1` (closest sample, then Newton steps), and the
    /// parameter of the closest point found.
    fn dist_on_span(&self, q: Vec2, t0: f64, t1: f64, samples: &[Vec2]) -> (f64, f64);
}

impl Span for Seg2 {
    fn tangent_out(&self, t: f64, t1: f64) -> Option<Vec2> {
        self.derivative(t).normalized().or_else(|| (self.point_at(t + (t1 - t) * 1e-4) - self.point_at(t)).normalized())
    }
    fn tangent_in(&self, t0: f64, t1: f64) -> Option<Vec2> {
        self.derivative(t1).normalized().or_else(|| (self.point_at(t1) - self.point_at(t1 - (t1 - t0) * 1e-4)).normalized())
    }
    fn span_extent(&self, t0: f64, t1: f64) -> f64 {
        let p0 = self.point_at(t0);
        (1..=SAMPLES).map(|i| self.point_at(t0 + (t1 - t0) * i as f64 / (SAMPLES + 1) as f64).dist(p0)).fold(0.0, f64::max)
    }
    fn within(&self, pieces: &[Seg2], t0: f64, t1: f64, tol: f64, certify: bool) -> bool {
        if pieces.iter().any(|p| matches!(p, Seg2::Arc { sweep, .. } if sweep.abs() > PI)) {
            return false;
        }
        let samples: Vec<Vec2> = (0..=SAMPLES + 1).map(|i| self.point_at(t0 + (t1 - t0) * i as f64 / (SAMPLES + 1) as f64)).collect();
        // The curve near the pieces...
        if samples.iter().any(|p| pieces.iter().map(|s| dist_to(s, *p)).fold(f64::INFINITY, f64::min) > tol) {
            return false;
        }
        // ...and the pieces near the curve (their quarter points against the curve's closest
        // point on the span).
        let sampled = pieces.iter().all(|s| {
            [0.25, 0.5, 0.75].iter().all(|f| {
                let q = s.point_at(*f);
                self.dist_on_span(q, t0, t1, &samples).0 <= tol
            })
        });
        if !(sampled && certify) {
            return sampled;
        }
        // Proved only once the samples pass, cut first where the curve meets a biarc's joint.
        let cut = match pieces {
            [first, _] => Some((self.dist_on_span(first.end(), t0, t1, &samples).1 - t0) / (t1 - t0)),
            _ => None,
        };
        homogeneous(self).is_some_and(|c| certified_cut(&restricted(&c, t0, t1), pieces, tol, cut))
    }
    fn dist_on_span(&self, q: Vec2, t0: f64, t1: f64, samples: &[Vec2]) -> (f64, f64) {
        let n = samples.len().saturating_sub(1).max(1);
        let (k, mut best) = samples.iter().enumerate().map(|(i, p)| (i, p.dist(q))).fold((0, f64::INFINITY), |a, b| if b.1 < a.1 { b } else { a });
        let mut t = t0 + (t1 - t0) * k as f64 / n as f64;
        let mut best_t = t;
        for _ in 0..12 {
            let (p, d) = (self.point_at(t), self.derivative(t));
            let dd = d.dot(d);
            if !(dd > 1e-300) {
                break;
            }
            let nt = (t - (p - q).dot(d) / dd).clamp(t0, t1);
            let dist = self.point_at(nt).dist(q);
            if dist < best {
                (best, best_t) = (dist, nt);
            }
            if (nt - t).abs() < 1e-15 {
                break;
            }
            t = nt;
        }
        (best, best_t)
    }
}

/// A homogeneous control point: `[x w, y w, w]`.
type H = [f64; 3];

/// At most this many Bernstein coefficients: those of a product of two curves of the highest degree.
const MAX_COEFFS: usize = 2 * MAX_BEZIER_DEGREE + 1;

/// Controls or Bernstein coefficients, at most [`MAX_COEFFS`] of them, held without allocating (the
/// proof forms them in every cell).
#[derive(Clone, Copy, Debug)]
struct Few<T: Copy + Default> {
    v: [T; MAX_COEFFS],
    n: usize,
}

impl<T: Copy + Default> Few<T> {
    /// The first [`MAX_COEFFS`] of `items`.
    fn of(items: impl IntoIterator<Item = T>) -> Self {
        let mut v = [T::default(); MAX_COEFFS];
        let mut n = 0;
        for (slot, x) in v.iter_mut().zip(items) {
            *slot = x;
            n += 1;
        }
        Self { v, n }
    }
}

impl<T: Copy + Default> std::ops::Deref for Few<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        self.v.get(..self.n).unwrap_or(&[])
    }
}

impl<T: Copy + Default> std::ops::DerefMut for Few<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        self.v.get_mut(..self.n).unwrap_or(&mut [])
    }
}

/// The homogeneous Bernstein controls of a free-form segment: a cubic's and a Bézier's with
/// weight 1, a conic's with its apex weight, a rational piece's with its weights. `None` for a line or an arc (never fitted).
fn homogeneous(s: &Seg2) -> Option<Few<H>> {
    let one = |p: Vec2| [p.x, p.y, 1.0];
    match *s {
        Seg2::Cubic { p0, p1, p2, p3 } => Some(Few::of([one(p0), one(p1), one(p2), one(p3)])),
        Seg2::Conic { a, apex, b, w } => Some(Few::of([one(a), [apex.x * w, apex.y * w, w], one(b)])),
        Seg2::Bezier { n, ref p } => Some(Few::of(p[..usize::from(n).clamp(1, MAX_BEZIER_DEGREE) + 1].iter().map(|q| one(*q)))),
        Seg2::Rational { n, ref p, ref w } => {
            let k = usize::from(n).clamp(1, MAX_BEZIER_DEGREE) + 1;
            Some(Few::of(p[..k].iter().zip(&w[..k]).map(|(q, w)| [q.x * w, q.y * w, *w])))
        }
        Seg2::Line { .. } | Seg2::Arc { .. } => None,
    }
}

/// De Casteljau at `t`: the controls of the parts before and after.
fn split(c: &[H], t: f64) -> (Few<H>, Few<H>) {
    let mut w = Few::of(c.iter().copied());
    let (mut left, mut right) = (w, w);
    for i in 0..w.n {
        let last = w.n - 1 - i;
        left.v[i] = w.v[0];
        right.v[last] = w.v[last];
        for j in 0..last {
            w.v[j] = std::array::from_fn(|k| w.v[j][k] + (w.v[j + 1][k] - w.v[j][k]) * t);
        }
    }
    (left, right)
}

/// The controls of the part from `t0` to `t1` (0 <= t0 < t1 <= 1), the same parameter running
/// over it from 0 to 1.
fn restricted(c: &[H], t0: f64, t1: f64) -> Few<H> {
    let head = if t1 < 1.0 { split(c, t1).0 } else { Few::of(c.iter().copied()) };
    if t0 > 0.0 { split(&head, t0 / t1).1 } else { head }
}

/// `n` choose `k`, exactly for the degrees here (at most 18).
fn choose(n: usize, k: usize) -> f64 {
    (0..k).fold(1.0, |acc, i| acc * (n - i) as f64 / (i + 1) as f64)
}

/// The Bernstein coefficients of the product of two Bernstein polynomials.
fn product(a: &[f64], b: &[f64]) -> Few<f64> {
    let (m, k) = (a.len().saturating_sub(1), b.len().saturating_sub(1));
    let ca = Few::of(a.iter().enumerate().map(|(i, ai)| choose(m, i) * ai));
    let cb = Few::of(b.iter().enumerate().map(|(j, bj)| choose(k, j) * bj));
    let mut out = Few::of(std::iter::repeat_n(0.0, m + k + 1));
    for (i, ai) in ca.iter().enumerate() {
        for (j, bj) in cb.iter().enumerate() {
            out[i + j] += ai * bj;
        }
    }
    for (l, o) in out.iter_mut().enumerate() {
        *o /= choose(m + k, l);
    }
    out
}

/// The largest coefficient size.
fn most(c: &[f64]) -> f64 {
    c.iter().fold(0.0, |m, v| m.max(v.abs()))
}

/// The least coefficient (a lower bound of the polynomial on the cell).
fn least(c: &[f64]) -> f64 {
    c.iter().copied().fold(f64::INFINITY, f64::min)
}

/// A proved bound on how far every point of the cell with homogeneous controls `c` lies from
/// `piece`, or `None` when the weights are not all positive. An arc: the distance to its circle,
/// |(|B - c|^2 - r^2)| / (w^2 (|B - c| + r)), its numerator at most the largest coefficient
/// over w_min^2 and |B - c| at least the square root of r^2 less that, plus how far the
/// cell strays past either end ray (cross products with the ray, Bernstein coefficients again),
/// and that stray squared over the radius left (the end point is then at most that far further).
/// A line: the distance to its line plus how far the cell strays past either end. Each bound
/// carries a rounding allowance: 2^-40 of the size of the terms it is formed from.
fn bound(c: &[H], piece: &Seg2) -> Option<f64> {
    let w = Few::of(c.iter().map(|h| h[2]));
    let w_min = least(&w);
    if !w_min.is_finite() || w_min <= 0.0 {
        return None;
    }
    let slack = 2f64.det_powi(-40);
    match *piece {
        Seg2::Arc { center, radius, start, sweep } => {
            let p = Few::of(c.iter().map(|h| h[0] - center.x * h[2]));
            let q = Few::of(c.iter().map(|h| h[1] - center.y * h[2]));
            let rw = Few::of(w.iter().map(|v| v * radius));
            let (pp, qq, rr) = (product(&p, &p), product(&q, &q), product(&rw, &rw));
            let f = Few::of(pp.iter().zip(qq.iter()).zip(rr.iter()).map(|((a, b), r)| a + b - r));
            let size = most(&pp) + most(&qq) + most(&rr);
            // |rho^2 - r^2| <= gap for every point at distance rho from the centre, so rho is at
            // least sqrt(r^2 - gap) and |rho - r| = |rho^2 - r^2| / (rho + r) at most this.
            let gap = (most(&f) + slack * size) / (w_min * w_min);
            let radial = gap / (radius + (radius * radius - gap).max(0.0).sqrt());
            let turn = sweep.signum();
            let (u0, u1) = (Vec2::from_angle(start), Vec2::from_angle(start + sweep));
            let side = |u: Vec2, s: f64| -> f64 {
                let g = Few::of(p.iter().zip(q.iter()).map(|(x, y)| s * turn * (u.x * y - u.y * x)));
                let size = p.iter().zip(q.iter()).map(|(x, y)| x.abs() + y.abs()).fold(0.0, f64::max);
                ((-least(&g)).max(0.0) + slack * size) / w_min
            };
            let stray = side(u0, 1.0).max(side(u1, -1.0));
            let left = (radius - radial).max(radius * 0.5);
            Some(radial + stray + stray * stray / left)
        }
        Seg2::Line { a, b } => {
            let d = b - a;
            let len = d.dot(d).sqrt();
            if len.is_nan() || len <= 0.0 {
                return None;
            }
            let u = d / len;
            let from =
                |o: Vec2| -> (Few<f64>, Few<f64>) { (Few::of(c.iter().map(|h| h[0] - o.x * h[2])), Few::of(c.iter().map(|h| h[1] - o.y * h[2]))) };
            let (pa, qa) = from(a);
            let (pb, qb) = from(b);
            let size = pa.iter().zip(qa.iter()).chain(pb.iter().zip(qb.iter())).map(|(x, y)| x.abs() + y.abs()).fold(0.0, f64::max);
            let across = Few::of(pa.iter().zip(qa.iter()).map(|(x, y)| u.x * y - u.y * x));
            let past_a = Few::of(pa.iter().zip(qa.iter()).map(|(x, y)| u.x * x + u.y * y));
            let past_b = Few::of(pb.iter().zip(qb.iter()).map(|(x, y)| -(u.x * x + u.y * y)));
            let stray = (-least(&past_a)).max(-least(&past_b)).max(0.0);
            Some((most(&across) + stray + slack * size) / w_min)
        }
        _ => None,
    }
}

#[cfg(test)]
fn certified(c: &[H], pieces: &[Seg2], tol: f64) -> bool {
    certified_cut(c, pieces, tol, None)
}

/// Do `pieces` follow the curve whose homogeneous controls over the span are `c` within `tol`,
/// both ways? The span is halved, at most [`MAX_CELL_DEPTH`] times, into cells taken in
/// parameter order; each cell must be within `tol` of the piece it is given ([`bound`]: on that
/// piece's circle or line, between its end rays), and the pieces are given in order, never going
/// back. The curve runs from the first piece's start to the last's end, so each piece's cells
/// are a stretch of curve from its start ray to its end ray within `tol` of it: every point of the
/// piece has a point of the curve at its angle (or, on a line, its foot) within `tol`, and every
/// point of the curve one of a piece.
///
/// When `cut` is inside the span (where the curve meets the joint of two pieces), the span is
/// cut there first: the cells either side then lie along one piece each, and few are needed.
fn certified_cut(c: &[H], pieces: &[Seg2], tol: f64, cut: Option<f64>) -> bool {
    fn walk(c: &[H], pieces: &[Seg2], tol: f64, depth: u32, k: &mut usize) -> bool {
        let fits = |i: usize| pieces.get(i).and_then(|p| bound(c, p)).is_some_and(|b| b <= tol);
        if fits(*k) {
            return true;
        }
        if fits(*k + 1) {
            *k += 1;
            return true;
        }
        if depth >= MAX_CELL_DEPTH {
            return false;
        }
        let (left, right) = split(c, 0.5);
        walk(&left, pieces, tol, depth + 1, k) && walk(&right, pieces, tol, depth + 1, k)
    }
    let (Some(first), Some(last), Some(c0), Some(c1)) = (pieces.first(), pieces.last(), c.first(), c.last()) else { return false };
    // The pieces must start and end where the curve does (to a thousandth of the tolerance), or
    // part of a piece could reach past the curve's end unmatched.
    let at = |h: &H| Vec2::new(h[0] / h[2], h[1] / h[2]);
    if first.start().dist(at(c0)) > tol * 1e-3 || last.end().dist(at(c1)) > tol * 1e-3 {
        return false;
    }
    let mut k = 0;
    let walked = match cut.filter(|t| *t > 0.0 && *t < 1.0) {
        Some(t) => {
            let (left, right) = split(c, t);
            // Past the joint the curve follows the second piece: it is tried first there.
            walk(&left, pieces, tol, 1, &mut k) && {
                k = k.max(1);
                walk(&right, pieces, tol, 1, &mut k)
            }
        }
        None => walk(c, pieces, tol, 0, &mut k),
    };
    walked && k + 1 == pieces.len()
}

/// Arcs and lines fitted to a profile loop ([`Loop2`]).
pub trait Loop2ArcFit {
    /// The loop with every free-form segment fitted by lines and arcs (see
    /// [`Seg2::fit_arcs`]). `None` when a segment cannot be fitted.
    fn fit_arcs(&self, tol: f64) -> Option<Loop2>;
    /// [`Loop2ArcFit::fit_arcs`] with each segment proved when `certify` is on
    /// ([`Seg2ArcFit::fit_arcs_within`]).
    fn fit_arcs_within(&self, tol: f64, certify: bool) -> Option<Loop2>;
    /// Only lines and arcs?
    fn is_line_arc(&self) -> bool;
}

impl Loop2ArcFit for Loop2 {
    fn fit_arcs(&self, tol: f64) -> Option<Loop2> {
        self.fit_arcs_within(tol, false)
    }
    fn fit_arcs_within(&self, tol: f64, certify: bool) -> Option<Loop2> {
        let mut segs = Vec::with_capacity(self.segs.len());
        for s in &self.segs {
            segs.extend(s.fit_arcs_within(tol, Some(MAX_FIT_PIECES), certify)?);
            if segs.len() > MAX_FIT_PIECES * 8 {
                return None;
            }
        }
        Some(Loop2 { segs })
    }
    fn is_line_arc(&self) -> bool {
        self.segs.iter().all(Seg2::is_line_or_arc)
    }
}

/// Whether a profile region ([`Region2`]) is lines and arcs only.
pub trait Region2ArcFit {
    /// Only lines and arcs?
    fn is_line_arc(&self) -> bool;
}

impl Region2ArcFit for Region2 {
    fn is_line_arc(&self) -> bool {
        self.loops().all(Loop2::is_line_arc)
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_4};

    use super::*;

    /// Largest distance of 401 points of `seg` from `pieces`: 30 times as many as the fit
    /// itself looks at in a span.
    fn max_dev(seg: &Seg2, pieces: &[Seg2]) -> f64 {
        (0..=400)
            .map(|i| seg.point_at(i as f64 / 400.0))
            .map(|p| pieces.iter().map(|s| dist_to(s, p)).fold(f64::INFINITY, f64::min))
            .fold(0.0, f64::max)
    }

    fn chained(seg: &Seg2, pieces: &[Seg2]) {
        assert!(pieces.first().unwrap().start().dist(seg.start()) < 1e-9);
        assert!(pieces.last().unwrap().end().dist(seg.end()) < 1e-9);
        for w in pieces.windows(2) {
            assert!(w[0].end().dist(w[1].start()) < 1e-9, "{w:?}");
            // Tangent-continuous inside the segment (biarc joints and span joints).
            assert!(w[0].end_tangent().dot(w[1].start_tangent()) > 1.0 - 1e-6, "{w:?}");
        }
        assert!(pieces.iter().all(Seg2::is_line_or_arc));
    }

    fn ellipse(c: Vec2, a: f64, b: f64) -> Loop2 {
        let corners = [c + Vec2::new(a, 0.0), c + Vec2::new(0.0, b), c - Vec2::new(a, 0.0), c - Vec2::new(0.0, b)];
        Loop2 {
            segs: (0..4)
                .map(|i| Seg2::Conic { a: corners[i], apex: corners[i] + corners[(i + 1) % 4] - c, b: corners[(i + 1) % 4], w: FRAC_1_SQRT_2 })
                .collect(),
        }
    }

    #[test]
    fn a_circular_arc_given_as_a_conic_comes_back_as_arcs_of_its_circle() {
        // A quarter circle of radius 10 about (5, −3): the biarc through its ends and end
        // tangents lies on the circle itself.
        let c = Vec2::new(5.0, -3.0);
        let q = Seg2::Conic { a: c + Vec2::new(10.0, 0.0), apex: c + Vec2::new(10.0, 10.0), b: c + Vec2::new(0.0, 10.0), w: FRAC_1_SQRT_2 };
        let arcs = q.fit_arcs(1e-6).unwrap();
        assert_eq!(arcs.len(), 2, "{arcs:?}");
        let mut total = 0.0;
        for s in &arcs {
            let Seg2::Arc { center, radius, sweep, .. } = *s else { panic!("{s:?}") };
            assert!(center.dist(c) < 1e-9 && (radius - 10.0).abs() < 1e-9, "{s:?}");
            total += sweep;
        }
        assert!((total - FRAC_PI_2).abs() < 1e-9, "{total}");
        chained(&q, &arcs);
    }

    #[test]
    fn quarter_ellipse_fits_within_the_tolerance_with_few_arcs() {
        let q = ellipse(Vec2::new(200.0, 150.0), 30.0, 12.0).segs[0];
        for tol in [1e-2, 1e-3, 1e-4] {
            let arcs = q.fit_arcs(tol).unwrap();
            chained(&q, &arcs);
            assert!(max_dev(&q, &arcs) <= tol * 1.01, "tol {tol}: {}", max_dev(&q, &arcs));
            // Far fewer pieces than a chord polyline of the same tolerance.
            let chords = q.polyline(tol).len() - 1;
            assert!(arcs.len() * 2 < chords, "tol {tol}: {} arcs vs {chords} chords", arcs.len());
        }
        // The chords of 0.001 mm: √(2·√(30² + 12²) / 0.008) = 89.9, so 90.
        assert_eq!(q.polyline(1e-3).len() - 1, 90);
        assert!(q.fit_arcs(1e-3).unwrap().len() <= 32);
    }

    #[test]
    fn glyph_like_quadratics_cubics_and_s_curves_fit() {
        let segs = [
            Seg2::Conic { a: Vec2::new(0.0, 0.0), apex: Vec2::new(1.0, 2.0), b: Vec2::new(3.0, 0.5), w: 1.0 },
            Seg2::Cubic { p0: Vec2::new(0.0, 0.0), p1: Vec2::new(1.0, 3.0), p2: Vec2::new(2.0, -3.0), p3: Vec2::new(3.0, 0.0) },
            // A cusp-like cubic and one with a coincident control point.
            Seg2::Cubic { p0: Vec2::new(0.0, 0.0), p1: Vec2::new(4.0, 2.0), p2: Vec2::new(-1.0, 2.0), p3: Vec2::new(3.0, 0.0) },
            Seg2::Cubic { p0: Vec2::new(0.0, 0.0), p1: Vec2::new(0.0, 0.0), p2: Vec2::new(2.0, 1.0), p3: Vec2::new(3.0, 0.0) },
            Seg2::Conic { a: Vec2::new(0.0, 0.0), apex: Vec2::new(5.0, 5.0), b: Vec2::new(10.0, 0.0), w: 3.0 },
            crate::bezier(&[Vec2::new(0.0, 0.0), Vec2::new(1.0, 2.0), Vec2::new(2.0, -1.0), Vec2::new(3.0, 2.0), Vec2::new(4.0, 0.0)]).unwrap(),
        ];
        for s in segs {
            let arcs = s.fit_arcs(1e-3).unwrap();
            assert!(max_dev(&s, &arcs) <= 1.01e-3, "{s:?}: {}", max_dev(&s, &arcs));
            assert!(arcs.first().unwrap().start().dist(s.start()) < 1e-9 && arcs.last().unwrap().end().dist(s.end()) < 1e-9);
            for w in arcs.windows(2) {
                assert!(w[0].end().dist(w[1].start()) < 1e-9);
            }
        }
        // A straight "curve" is one line; lines and arcs come back as they are.
        let flat = Seg2::Cubic { p0: Vec2::ZERO, p1: Vec2::new(1.0, 0.0), p2: Vec2::new(2.0, 0.0), p3: Vec2::new(3.0, 0.0) };
        assert_eq!(flat.fit_arcs(1e-3).unwrap(), vec![Seg2::Line { a: Vec2::ZERO, b: Vec2::new(3.0, 0.0) }]);
        let arc = Seg2::Arc { center: Vec2::ZERO, radius: 2.0, start: 0.0, sweep: 1.0 };
        assert_eq!(arc.fit_arcs(1e-3).unwrap(), vec![arc]);
        // Hostile input.
        let bad = Seg2::Conic { a: Vec2::new(f64::NAN, 0.0), apex: Vec2::ZERO, b: Vec2::new(1.0, 0.0), w: 1.0 };
        assert!(bad.fit_arcs(1e-3).is_none());
        assert!(segs[0].fit_arcs(0.0).is_none() && segs[0].fit_arcs(f64::NAN).is_none());
    }

    #[test]
    fn fitted_ellipse_loop_keeps_its_area() {
        let lp = ellipse(Vec2::ZERO, 15.0, 8.0);
        let fitted = lp.fit_arcs(1e-3).unwrap();
        assert!(fitted.is_closed(1e-9) && fitted.is_line_arc() && !lp.is_line_arc());
        // π·a·b, within the tolerance times the perimeter (74 mm).
        let exact = PI * 15.0 * 8.0;
        assert!((lp.signed_area() - exact).abs() < 1e-9, "{}", lp.signed_area());
        assert!((fitted.signed_area() - exact).abs() < 1e-3 * 74.0, "{} vs {exact}", fitted.signed_area());
        assert!(fitted.segs.len() * 2 < lp.polyline(1e-3).len(), "{} pieces", fitted.segs.len());
        // As a hole of a 40 × 20 plate.
        let plate = Loop2::polygon(&[Vec2::new(-20.0, -10.0), Vec2::new(20.0, -10.0), Vec2::new(20.0, 10.0), Vec2::new(-20.0, 10.0)]);
        let (free, arcs) = (Region2 { outer: plate.clone(), holes: vec![lp.reversed()] }, Region2 { outer: plate, holes: vec![fitted.reversed()] });
        assert!(arcs.is_line_arc() && !free.is_line_arc());
        assert!((free.area() - (800.0 - exact)).abs() < 1e-9 && (arcs.area() - (800.0 - exact)).abs() < 1e-3 * 74.0, "{}", arcs.area());
    }

    #[test]
    fn the_proof_takes_an_arc_on_the_curve_and_refuses_one_off_it() {
        // A quarter circle of radius 10 as a conic.
        let c = Vec2::new(5.0, -3.0);
        let q = Seg2::Conic { a: c + Vec2::new(10.0, 0.0), apex: c + Vec2::new(10.0, 10.0), b: c + Vec2::new(0.0, 10.0), w: FRAC_1_SQRT_2 };
        let h = homogeneous(&q).unwrap();
        let arc = |radius: f64| Seg2::Arc { center: c, radius, start: 0.0, sweep: FRAC_PI_2 };
        assert!(certified(&h, &[arc(10.0)], 1e-9));
        // On a short cell the bound is the true distance, 0.0005 or 0.002, to within a percent.
        let cell = restricted(&h, 0.4, 0.41);
        let (near, far) = (bound(&cell, &arc(10.0005)).unwrap(), bound(&cell, &arc(10.002)).unwrap());
        assert!((0.0005..0.000505).contains(&near), "{near}");
        assert!((0.002..0.00202).contains(&far), "{far}");
        // An arc a little off the curve does not start where the curve does: refused whole.
        assert!(!certified(&h, &[arc(10.0005)], 1e-3));
        // An arc that stops short of the curve's end leaves curve uncovered.
        assert!(!certified(&h, &[Seg2::Arc { center: c, radius: 10.0, start: 0.0, sweep: 1.2 }], 1e-3));
        // Two halves, in order and out of it.
        let (first, second) = (
            Seg2::Arc { center: c, radius: 10.0, start: 0.0, sweep: FRAC_PI_4 },
            Seg2::Arc { center: c, radius: 10.0, start: FRAC_PI_4, sweep: FRAC_PI_4 },
        );
        assert!(certified(&h, &[first, second], 1e-9));
        assert!(!certified(&h, &[second, first], 1e-9));
        // Cut first at the joint (the middle of this symmetric quarter), the same answers.
        assert!(certified_cut(&h, &[first, second], 1e-9, Some(0.5)));
        assert!(!certified_cut(&h, &[second, first], 1e-9, Some(0.5)));
        // An arc that runs on past the curve's end is not matched there.
        assert!(!certified(&h, &[Seg2::Arc { center: c, radius: 10.0, start: 0.0, sweep: FRAC_PI_2 + 0.3 }], 1e-3));
    }

    #[test]
    fn a_fit_with_no_cap_is_never_refused_for_its_size() {
        // An S curve at 1e-6 mm needs far more than eight pieces: capped at eight it is refused,
        // uncapped it fits, proved, with every piece chained.
        let s = Seg2::Cubic { p0: Vec2::new(0.0, 0.0), p1: Vec2::new(1.0, 3.0), p2: Vec2::new(2.0, -3.0), p3: Vec2::new(3.0, 0.0) };
        let all = s.fit_arcs_within(1e-6, None, true).unwrap();
        assert!(all.len() > 8, "{} pieces", all.len());
        assert!(s.fit_arcs_within(1e-6, Some(8), true).is_none());
        assert!(max_dev(&s, &all) <= 1.01e-6, "{}", max_dev(&s, &all));
        chained(&s, &all);
        // fit_arcs is the sampled fit with the old cap.
        assert_eq!(s.fit_arcs(1e-3), s.fit_arcs_within(1e-3, Some(MAX_FIT_PIECES), false));
    }
}
