//! Curves that walls are swept from, held between arcs.
//!
//! A flat part's wall may be swept along its direction from a polynomial B-spline ([`WallCurve`]). A
//! stretch of that curve is cut into pieces, each held between two arcs through its two ends
//! ([`ArcBand`]): the outer arc to its right, the inner to its left, nowhere more than the band asked
//! for apart.
//!
//! A piece is held two ways. Where its control points are on the far side of neither end of its chord,
//! the arcs through the control points furthest either side hold the curve, which lies in their hull.
//! Where its curvature is of one sign and only rises or only falls along it (a convex spiral), the two
//! arcs each touching the curve at one end and passing through the other hold it, much closer (Meek and
//! Walton, J. Comput. Appl. Math. 59 (1995), Theorem 5). That is shown from its control points: the
//! numerators of its curvature and of the curvature's derivative are polynomials whose Bernstein
//! coefficients all have one sign, beyond their rounding.
use std::f64::consts::PI;

use cad_values::{Plane, Seg2, Vec2, Vec3};

use crate::det::DetMath;
use crate::plane_geom::PlaneGeom;
use crate::vec_geom::{Vec2Geom, Vec3Geom};

/// The unit rounding of a double.
const ROUND: f64 = f64::EPSILON;
/// Highest degree of a spline read.
const MAX_DEGREE: usize = 9;
/// How finely a piece is halved at most.
const MAX_DEPTH: u32 = 40;
/// Most pieces of a curve held at once ([`WallCurve::held`] and [`WallCurve::pieces_held`] may be
/// asked for fewer).
const MAX_PIECES: usize = 4096;
/// Largest radius of a bounding arc (mm): flatter pieces are held between their chord and an arc this
/// wide, or halved.
const WIDEST: f64 = 1e5;
/// How far, as a share, the curvature at a piece's ends has to clear that of the arc through it.
const CLEARS: f64 = 1e-9;
/// The margin, as many times the rounding of its arcs and of the curve, by which a bound is pushed out
/// in the middle of its piece.
const MARGIN: f64 = 16.0;

/// A polynomial B-spline in a part's plane, swept along its direction into a wall: each span as a
/// Bézier piece, between its two knots.
#[derive(Clone, Debug)]
pub struct WallCurve {
    spans: Vec<(f64, f64, Vec<Vec2>)>,
    /// How far the wall may be off the sweep of this curve, from its net and the rounding of reading
    /// it (mm).
    off: f64,
}

impl WallCurve {
    /// The curve a surface is swept from along the normal of `plane`, in the plane's coordinates: where
    /// it is a polynomial B-spline on `u_knots` and `v_knots` whose net `points` is one row of points
    /// moved along the normal by a height for each row. The surface is then that curve plus a height
    /// along the normal, its Bézier pieces as they are.
    #[must_use]
    pub fn of_net(
        u_knots: &[f64],
        v_knots: &[f64],
        points: &[Vec<[f64; 3]>],
        plane: &Plane,
    ) -> Option<Self> {
        let (rows, across) = (points.len(), points.first()?.len());
        if rows < 2 || across < 2 || points.iter().any(|row| row.len() != across) {
            return None;
        }
        let at = |i: usize, j: usize| {
            points
                .get(i)
                .and_then(|row| row.get(j))
                .map(|p| Vec3::new(p[0], p[1], p[2]))
        };
        let n = plane.normal();
        // Every row along `count` (the curve) moved along the normal from the first, by one height each.
        let swept = |count: usize,
                     len: usize,
                     point: &dyn Fn(usize, usize) -> Option<Vec3>|
         -> Option<f64> {
            let mut off = 0.0_f64;
            for j in 1..len {
                let h = n.dot(point(0, j)? - point(0, 0)?);
                for i in 0..count {
                    let d = point(i, j)? - point(i, 0)?;
                    off = off.max((d - n * h).len());
                }
            }
            Some(off)
        };
        let reach = points.iter().flatten().fold(0.0_f64, |most, p| {
            most.max(p[0].abs()).max(p[1].abs()).max(p[2].abs())
        });
        let rounding = 64.0 * ROUND * (reach + plane.origin.len());
        let along_u = swept(rows, across, &|i, j| at(i, j)).filter(|off| *off <= rounding);
        let along_v = swept(across, rows, &|i, j| at(j, i)).filter(|off| *off <= rounding);
        let (knots, base, off) = match (along_u, along_v) {
            (Some(off), _) => (
                u_knots,
                (0..rows).map(|i| at(i, 0)).collect::<Option<Vec<_>>>()?,
                off,
            ),
            (None, Some(off)) => (
                v_knots,
                (0..across).map(|j| at(0, j)).collect::<Option<Vec<_>>>()?,
                off,
            ),
            (None, None) => return None,
        };
        let points: Vec<Vec2> = base.into_iter().map(|p| plane.to_local(p)).collect();
        Self::of_spline(knots, &points, off + rounding)
    }

    /// The B-spline on `knots` over `points`, of degree as many knots as points and one less, read to
    /// within `off` (mm).
    #[must_use]
    pub fn of_spline(knots: &[f64], points: &[Vec2], off: f64) -> Option<Self> {
        let degree = knots.len().checked_sub(points.len() + 1)?;
        if !(2..=MAX_DEGREE).contains(&degree)
            || knots.windows(2).any(|w| !matches!(w, [x, y] if x <= y))
            || knots.iter().any(|k| !k.is_finite())
        {
            return None;
        }
        let mut spans = Vec::new();
        for k in degree..points.len() {
            let (lo, hi) = (*knots.get(k)?, *knots.get(k + 1)?);
            if hi > lo {
                let controls = (0..=degree)
                    .map(|j| blossom(degree, knots, points, k, lo, hi, j))
                    .collect::<Option<Vec<_>>>()?;
                spans.push((lo, hi, controls));
            }
        }
        // The pieces of one span meet where the next begins: the same point, not two roundings of it.
        for i in 1..spans.len() {
            let joint = spans.get(i - 1).and_then(|(.., c)| c.last().copied())?;
            *spans.get_mut(i)?.2.first_mut()? = joint;
        }
        let finite = spans
            .iter()
            .flat_map(|(.., c)| c)
            .all(|p| p.x.is_finite() && p.y.is_finite());
        (finite && !spans.is_empty() && off.is_finite()).then_some(Self { spans, off })
    }

    /// The parameters the curve runs over.
    fn domain(&self) -> Option<(f64, f64)> {
        Some((self.spans.first()?.0, self.spans.last()?.1))
    }

    /// The span at parameter `t`, and `t` in it (0 to 1).
    fn span(&self, t: f64) -> Option<(&[Vec2], f64)> {
        // The first span that ends at or after `t`, by halving: their ends only rise.
        let i = self.spans.partition_point(|(_, hi, _)| *hi < t);
        let i = if i < self.spans.len() && !t.is_nan() {
            i
        } else {
            self.spans.len().checked_sub(1)?
        };
        let (lo, hi, c) = self.spans.get(i)?;
        Some((c, ((t - lo) / (hi - lo)).clamp(0.0, 1.0)))
    }

    /// The point at `t`, and the derivative in the span's own parameter.
    fn at(&self, t: f64) -> Option<(Vec2, Vec2)> {
        let (c, u) = self.span(t)?;
        Some((point(c, u), point(&hodograph(c), u)))
    }

    /// The parameter in `lo..=hi` of the curve's point nearest `p`, and how far that is from it: the
    /// nearest of points along each span, then down the slope of the distance.
    fn nearest(&self, p: Vec2, lo: f64, hi: f64) -> Option<(f64, f64)> {
        const STEPS: u32 = 32;
        let mut best: Option<(f64, f64, f64)> = None;
        for (a, b, _) in &self.spans {
            let (from, to) = (a.max(lo), b.min(hi));
            if from > to {
                continue;
            }
            for k in 0..=STEPS {
                let t = from + (to - from) * f64::from(k) / f64::from(STEPS);
                let d = self.at(t)?.0.dist(p);
                if best.is_none_or(|(_, e, _)| d < e) {
                    best = Some((t, d, b - a));
                }
            }
        }
        let (mut t, mut d, width) = best?;
        // Newton's steps on the distance's square, each taken only where it brings the point nearer.
        let most = (hi - lo) / f64::from(STEPS);
        for _ in 0..64 {
            let (q, dq) = self.at(t)?;
            let speed = dq.len2();
            if !(speed > 0.0 && width > 0.0) {
                break;
            }
            let mut step = ((p - q).dot(dq) * width / speed).clamp(-most, most);
            let mut moved = false;
            for _ in 0..16 {
                let next = (t + step).clamp(lo, hi);
                let e = self.at(next)?.0.dist(p);
                if e < d {
                    (t, d, moved) = (next, e, true);
                    break;
                }
                step *= 0.5;
            }
            if !moved {
                break;
            }
        }
        Some((t, d))
    }

    /// The curve from `a` to `b` (either way round) as Bézier pieces, in order from `a`.
    fn pieces(&self, a: f64, b: f64) -> Vec<Vec<Vec2>> {
        let (lo, hi) = (a.min(b), a.max(b));
        let mut out = Vec::new();
        for (s, e, c) in &self.spans {
            let (from, to) = (s.max(lo), e.min(hi));
            if to > from {
                out.push(part(c, (from - s) / (e - s), (to - s) / (e - s)));
            }
        }
        if a > b {
            out.reverse();
            for c in &mut out {
                c.reverse();
            }
        }
        out
    }

    /// The stretch of the curve that a section's free-form segment traces, held between arcs no more
    /// than `band` apart, in order from the segment's start: `trace` is its start, the points a
    /// quarter, half and three quarters along it, and its end; `direction` its direction half way.
    /// `None` where it does not come within `near` of the curve at each, along it in order, or where
    /// the stretch cannot be held in `most` pieces or fewer.
    #[must_use]
    pub fn held(
        &self,
        trace: [Vec2; 5],
        direction: Vec2,
        near: f64,
        band: f64,
        most: usize,
    ) -> Option<Vec<ArcBand>> {
        let [a, first, middle, third, b] = trace;
        // The curve lies in the box of its control points: a middle further than `near` from that box
        // (twice, beyond rounding) is further than that from the curve, and the nearest point need not
        // be looked for.
        let corners = self.spans.iter().flat_map(|(.., c)| c);
        let (low, high) = corners.fold(
            (
                Vec2::new(f64::INFINITY, f64::INFINITY),
                Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY),
            ),
            |(l, h), p| {
                (
                    Vec2::new(l.x.min(p.x), l.y.min(p.y)),
                    Vec2::new(h.x.max(p.x), h.y.max(p.y)),
                )
            },
        );
        let pad = 2.0 * near;
        if middle.x < low.x - pad
            || middle.y < low.y - pad
            || middle.x > high.x + pad
            || middle.y > high.y + pad
        {
            return None;
        }
        let (lo, hi) = self.domain()?;
        let (tm, dm) = self.nearest(middle, lo, hi)?;
        if dm > near {
            return None;
        }
        let forward = direction.dot(self.at(tm)?.1) > 0.0;
        let ((ta, da), (tb, db)) = if forward {
            (self.nearest(a, lo, tm)?, self.nearest(b, tm, hi)?)
        } else {
            (self.nearest(a, tm, hi)?, self.nearest(b, lo, tm)?)
        };
        // The trace runs along the curve from `a` to `b` through its middle: so do the quarters.
        let (x, y) = if forward { (ta, tb) } else { (tb, ta) };
        let quarters = [first, third]
            .iter()
            .all(|q| self.nearest(*q, x, y).is_some_and(|(_, d)| d <= near));
        if da > near || db > near || !quarters || ta == tm || tb == tm {
            return None;
        }
        let mut pieces = self.pieces(ta, tb);
        // The pieces end where the section's segment does: the curve is that far off it there too.
        *pieces.first_mut()?.first_mut()? = a;
        *pieces.last_mut()?.last_mut()? = b;
        let reach = pieces
            .iter()
            .flatten()
            .fold(0.0_f64, |most, p| most.max(p.x.abs()).max(p.y.abs()));
        let rounding = self.off + da.max(db) + 64.0 * ROUND * (reach + WIDEST);
        let mut out = Vec::new();
        for c in &pieces {
            hold(c, band, rounding, 0, most.min(MAX_PIECES), &mut out)?;
        }
        Some(out)
    }

    /// How many pieces the whole curve is held in between arcs no more than `band` apart: as many as
    /// [`WallCurve::held`] makes of a section's segment that traces all of it, but for the rounding of
    /// where that segment ends. `None` where that is more than `most`, or it cannot be held.
    #[must_use]
    pub fn pieces_held(&self, band: f64, most: usize) -> Option<usize> {
        let (lo, hi) = self.domain()?;
        let pieces = self.pieces(lo, hi);
        let reach = pieces
            .iter()
            .flatten()
            .fold(0.0_f64, |most, p| most.max(p.x.abs()).max(p.y.abs()));
        let rounding = self.off + 64.0 * ROUND * (reach + WIDEST);
        let mut out = Vec::new();
        for c in &pieces {
            hold(c, band, rounding, 0, most.min(MAX_PIECES), &mut out)?;
        }
        Some(out.len())
    }
}

/// The control point `j` of span `k` (knots `lo` to `hi`) of the B-spline of `degree` on `knots` over
/// `points`: its blossom at `lo` taken `degree - j` times and `hi` `j` times, by de Boor's steps.
fn blossom(
    degree: usize,
    knots: &[f64],
    points: &[Vec2],
    k: usize,
    lo: f64,
    hi: f64,
    j: usize,
) -> Option<Vec2> {
    let mut d: Vec<Vec2> = points.get(k.checked_sub(degree)?..=k)?.to_vec();
    for r in 1..=degree {
        let t = if r <= degree - j { lo } else { hi };
        for i in (r..=degree).rev() {
            let (from, to) = (*knots.get(k + i - degree)?, *knots.get(k + i + 1 - r)?);
            let w = (t - from) / (to - from);
            let before = *d.get(i - 1)?;
            let here = d.get_mut(i)?;
            *here = before * (1.0 - w) + *here * w;
        }
    }
    d.last().copied()
}

/// The point at `t` of the Bézier piece over `c`, by de Casteljau's steps.
fn point(c: &[Vec2], t: f64) -> Vec2 {
    let mut d = c.to_vec();
    for r in 1..d.len() {
        for i in 0..d.len() - r {
            if let (Some(a), Some(b)) = (d.get(i).copied(), d.get(i + 1).copied())
                && let Some(here) = d.get_mut(i)
            {
                *here = a.lerp(b, t);
            }
        }
    }
    d.first().copied().unwrap_or(Vec2::new(f64::NAN, f64::NAN))
}

/// The Bézier piece over `c` split at `t`: the two halves' control points, sharing the point there.
fn split(c: &[Vec2], t: f64) -> (Vec<Vec2>, Vec<Vec2>) {
    let mut d = c.to_vec();
    let (mut left, mut right) = (Vec::with_capacity(c.len()), Vec::with_capacity(c.len()));
    for r in 0..c.len() {
        if let (Some(a), Some(b)) = (d.first().copied(), d.get(c.len() - 1 - r).copied()) {
            left.push(a);
            right.push(b);
        }
        for i in 0..c.len().saturating_sub(r + 1) {
            if let (Some(a), Some(b)) = (d.get(i).copied(), d.get(i + 1).copied())
                && let Some(here) = d.get_mut(i)
            {
                *here = a.lerp(b, t);
            }
        }
    }
    right.reverse();
    // (The two halves meet at one point.)
    if let (Some(end), Some(start)) = (left.last().copied(), right.first_mut()) {
        *start = end;
    }
    (left, right)
}

/// The part of the Bézier piece over `c` from `t0` to `t1` (0 <= t0 < t1 <= 1).
fn part(c: &[Vec2], t0: f64, t1: f64) -> Vec<Vec2> {
    let head = if t1 < 1.0 { split(c, t1).0 } else { c.to_vec() };
    if t0 > 0.0 {
        split(&head, t0 / t1).1
    } else {
        head
    }
}

/// The differences of consecutive control points, times the degree: the derivative's control points.
fn hodograph(c: &[Vec2]) -> Vec<Vec2> {
    let n = c.len().saturating_sub(1) as f64;
    c.iter()
        .zip(c.iter().skip(1))
        .map(|(p, q)| (*q - *p) * n)
        .collect()
}

/// A polynomial on 0..1 by its Bernstein coefficients, each with a bound on how far rounding has taken
/// it from the one worked out exactly.
#[derive(Clone)]
struct Bernstein {
    c: Vec<f64>,
    e: Vec<f64>,
}

/// `n` choose `k`, exactly for the degrees here.
fn choose(n: usize, k: usize) -> f64 {
    (0..k).fold(1.0, |x, i| x * (n - i) as f64 / (i + 1) as f64)
}

impl Bernstein {
    /// The coordinate `pick` takes of the hodograph of control points that are exact.
    fn of(points: &[Vec2], pick: fn(Vec2) -> f64) -> Self {
        let c: Vec<f64> = points.iter().map(|p| pick(*p)).collect();
        // (A difference of two doubles, scaled by the degree: rounded once each.)
        let e = c.iter().map(|x| 2.0 * ROUND * x.abs()).collect();
        Self { c, e }
    }

    fn times(&self, o: &Self) -> Self {
        let (m, n) = (self.c.len() - 1, o.c.len() - 1);
        let (mut c, mut e) = (vec![0.0; m + n + 1], vec![0.0; m + n + 1]);
        let rounds = (m + n + 8) as f64 * ROUND;
        for (i, (a, ea)) in self.c.iter().zip(&self.e).enumerate() {
            for (j, (b, eb)) in o.c.iter().zip(&o.e).enumerate() {
                let w = choose(m, i) * choose(n, j) / choose(m + n, i + j);
                if let (Some(c), Some(e)) = (c.get_mut(i + j), e.get_mut(i + j)) {
                    *c += w * a * b;
                    *e += w * (a.abs() * eb + ea * b.abs() + ea * eb) + rounds * w * (a * b).abs();
                }
            }
        }
        Self { c, e }
    }

    /// `self` less `k` times `o`, of the same degree.
    fn less(&self, k: f64, o: &Self) -> Self {
        let c = self.c.iter().zip(&o.c).map(|(a, b)| a - k * b).collect();
        let e = self
            .c
            .iter()
            .zip(&o.c)
            .zip(self.e.iter().zip(&o.e))
            .map(|((a, b), (ea, eb))| ea + k.abs() * eb + 3.0 * ROUND * (a.abs() + (k * b).abs()))
            .collect();
        Self { c, e }
    }

    fn plus(&self, o: &Self) -> Self {
        self.less(-1.0, o)
    }

    fn derivative(&self) -> Self {
        let n = (self.c.len() - 1) as f64;
        let pairs = |v: &[f64]| {
            v.iter()
                .zip(v.iter().skip(1))
                .map(|(x, y)| (*x, *y))
                .collect::<Vec<_>>()
        };
        let c = pairs(&self.c)
            .into_iter()
            .map(|(x, y)| n * (y - x))
            .collect();
        let e = pairs(&self.c)
            .into_iter()
            .zip(pairs(&self.e))
            .map(|((x, y), (ex, ey))| n * (ex + ey) + 3.0 * ROUND * n * (x.abs() + y.abs()))
            .collect();
        Self { c, e }
    }

    /// 1 or -1 where every coefficient has that sign beyond its rounding, and so the polynomial has all
    /// over 0..1 (it is a weighted mean of them); 0 otherwise.
    fn sign(&self) -> f64 {
        let clear = |s: f64| self.c.iter().zip(&self.e).all(|(c, e)| s * c > *e);
        if clear(1.0) {
            1.0
        } else if clear(-1.0) {
            -1.0
        } else {
            0.0
        }
    }
}

/// Of the Bézier piece over `c`, the coordinates of its first and second derivatives, each coefficient
/// with its rounding.
fn derivatives(c: &[Vec2]) -> [Bernstein; 4] {
    let d1 = hodograph(c);
    let (x1, y1) = (Bernstein::of(&d1, |p| p.x), Bernstein::of(&d1, |p| p.y));
    // The second from the first, which is rounded already: each difference carries the rounding of
    // both its terms, and where they nearly cancel that is far more than its own.
    let (x2, y2) = (x1.derivative(), y1.derivative());
    [x1, y1, x2, y2]
}

/// Of the Bézier piece over `c`, the signs of its curvature and of the curvature's derivative, where
/// each is the same all along it: the numerators `x'y'' - y'x''` and `K'S - 3KD` (`S = x'² + y'²`,
/// `D = x'x'' + y'y''`), which the curvature `K / S^1.5` and its derivative share signs with.
fn spiral(c: &[Vec2]) -> Option<(f64, f64)> {
    if c.len() < 3 {
        return None;
    }
    let [x1, y1, x2, y2] = derivatives(c);
    let k = x1.times(&y2).less(1.0, &y1.times(&x2));
    let s = x1.times(&x1).plus(&y1.times(&y1));
    let d = x1.times(&x2).plus(&y1.times(&y2));
    let m = k.derivative().times(&s).less(3.0, &k.times(&d));
    let (sk, sm) = (k.sign(), m.sign());
    (sk != 0.0 && sm != 0.0).then_some((sk, sm))
}

/// The sweep of the arc from `a` through `q` to `b`: positive counter-clockwise, bulging to the right
/// of the way from `a` to `b`; 0 for `q` on the chord.
fn sweep_through(a: Vec2, b: Vec2, q: Vec2) -> f64 {
    let (u, v) = (a - q, b - q);
    // Pi less the angle at `q`: half the sweep.
    let half = v.cross(u).abs().det_atan2(-u.dot(v));
    if (b - a).cross(q - a) > 0.0 {
        -2.0 * half
    } else {
        2.0 * half
    }
}

/// How far the middle of the arc of `sweep` from one end of a chord `long` to the other is off it, to
/// the right.
fn sag(long: f64, sweep: f64) -> f64 {
    0.5 * long * (0.25 * sweep).det_tan()
}

/// The arc from `a` to `b` of `sweep` (a line for none).
fn arc(a: Vec2, b: Vec2, sweep: f64) -> Seg2 {
    if sweep == 0.0 {
        return Seg2::Line { a, b };
    }
    let chord = b - a;
    let (s, c) = (0.5 * sweep).det_sin_cos();
    let center = a.lerp(b, 0.5) + chord.perp() * (0.5 * c / s);
    Seg2::Arc {
        center,
        radius: 0.5 * chord.len() / s.abs(),
        start: (a - center).angle(),
        sweep,
    }
}

/// A piece of a curve held between two arcs from `a` to `b`: the outer of `outer` sweep, the inner of
/// `inner` (each positive counter-clockwise; a line where 0), the outer to the right.
#[derive(Clone, Copy, Debug)]
pub struct ArcBand {
    /// Where the piece starts.
    pub a: Vec2,
    /// Where it ends.
    pub b: Vec2,
    outer: f64,
    inner: f64,
}

impl ArcBand {
    /// The Bézier piece over `c` (from `c[0]` to its last point) held between two arcs: where its
    /// control points lie between the lines square to its chord at its ends, those through the control
    /// points furthest either side; where it is a convex spiral too, closer of those and the arcs that
    /// touch it at its ends. Each pushed out by a margin for the rounding of the curve and the arcs:
    /// `rounding` is how far they may be off (mm). `None` where the control points do not lie so.
    fn of(c: &[Vec2], rounding: f64) -> Option<Self> {
        let (a, b) = (*c.first()?, *c.last()?);
        let chord = b - a;
        let long = chord.len();
        if long.is_nan() || long <= 0.0 || c.len() < 3 {
            return None;
        }
        let steps: Vec<Vec2> = c
            .iter()
            .zip(c.iter().skip(1))
            .map(|(p, q)| *q - *p)
            .collect();
        // Every step forward along the chord, beyond its rounding: the curve, which goes the way of a
        // weighted mean of them, only ever does, and so do its control points, inside its ends.
        if !steps
            .iter()
            .all(|h| h.dot(chord) > 8.0 * ROUND * h.len() * long)
        {
            return None;
        }
        // The hull of the control points is inside the arcs through the furthest of them either side,
        // with the chord: each arc and the chord bound a convex region.
        let through = c
            .get(1..c.len() - 1)?
            .iter()
            .map(|q| sweep_through(a, b, *q));
        let (mut outer, mut inner) =
            through.fold((0.0_f64, 0.0_f64), |(o, i), s| (o.max(s), i.min(s)));
        if let Some((sk, sm)) = spiral(c) {
            let (h0, h1) = (*steps.first()?, *steps.last()?);
            // The arcs that touch the curve at `a` and at `b`: their sweeps, and their curvature against
            // the curve's there.
            let at_a = -2.0 * chord.cross(h0).det_atan2(chord.dot(h0));
            let at_b = 2.0 * chord.cross(h1).det_atan2(chord.dot(h1));
            let bend = |sweep: f64| 2.0 * (0.5 * sweep).det_sin() / long;
            let n = (c.len() - 1) as f64;
            let curving =
                |p: Vec2, q: Vec2, len: f64| (n - 1.0) / n * p.cross(q) / (len * len * len);
            let (ka, kb) = (
                curving(h0, *steps.get(1)?, h0.len()),
                curving(*steps.get(steps.len() - 2)?, h1, h1.len()),
            );
            // The enclosing condition, which holds of any convex spiral: at the end where the curve bends
            // least it bends less than the arc that touches it there, at the other more.
            let (low, high) = if sk == sm {
                ((ka, bend(at_a)), (kb, bend(at_b)))
            } else {
                ((kb, bend(at_b)), (ka, bend(at_a)))
            };
            let encloses = low.0.abs() < low.1.abs() * (1.0 - CLEARS)
                && high.0.abs() * (1.0 - CLEARS) > high.1.abs();
            if encloses && at_a * sk > 0.0 && at_b * sk > 0.0 {
                outer = outer.min(at_a.max(at_b));
                inner = inner.max(at_a.min(at_b));
            }
        }
        // Pushed out: the middle of an arc moves by an eighth of the chord times its change in sweep.
        let push = 8.0 * MARGIN * rounding / long;
        // No arc wider than [`WIDEST`]: a flatter one is taken as flat as that, or as the chord.
        let flattest = 2.0 * (0.5 * long / WIDEST).min(1.0).det_asin();
        let widen = |s: f64, out: f64| {
            if (s * out) > 0.0 && s.abs() < flattest {
                flattest * out
            } else if s * out <= 0.0 && s.abs() < flattest {
                0.0
            } else {
                s
            }
        };
        let bounds = Self {
            a,
            b,
            outer: widen(outer + push, 1.0),
            inner: widen(inner - push, -1.0),
        };
        // No arc turns a whole turn: where the margin takes one that far, as on a piece too short for
        // it, there is no bound. Short of that the width is finite and, the outer to the right of the
        // inner, not negative.
        let turn = 2.0 * PI;
        let width = bounds.band();
        (-turn < bounds.inner
            && bounds.inner <= bounds.outer
            && bounds.outer < turn
            && width.is_finite()
            && width >= 0.0)
            .then_some(bounds)
    }

    /// How far apart the two arcs are, in the middle, where they are furthest apart.
    #[must_use]
    pub fn band(&self) -> f64 {
        let long = self.a.dist(self.b);
        sag(long, self.outer) - sag(long, self.inner)
    }

    /// The outer arc, from `a` to `b`.
    #[must_use]
    pub fn outer_seg(&self) -> Seg2 {
        arc(self.a, self.b, self.outer)
    }

    /// The inner arc, from `a` to `b`.
    #[must_use]
    pub fn inner_seg(&self) -> Seg2 {
        arc(self.a, self.b, self.inner)
    }

    /// Whether `q` is between the two arcs, or on one: the sweep of the arc through it is.
    #[must_use]
    pub fn holds(&self, q: Vec2) -> bool {
        // (Both arcs pass through the two ends, where the sweep through a point is not defined.)
        if q == self.a || q == self.b {
            return true;
        }
        let s = sweep_through(self.a, self.b, q);
        self.inner <= s && s <= self.outer
    }
}

/// The Bézier piece over `c` held between arcs no more than `band` apart, halved where it has to be:
/// the bounds in order along it. `None` past [`MAX_DEPTH`] halvings or `most` pieces in all.
fn hold(
    c: &[Vec2],
    band: f64,
    rounding: f64,
    depth: u32,
    most: usize,
    out: &mut Vec<ArcBand>,
) -> Option<()> {
    if out.len() >= most {
        return None;
    }
    if let Some(bounds) = ArcBand::of(c, rounding)
        && bounds.band() <= band
    {
        out.push(bounds);
        return Some(());
    }
    if depth >= MAX_DEPTH {
        return None;
    }
    let (left, right) = split(c, 0.5);
    hold(&left, band, rounding, depth + 1, most, out)?;
    hold(&right, band, rounding, depth + 1, most, out)
}

/// Whether direction `d` lies in the angle between `x` and `y` (less than a half turn), or on either.
#[must_use]
pub fn lies_within_angle(x: Vec2, y: Vec2, d: Vec2) -> bool {
    const SLACK: f64 = 1e-9;
    let angle = |p: Vec2, q: Vec2| p.cross(q).det_atan2(p.dot(q));
    let (wide, to) = (angle(x, y), angle(x, d));
    to.abs() <= SLACK
        || angle(y, d).abs() <= SLACK
        || (wide * to > 0.0 && to.abs() <= wide.abs() + SLACK && wide.abs() < PI)
}

#[cfg(test)]
mod tests;
