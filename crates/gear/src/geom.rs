//! Plane geometry the gear outlines are made of: points, segments (lines, arcs, fit point
//! splines) and closed outlines, with sampling for previews.
//!
//! A segment of a gear outline is what a sketch draws: a line, an arc, or a fit point spline (the
//! sketch's natural cubic through its points, [`natural_spline`]). The tooth module's outlines
//! (`solidcraft_feature_shaft_spline::outline::Outline`, lines, arcs and points on the true curve) become gear
//! outlines through [`Outline::from_teeth`].
//!
//! Not upstream: SolidCraft's gear library.

use crate::det;
use std::f64::consts::{PI, TAU};
use std::ops::{Add, Mul, Neg, Sub};

use solidcraft_feature_shaft_spline::Piece;
use solidcraft_feature_shaft_spline::outline::rotated;

/// A point or vector in the plane, millimetres.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct V2 {
    /// The x coordinate.
    pub x: f64,
    /// The y coordinate.
    pub y: f64,
}

impl V2 {
    /// The origin.
    pub const ZERO: V2 = V2 { x: 0.0, y: 0.0 };
    /// The point (`x`, `y`).
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
    /// The point at radius `r` and polar angle `a` (radians, counter-clockwise from +x).
    pub fn polar(r: f64, a: f64) -> Self {
        let (s, c) = det::sin_cos(a);
        Self { x: r * c, y: r * s }
    }
    /// The distance from the origin.
    pub fn len(self) -> f64 {
        det::hypot(self.x, self.y)
    }
    /// The polar angle (radians, counter-clockwise from +x).
    pub fn angle(self) -> f64 {
        det::atan2(self.y, self.x)
    }
    /// The dot product.
    pub fn dot(self, o: V2) -> f64 {
        self.x * o.x + self.y * o.y
    }
    /// The cross product's z component.
    pub fn cross(self, o: V2) -> f64 {
        self.x * o.y - self.y * o.x
    }
    /// The distance to `o`.
    pub fn dist(self, o: V2) -> f64 {
        (self - o).len()
    }
    /// Turned counter-clockwise by `a` radians about the origin.
    #[must_use]
    pub fn rot(self, a: f64) -> Self {
        let (s, c) = det::sin_cos(a);
        Self { x: self.x * c - self.y * s, y: self.x * s + self.y * c }
    }
    /// The unit vector in the same direction (the origin stays where it is).
    #[must_use]
    pub fn norm(self) -> Self {
        let l = self.len();
        if l > 0.0 { self * (1.0 / l) } else { self }
    }
    /// Mirrored across the x axis.
    #[must_use]
    pub fn flip_y(self) -> Self {
        Self { x: self.x, y: -self.y }
    }
    /// The point a fraction `t` of the way to `o`.
    #[must_use]
    pub fn lerp(self, o: V2, t: f64) -> Self {
        self + (o - self) * t
    }
    /// Whether both coordinates are finite.
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
    /// The tooth module's point.
    fn of(p: [f64; 2]) -> Self {
        let [x, y] = p;
        Self { x, y }
    }
}

impl Add for V2 {
    type Output = V2;
    fn add(self, o: V2) -> V2 {
        V2::new(self.x + o.x, self.y + o.y)
    }
}
impl Sub for V2 {
    type Output = V2;
    fn sub(self, o: V2) -> V2 {
        V2::new(self.x - o.x, self.y - o.y)
    }
}
impl Mul<f64> for V2 {
    type Output = V2;
    fn mul(self, k: f64) -> V2 {
        V2::new(self.x * k, self.y * k)
    }
}
impl Neg for V2 {
    type Output = V2;
    fn neg(self) -> V2 {
        V2::new(-self.x, -self.y)
    }
}

/// Each item of `s` with the next one.
fn pairs<T: Copy>(s: &[T]) -> impl Iterator<Item = (T, T)> + '_ {
    s.iter().copied().zip(s.iter().copied().skip(1))
}

/// Each item of `s` with the two after it.
fn triples<T: Copy>(s: &[T]) -> impl Iterator<Item = (T, T, T)> + '_ {
    s.iter().copied().zip(s.iter().copied().skip(1)).zip(s.iter().copied().skip(2)).map(|((a, b), c)| (a, b, c))
}

/// One piece of an outline, in the direction the outline runs.
#[derive(Clone, Debug, PartialEq)]
pub enum Seg {
    /// A straight line from the first point to the second.
    Line(V2, V2),
    /// An arc about `c` from `a` to `b`: counter-clockwise when `ccw`, else clockwise.
    Arc {
        /// The centre.
        c: V2,
        /// Where the arc starts.
        a: V2,
        /// Where it ends.
        b: V2,
        /// Whether it runs counter-clockwise.
        ccw: bool,
    },
    /// A fit point spline through the points, first to last.
    Spline(Vec<V2>),
    /// A whole circle (only as an outline of its own): its centre and radius.
    Circle(V2, f64),
}

impl Seg {
    /// Where the segment starts (an empty spline at the origin).
    pub fn start(&self) -> V2 {
        match self {
            Seg::Line(a, _) | Seg::Arc { a, .. } => *a,
            Seg::Spline(p) => p.first().copied().unwrap_or_default(),
            Seg::Circle(c, r) => *c + V2::new(*r, 0.0),
        }
    }
    /// Where the segment ends (an empty spline at the origin).
    pub fn end(&self) -> V2 {
        match self {
            Seg::Line(_, b) | Seg::Arc { b, .. } => *b,
            Seg::Spline(p) => p.last().copied().unwrap_or_default(),
            Seg::Circle(c, r) => *c + V2::new(*r, 0.0),
        }
    }
    /// Points along the segment, from its start to its end, `tol` the most a chord may stray from
    /// an arc. Splines are sampled as the sketch's fit point spline runs (see [`natural_spline`]).
    pub fn sample(&self, tol: f64, out: &mut Vec<V2>) {
        match self {
            Seg::Line(a, b) => {
                out.push(*a);
                out.push(*b);
            }
            Seg::Arc { c, a, b, ccw } => {
                let r = c.dist(*a);
                let a0 = (*a - *c).angle();
                let mut sweep = (*b - *c).angle() - a0;
                if sweep.is_finite() {
                    if *ccw {
                        while sweep <= 0.0 {
                            sweep += TAU;
                        }
                    } else {
                        while sweep >= 0.0 {
                            sweep -= TAU;
                        }
                    }
                }
                let n = arc_steps(r, sweep.abs(), tol);
                // The ends exactly (not recomputed from their angles), so pieces sampled end to
                // end close up.
                out.push(*a);
                for i in 1..n {
                    let t = a0 + sweep * i as f64 / n as f64;
                    out.push(*c + V2::polar(r, t));
                }
                out.push(*b);
            }
            Seg::Spline(p) => natural_spline(p, 6, out),
            Seg::Circle(c, r) => {
                let n = arc_steps(*r, TAU, tol);
                let first = *c + V2::polar(*r, 0.0);
                out.push(first);
                for i in 1..n {
                    out.push(*c + V2::polar(*r, TAU * i as f64 / n as f64));
                }
                // Closed exactly: the last point is the first.
                out.push(first);
            }
        }
    }
    /// The segment moved by `f`, which must be a rigid motion or a uniform scale (arcs stay arcs);
    /// `mirror` says whether `f` reverses orientation.
    #[must_use]
    pub fn map(&self, f: &dyn Fn(V2) -> V2, mirror: bool) -> Seg {
        match self {
            Seg::Line(a, b) => Seg::Line(f(*a), f(*b)),
            Seg::Arc { c, a, b, ccw } => Seg::Arc { c: f(*c), a: f(*a), b: f(*b), ccw: *ccw != mirror },
            Seg::Spline(p) => Seg::Spline(p.iter().map(|q| f(*q)).collect()),
            Seg::Circle(c, r) => {
                let k = f(*c + V2::new(*r, 0.0)).dist(f(*c));
                Seg::Circle(f(*c), k)
            }
        }
    }
    /// The same piece run the other way.
    #[must_use]
    pub fn reversed(&self) -> Seg {
        match self {
            Seg::Line(a, b) => Seg::Line(*b, *a),
            Seg::Arc { c, a, b, ccw } => Seg::Arc { c: *c, a: *b, b: *a, ccw: !*ccw },
            Seg::Spline(p) => Seg::Spline(p.iter().rev().copied().collect()),
            Seg::Circle(c, r) => Seg::Circle(*c, *r),
        }
    }
    /// A piece of a tooth module's outline turned by `turn` about the origin: arcs and lines as
    /// they are, a curve given as points as a fit point spline through them, a B-spline as a fit
    /// point spline through eight points of each of its polynomial pieces. None for a B-spline that
    /// is not one.
    fn of_piece(piece: &Piece, turn: f64) -> Option<Seg> {
        let at = |p: [f64; 2]| V2::of(rotated(p, turn));
        Some(match piece {
            Piece::Arc { centre, radius, start, sweep, .. } => {
                let c = at(*centre);
                Seg::Arc { c, a: c + V2::polar(*radius, start + turn), b: c + V2::polar(*radius, start + sweep + turn), ccw: *sweep >= 0.0 }
            }
            Piece::Line { from, to, .. } => Seg::Line(at(*from), at(*to)),
            Piece::Curve { points, .. } => Seg::Spline(points.iter().map(|p| at(*p)).collect()),
            Piece::Spline { degree, knots, control, .. } => {
                const PER_PIECE: u32 = 8;
                let breaks = solidcraft_feature_shaft_spline::bspline::breaks(*degree, knots, control).ok()?;
                let mut points = Vec::new();
                if let Some(&first) = breaks.first() {
                    points.push(first);
                }
                for (t0, t1) in pairs(&breaks) {
                    points.extend((1..=PER_PIECE).map(|i| t0 + (t1 - t0) * f64::from(i) / f64::from(PER_PIECE)));
                }
                let fit: Option<Vec<V2>> =
                    points.into_iter().map(|t| solidcraft_feature_shaft_spline::bspline::point(*degree, knots, control, t).ok().map(at)).collect();
                Seg::Spline(fit?)
            }
        })
    }
}

/// The most chords [`Seg::sample`] puts on one arc or circle. It bounds the work on a huge
/// circle at a fine tolerance, and there wins over `tol`: a whole circle of radius `r` is then
/// within r·(1 − cos(π / 720)) ≈ 9.5e-6 · r of its chords, which is under `tol` for every circle
/// up to `tol` / 9.5e-6 (about 105 mm at a tolerance of 1 µm).
pub const MOST_ARC_STEPS: usize = 720;

/// How many chords keep an arc of radius `r` turning through `sweep` within `tol` of it.
fn arc_steps(r: f64, sweep: f64, tol: f64) -> usize {
    let tol = tol.max(1e-6);
    let step = if r > tol { 2.0 * det::acos((1.0 - tol / r).clamp(-1.0, 1.0)) } else { PI };
    ((sweep / step.max(1e-3)).ceil() as usize).clamp(1, MOST_ARC_STEPS)
}

/// The curve a sketch's fit point spline makes through `p`: a natural cubic (zero curvature at
/// both ends) with chord-length parameters, as the sketch crate interpolates it; `n` points per
/// span, from `p[0]` on.
pub fn natural_spline(p: &[V2], n: usize, out: &mut Vec<V2>) {
    if p.len() < 3 {
        out.extend_from_slice(p);
        return;
    }
    // The chord lengths, and the second derivatives at the inner points (tridiagonal, Thomas
    // algorithm): forward elimination, then back substitution.
    let h: Vec<f64> = pairs(p).map(|(a, b)| a.dist(b).max(1e-12)).collect();
    let mut eliminated: Vec<(f64, V2)> = Vec::new();
    for (((a, b, c), (h0, h1)), hi) in triples(p).zip(pairs(&h)).zip(&h) {
        let diag = 2.0 * (h0 + h1);
        let rhs = ((c - b) * (1.0 / h1) - (b - a) * (1.0 / h0)) * 6.0;
        let row = match eliminated.last() {
            Some(&(d, r)) => {
                let w = hi / d;
                (diag - w * hi, rhs - r * w)
            }
            None => (diag, rhs),
        };
        eliminated.push(row);
    }
    let mut solved: Vec<V2> = Vec::new();
    let mut next: Option<V2> = None;
    for (&(d, r), h_next) in eliminated.iter().rev().zip(h.iter().skip(1).rev()) {
        let s = (r - next.map_or(V2::ZERO, |x| x * *h_next)) * (1.0 / d);
        solved.push(s);
        next = Some(s);
    }
    let second: Vec<V2> = std::iter::once(V2::ZERO).chain(solved.into_iter().rev()).chain(std::iter::once(V2::ZERO)).collect();
    if let Some(&first) = p.first() {
        out.push(first);
    }
    for (((p0, p1), hi), (s0, s1)) in pairs(p).zip(&h).zip(pairs(&second)) {
        let hi = *hi;
        let slope = (p1 - p0) * (1.0 / hi);
        let d0 = (slope - (s0 * 2.0 + s1) * (hi / 6.0)) * hi;
        let d1 = (slope + (s0 + s1 * 2.0) * (hi / 6.0)) * hi;
        for j in 1..=n {
            let s = j as f64 / n as f64;
            let (s2, s3) = (s * s, s * s * s);
            out.push(p0 * (2.0 * s3 - 3.0 * s2 + 1.0) + d0 * (s3 - 2.0 * s2 + s) + p1 * (3.0 * s2 - 2.0 * s3) + d1 * (s3 - s2));
        }
    }
}

/// The distance from `c` to the segment from `a` to `b`.
fn to_segment(c: V2, a: V2, b: V2) -> f64 {
    let e = b - a;
    let l2 = e.dot(e);
    let t = if l2 > 0.0 { ((c - a).dot(e) / l2).clamp(0.0, 1.0) } else { 0.0 };
    c.dist(a + e * t)
}

/// Fit points for one side of a tooth given as its half angle against radius, `half(r)`, with
/// `grade` taking 0..1 to the radii it runs over (bunched where the side bends hardest): as few
/// as keep the sketch's spline through them ([`natural_spline`]) within `tol` of the side, and
/// with no turn of more than 30° between neighbouring chords. (radius, half angle) pairs, from
/// `grade(0)` to `grade(1)`.
pub fn fit_profile(half: &dyn Fn(f64) -> f64, grade: &dyn Fn(f64) -> f64, tol: f64, min: usize, max: usize) -> Vec<(f64, f64)> {
    const DENSE: usize = 128;
    const LAST: f64 = DENSE as f64;
    let at = |s: f64| -> (f64, f64) {
        let r = grade(s);
        (r, half(r))
    };
    let dense: Vec<(f64, f64)> = (0..=DENSE).map(|i| at(i as f64 / LAST)).collect();
    let pts: Vec<V2> = dense.iter().map(|(r, h)| V2::polar(*r, *h)).collect();
    // A measure along the side, half its length and half its turning, so points crowd where it
    // bends.
    let length: Vec<f64> = std::iter::once(0.0)
        .chain(pairs(&pts).scan(0.0, |sum, (a, b)| {
            *sum += b.dist(a);
            Some(*sum)
        }))
        .collect();
    let turning: Vec<f64> = [0.0, 0.0]
        .into_iter()
        .chain(triples(&pts).scan(0.0, |sum, (a, b, c)| {
            let (u, v) = (b - a, c - b);
            *sum += det::atan2(u.cross(v), u.dot(v)).abs();
            Some(*sum)
        }))
        .collect();
    let total_l = length.last().copied().unwrap_or(0.0).max(1e-300);
    let total_t = turning.last().copied().unwrap_or(0.0);
    let measure: Vec<f64> =
        length.iter().zip(&turning).map(|(l, t)| if total_t > 1e-9 { 0.5 * l / total_l + 0.5 * t / total_t } else { l / total_l }).collect();
    // The dense parameter s at which the measure reaches u.
    let s_at = |u: f64| -> f64 {
        #[allow(clippy::manual_clamp)] // max and min, not clamp: they never panic
        let i = measure.partition_point(|m| *m < u).max(1).min(DENSE);
        let m0 = measure.get(i - 1).copied().unwrap_or(0.0);
        let m1 = measure.get(i).copied().unwrap_or(m0);
        let f = if m1 > m0 { ((u - m0) / (m1 - m0)).clamp(0.0, 1.0) } else { 0.0 };
        (i as f64 - 1.0 + f) / LAST
    };
    let first = dense.first().copied().unwrap_or_default();
    let last = dense.last().copied().unwrap_or_default();
    let (lowest, highest) = (min.max(1), max.max(min.max(1)));
    let mut best = Vec::new();
    for n in lowest..=highest {
        let ss: Vec<f64> = (0..=n)
            .map(|j| {
                let t = j as f64 / n as f64;
                // Somewhat closer together at the ends, where the spline's free ends sag most.
                let u = 0.6 * t + 0.4 * (1.0 - det::cos(PI * t)) / 2.0;
                if j == 0 {
                    0.0
                } else if j == n {
                    1.0
                } else {
                    s_at(u)
                }
            })
            .collect();
        // Between the dense samples by a straight line while searching (they are close enough
        // to judge the count by); the points returned are exact.
        let between = |s: f64| -> (f64, f64) {
            #[allow(clippy::manual_clamp)] // max and min, not clamp: they never panic
            let x = (s * LAST).max(0.0).min(LAST);
            let i = (x.floor() as usize).min(DENSE - 1);
            let f = x - i as f64;
            let p0 = dense.get(i).copied().unwrap_or_default();
            let p1 = dense.get(i + 1).copied().unwrap_or(p0);
            (p0.0 + (p1.0 - p0.0) * f, p0.1 + (p1.1 - p0.1) * f)
        };
        let q: Vec<V2> = ss
            .iter()
            .map(|s| {
                let (r, h) = between(*s);
                V2::polar(r, h)
            })
            .collect();
        let sharpest = triples(&q)
            .map(|(a, b, c)| {
                let (u, v) = (b - a, c - b);
                det::atan2(u.cross(v), u.dot(v)).abs()
            })
            .fold(0.0, f64::max);
        let mut curve = Vec::new();
        match q.as_slice() {
            [a, b] => curve.extend((0..=8).map(|i| a.lerp(*b, f64::from(i) / 8.0))),
            _ => natural_spline(&q, 8, &mut curve),
        }
        let mut worst: f64 = 0.0;
        for (j, (s0, s1)) in pairs(&ss).enumerate() {
            let lo = ((s0 * LAST).floor() as usize).saturating_sub(2);
            let hi = ((s1 * LAST).ceil() as usize + 2).min(DENSE);
            for c in curve.iter().skip(j * 8).take(9) {
                let d = pairs(&pts).skip(lo).take(hi.saturating_sub(lo)).map(|(a, b)| to_segment(*c, a, b)).fold(f64::INFINITY, f64::min);
                worst = worst.max(d);
            }
            // And the side from the curve: a side that runs out and back between two points the
            // curve passes near stays far from it (the curve's pieces either side of this one
            // count, a side point by a knot being nearest one of them).
            let near = curve.iter().skip(j.saturating_sub(1) * 8).take(if j == 0 { 17 } else { 25 }).copied().collect::<Vec<V2>>();
            let (from, to) = (((s0 * LAST).ceil() as usize).min(DENSE), ((s1 * LAST).floor() as usize).min(DENSE));
            for p in pts.iter().take(to + 1).skip(from) {
                let d = pairs(&near).map(|(a, b)| to_segment(*p, a, b)).fold(f64::INFINITY, f64::min);
                worst = worst.max(d);
            }
        }
        let done = worst <= tol && sharpest <= 30f64.to_radians();
        if done || n >= highest {
            best = ss
                .iter()
                .map(|s| {
                    if *s == 0.0 {
                        first
                    } else if *s == 1.0 {
                        last
                    } else {
                        at(*s)
                    }
                })
                .collect();
            break;
        }
    }
    best
}

/// A closed outline: segments end to end, the last ending where the first starts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outline {
    /// The segments, in order.
    pub segs: Vec<Seg>,
}

impl Outline {
    /// A whole circle about `c` of radius `r`.
    pub fn circle(c: V2, r: f64) -> Self {
        Self { segs: vec![Seg::Circle(c, r)] }
    }
    /// The outline of a tooth module's part (`solidcraft_feature_shaft_spline::outline::Outline`), every tooth, the
    /// whole turned by `phase` about the origin: the pieces of each tooth one segment each
    /// ([`Seg`] says how), each segment's start snapped onto the end of the one before. None when
    /// a B-spline piece is not one.
    pub fn from_teeth(o: &solidcraft_feature_shaft_spline::Outline, phase: f64) -> Option<Outline> {
        let mut segs = Vec::new();
        for k in 0..o.teeth() {
            let turn = phase + o.pitch_angle() * f64::from(k);
            for piece in o.tooth() {
                segs.push(Seg::of_piece(piece, turn)?);
            }
        }
        crate::involute::join_ends(&mut segs);
        Some(Outline { segs })
    }
    /// Points round the outline (closed: the last equals the first).
    pub fn polyline(&self, tol: f64) -> Vec<V2> {
        let mut out = Vec::new();
        for s in &self.segs {
            let mut pts = Vec::new();
            s.sample(tol, &mut pts);
            let skip = usize::from(!out.is_empty());
            out.extend(pts.into_iter().skip(skip));
        }
        out
    }
    /// The outline moved by `f` (see [`Seg::map`]); a mirror runs it the other way round, so
    /// that it keeps its sense.
    #[must_use]
    pub fn map(&self, f: &dyn Fn(V2) -> V2, mirror: bool) -> Outline {
        let mut segs: Vec<Seg> = self.segs.iter().map(|s| s.map(f, mirror)).collect();
        if mirror {
            segs = segs.iter().rev().map(Seg::reversed).collect();
        }
        Outline { segs }
    }
    /// Turned counter-clockwise by `a` radians about the origin.
    #[must_use]
    pub fn rotated(&self, a: f64) -> Outline {
        self.map(&|p| p.rot(a), false)
    }
    /// Moved by `d`.
    #[must_use]
    pub fn translated(&self, d: V2) -> Outline {
        self.map(&|p| p + d, false)
    }
    /// Scaled by `k` about the origin.
    #[must_use]
    pub fn scaled(&self, k: f64) -> Outline {
        self.map(&|p| p * k, false)
    }
    /// The largest distance from the origin among the outline's sample points.
    pub fn max_radius(&self) -> f64 {
        self.polyline(0.05).iter().map(|p| p.len()).fold(0.0, f64::max)
    }
    /// Signed area (positive counter-clockwise) of the sampled outline.
    pub fn area(&self) -> f64 {
        let p = self.polyline(0.01);
        pairs(&p).map(|(a, b)| a.cross(b)).sum::<f64>() * 0.5
    }
}

/// A planar region: an outer outline and the holes in it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Region {
    /// The outer outlines.
    pub outer: Vec<Outline>,
    /// The holes.
    pub holes: Vec<Outline>,
}

/// The involute function: tan a − a.
pub fn inv(a: f64) -> f64 {
    solidcraft_feature_shaft_spline::involute::inv(a)
}

/// The angle whose involute function is `v` (0 ≤ v < ~2), by Newton's method.
pub fn inv_inv(v: f64) -> f64 {
    if v <= 0.0 {
        return 0.0;
    }
    // Cheng's starting guess, then Newton on tan a − a − v (derivative tan² a).
    let mut a = det::cbrt(3.0 * v) - 0.2 * det::powf(v, 1.0 / 3.0) * det::powf(v, 2.0 / 3.0).min(1.0);
    a = a.clamp(1e-6, 1.5);
    for _ in 0..50 {
        let t = det::tan(a);
        let f = t - a - v;
        let d = t * t;
        if d <= 0.0 {
            break;
        }
        #[allow(clippy::manual_clamp)] // max and min, not clamp: they never panic
        let next = (a - f / d).max(1e-9).min(std::f64::consts::FRAC_PI_2);
        if (next - a).abs() < 1e-15 {
            a = next;
            break;
        }
        a = next;
    }
    a
}

/// Wraps an angle into (−π, π].
pub fn wrap(a: f64) -> f64 {
    let mut a = a % TAU;
    if a > PI {
        a -= TAU;
    } else if a <= -PI {
        a += TAU;
    }
    a
}

/// Wraps `a` into (−period/2, period/2].
pub fn wrap_period(a: f64, period: f64) -> f64 {
    let mut a = a % period;
    if a > period / 2.0 {
        a -= period;
    } else if a <= -period / 2.0 {
        a += period;
    }
    a
}
