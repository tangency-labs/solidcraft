//! The certificate that a ball carried along a path sweeps an embedded canal: the pipe of the
//! ball's radius `r` about the path neither folds (the path bends nowhere as tight as `r`) nor
//! comes back through itself (no two of its cross-section discs meet). Nothing is sampled: a
//! path is accepted only on enclosures, and a sample is used only to name a refusal.
//!
//! The canal (every point within `r` of the path) is the pipe (the union of the discs of radius
//! `r` square to the path at each of its points) with a half ball on each end: the nearest point
//! of the path to a point within `r` of it is an end or a point whose disc holds it. The pipe
//! is an embedded solid when its discs are disjoint and it does not fold.
//!
//! - **Fold.** The discs at nearby points cross where the path's curvature `κ` reaches `1/r`
//!   (Maekawa, Patrikalakis, Sakkalis and Yu, "Analysis and applications of pipe surfaces",
//!   CAGD 15(5), 1998). Each Bézier piece of the path (lines and arcs exact, splines by knot
//!   insertion [1, A5.6]) is enclosed in rounded interval arithmetic: its homogeneous control
//!   points `(X, W)` and their hodographs bound `X, X', X''` and `W, W', W''`, so
//!   `C' = (X' − W' C) / W` and `C'' = (X'' − 2 W' C' − W'' C) / W` (`C = X / W` in the hull of
//!   the Euclidean control points, the weights positive), and `κ = |C' × C''| / |C'|³` is
//!   bounded above. A piece whose bound does not prove `κ r < 1` is halved (de Casteljau).
//!   A line's curvature is 0 and an arc's `1/R`, exactly.
//! - **Coming back.** Two discs, at `a` and `b` with unit tangents `Ta`, `Tb`, can meet only if
//!   `|b − a| ≤ 2r` and `|(b − a) · Ta| ≤ r |Ta × Tb|` and `|(b − a) · Tb| ≤ r |Ta × Tb|`: a
//!   common point `x` has `(x − a) · Ta = 0`, and `x − b`, square to `Tb` and at most `r` long,
//!   meets `Ta` at most `r` times its part square to `Tb`, `|Ta × Tb|`.
//!   - Near: points at most `s* = π / (2 κmax)` apart along the path never have meeting discs.
//!     The tangent turns by at most `κ u` over a length `u`, so `(b − a) · Ta ≥ ∫₀ˢ cos κu du
//!     = sin(κs)/κ` and `|Ta × Tb| ≤ sin(κs)` while `κs ≤ π/2`; meeting discs would need
//!     `1/κ ≤ r`, which the fold check has ruled out.
//!   - Far: each pair of pieces further apart than `s*` along the path is cleared by the
//!     enclosures (their boxes more than `2r` apart, or the tangent condition failing on them
//!     both), halving the longer piece until it is. A pair still unresolved at the depth limit
//!     is refused: by name ("comes back within the ball's diameter") when their middles are
//!     within `2r`, otherwise as not proved.
//! - **Corners.** The pieces must meet end to end, tangent to within the tolerance (`r` times
//!   the angle between their tangents at most the tolerance), or the pipe would fold at the
//!   corner.
//!
//! Bounded work: at most [`MAX_DEPTH`] halvings of one piece and [`BUDGET`] pair tests.
//!
//! References: [1] L. Piegl, W. Tiller, *The NURBS Book*, 2nd ed., Springer (1997), A5.6;
//! [2] G. Farin, *Curves and Surfaces for CAGD*, 5th ed. (2002), hodographs and the convex
//! hull property.

use crate::blend::fillet_section::interval::{sin_cos_certified, Ivl};
use crate::eval::geometry::Curve;

/// A homogeneous control point, `[x w, y w, z w, w]`.
pub(crate) type H = [Ivl; 4];

/// The most halvings of one piece.
pub const MAX_DEPTH: u32 = 24;

/// The most pair tests over one path.
pub const BUDGET: usize = 1 << 18;

/// Why a canal is not certified.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The path bends as tight as the ball somewhere: its pipe would fold.
    Bends,
    /// The path comes back within the ball's diameter of itself: its pipe would pass through
    /// itself.
    ComesBack,
    /// Two pieces of the path, two curves or two Bézier pieces of one curve, do not meet end to
    /// end and tangent.
    Corner,
    /// A curve kind with no Bézier form here, a weight that is not positive, or a degenerate
    /// tangent.
    Kind,
    /// The enclosures did not settle it within the work bounds.
    Unproved,
    /// A tolerance that is not a finite number at least 0.
    Tolerance,
}

impl Refusal {
    /// The reason, for an error message.
    #[must_use]
    pub fn reason(self) -> &'static str {
        match self {
            Self::Bends => "swept volume along a curve: the path bends tighter than the tool reaches, so its canal would fold through itself",
            Self::ComesBack => "swept volume along a curve: the path comes back within the tool's diameter of itself, so its canal would pass through itself; not swept yet",
            Self::Corner => "swept volume along a curve: the path's pieces do not meet end to end and tangent (a corner, between curves or inside one), so its canal would fold there",
            Self::Kind => "swept volume along a curve: a path piece that is not a line, an arc or a spline with positive weights",
            Self::Tolerance => "swept volume along a curve: the tolerance is not a finite number at least 0",
            Self::Unproved => "swept volume along a curve: the path could not be proved clear of itself by the tool's diameter",
        }
    }
}

/// What a certified canal proved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clearance {
    /// An upper bound of the path's curvature, below `1 / r`.
    pub curvature: f64,
    /// The pieces the path was cut into to prove it.
    pub pieces: usize,
    /// The pair tests made.
    pub pairs: usize,
}

fn ivl(x: f64) -> Ivl {
    Ivl::from(x)
}

/// A piece of the path: a Bézier net over its own `[0, 1]`.
#[derive(Clone, Debug)]
struct Cell {
    net: Vec<H>,
    /// A line's or an arc's curvature, known exactly.
    exact: Option<f64>,
    depth: u32,
    /// Upper bounds of the path's length from its leaf's start to this cell's start, and from
    /// this cell's end to its leaf's end.
    before: f64,
    after: f64,
}

/// Enclosures over a cell.
#[derive(Clone, Copy, Debug)]
struct Bounds {
    /// Every point of the cell.
    point: [Ivl; 3],
    /// Every unit tangent.
    tangent: [Ivl; 3],
    /// An upper bound of its length.
    length: f64,
    /// An upper bound of its curvature.
    curvature: f64,
}

/// `f` on the matching coordinates of `a` and `b`.
fn zip3(a: [Ivl; 3], b: [Ivl; 3], f: impl Fn(Ivl, Ivl) -> Ivl) -> [Ivl; 3] {
    let ([a0, a1, a2], [b0, b1, b2]) = (a, b);
    [f(a0, b0), f(a1, b1), f(a2, b2)]
}

/// `f` on the matching coordinates of `a` and `b`.
fn zip4(a: H, b: H, f: impl Fn(Ivl, Ivl) -> Ivl) -> H {
    let ([a0, a1, a2, a3], [b0, b1, b2, b3]) = (a, b);
    [f(a0, b0), f(a1, b1), f(a2, b2), f(a3, b3)]
}

/// The Euclidean part `[x w, y w, z w]` of a homogeneous point.
fn xyz(h: H) -> [Ivl; 3] {
    let [x, y, z, _] = h;
    [x, y, z]
}

fn hull3(a: [Ivl; 3], b: [Ivl; 3]) -> [Ivl; 3] {
    zip3(a, b, Ivl::hull)
}

fn cross(a: [Ivl; 3], b: [Ivl; 3]) -> [Ivl; 3] {
    let ([a0, a1, a2], [b0, b1, b2]) = (a, b);
    [a1 * b2 - a2 * b1, a2 * b0 - a0 * b2, a0 * b1 - a1 * b0]
}

fn dot(a: [Ivl; 3], b: [Ivl; 3]) -> Ivl {
    let [x, y, z] = zip3(a, b, |p, q| p * q);
    x + y + z
}

/// The squared length of every vector in the box `a`.
fn square_norm(a: [Ivl; 3]) -> Ivl {
    let [x, y, z] = a;
    x.square() + y.square() + z.square()
}

/// The range of `net`'s coefficients, a bound of its polynomial (the convex hull property).
fn range(net: &[H]) -> Option<H> {
    let first = *net.first()?;
    Some(net.iter().fold(first, |acc, h| zip4(acc, *h, Ivl::hull)))
}

/// The cell's enclosures; `None` where a weight is not positive or the tangent may vanish.
fn bounds(cell: &Cell) -> Option<Bounds> {
    let net = &cell.net;
    let p = net.len().checked_sub(1)?;
    if p == 0 || net.iter().any(|&[_, _, _, w]| !w.is_positive()) {
        return None;
    }
    // the curve lies in the hull of its Euclidean control points
    let mut point: Option<[Ivl; 3]> = None;
    for h in net {
        let [_, _, _, w] = *h;
        let e = xyz(*h).map(|x| x / w);
        point = Some(point.map_or(e, |b| hull3(b, e)));
    }
    let point = point?;
    let pf = ivl(p as f64);
    let d1: Vec<H> = net
        .windows(2)
        .filter_map(|w| match w {
            [a, b] => Some(zip4(*b, *a, |q, p| (q - p) * pf)),
            _ => None,
        })
        .collect();
    let d2: Vec<H> = if p >= 2 {
        let pf2 = ivl((p * (p - 1)) as f64);
        net.windows(3)
            .filter_map(|w| match w {
                [a, b, c] => Some(zip4(
                    zip4(*c, *b, |z, y| z - y),
                    zip4(*b, *a, |y, x| y - x),
                    |u, v| (u - v) * pf2,
                )),
                _ => None,
            })
            .collect()
    } else {
        vec![[ivl(0.0); 4]]
    };
    let ([.., w], r1, r2) = (range(net)?, range(&d1)?, range(&d2)?);
    let polynomial = net.iter().all(|&[.., w]| w == ivl(1.0));
    let (c1, c2) = if polynomial {
        (xyz(r1), xyz(r2))
    } else {
        let ([.., w1], [.., w2]) = (r1, r2);
        let c1 = zip3(xyz(r1), point, |d, c| (d - w1 * c) / w);
        let c2 = zip3(
            zip3(xyz(r2), c1, |d, c| d - ivl(2.0) * w1 * c),
            point,
            |d, c| (d - w2 * c) / w,
        );
        (c1, c2)
    };
    let speed = square_norm(c1).sqrt();
    if !speed.is_positive() || !speed.is_finite() {
        return None;
    }
    let curvature = match cell.exact {
        Some(k) => k,
        None => (square_norm(cross(c1, c2)).sqrt() / (speed * speed * speed)).hi,
    };
    let inverse = ivl(1.0) / speed;
    let tangent = c1.map(|c| {
        let t = c * inverse;
        Ivl::new(t.lo.max(-1.0), t.hi.min(1.0))
    });
    if !curvature.is_finite() {
        return None;
    }
    Some(Bounds {
        point,
        tangent,
        length: speed.hi,
        curvature,
    })
}

/// De Casteljau at `u`: the nets over `[0, u]` and `[u, 1]`.
fn split(net: &[H], u: Ivl) -> (Vec<H>, Vec<H>) {
    let v = ivl(1.0) - u;
    let mut level = net.to_vec();
    let mut left: Vec<H> = level.first().copied().into_iter().collect();
    let mut right: Vec<H> = level.last().copied().into_iter().collect();
    while level.len() > 1 {
        level = level
            .windows(2)
            .filter_map(|w| match w {
                [a, b] => Some(zip4(*a, *b, |p, q| p * v + q * u)),
                _ => None,
            })
            .collect();
        left.extend(level.first().copied());
        right.extend(level.last().copied());
    }
    right.reverse();
    (left, right)
}

fn halve(cell: &Cell) -> (Cell, Cell) {
    let (a, b) = split(&cell.net, ivl(0.5));
    let child = |net: Vec<H>| Cell {
        net,
        exact: cell.exact,
        depth: cell.depth + 1,
        before: 0.0,
        after: 0.0,
    };
    let (mut first, mut second) = (child(a), child(b));
    // a half's own bound where it has one, else the whole's (a piece of a curve is no longer
    // than the curve), else none: a cell whose enclosure is too wide to bound it (a rational
    // piece whose weights swing) is halved until it is
    let whole = bounds(cell).map_or(f64::INFINITY, |b| b.length);
    let length = |c: &Cell| bounds(c).map_or(whole, |b| b.length.min(whole));
    let (la, lb) = (length(&first), length(&second));
    first.before = cell.before;
    first.after = (ivl(cell.after) + ivl(lb)).hi;
    second.before = (ivl(cell.before) + ivl(la)).hi;
    second.after = cell.after;
    (first, second)
}

/// The Bézier pieces of a B-spline of degree `p` on `knots` (clamped), homogeneous, each with
/// its knot span [1, A5.6], in intervals.
pub(crate) fn bezier_pieces(p: usize, knots: &[f64], pts: &[H]) -> Option<Vec<([f64; 2], Vec<H>)>> {
    let kn = |i: usize| knots.get(i).copied();
    let m = knots.len().checked_sub(1)?;
    if p == 0 || knots.len() != pts.len() + p + 1 || pts.len() <= p {
        return None;
    }
    let (first, last) = (kn(0)?, kn(m)?);
    if (0..=p).any(|i| kn(i) != Some(first) || kn(m - i) != Some(last)) || first >= last {
        return None;
    }
    let zero = [ivl(0.0); 4];
    let mix = |alpha: Ivl, x: H, y: H| -> H {
        let beta = ivl(1.0) - alpha;
        zip4(x, y, |p, q| alpha * p + beta * q)
    };
    let mut pieces = Vec::new();
    let mut q: Vec<H> = pts.get(..=p)?.to_vec();
    let (mut a, mut b) = (p, p + 1);
    while b < m {
        let i = b;
        while b < m && kn(b + 1) == kn(b) {
            b += 1;
        }
        let mult = b - i + 1;
        let mut next = vec![zero; p + 1];
        if mult < p {
            let numer = ivl(kn(b)?) - ivl(kn(a)?);
            let mut alphas = vec![ivl(0.0); p + 1];
            for j in (mult + 1..=p).rev() {
                *alphas.get_mut(j - mult - 1)? = numer / (ivl(kn(a + j)?) - ivl(kn(a)?));
            }
            let r = p - mult;
            for j in 1..=r {
                let (save, s) = (r - j, mult + j);
                for k in (s..=p).rev() {
                    let alpha = *alphas.get(k - s)?;
                    *q.get_mut(k)? = mix(alpha, *q.get(k)?, *q.get(k - 1)?);
                }
                *next.get_mut(save)? = *q.get(p)?;
            }
        }
        let span = [kn(a)?, kn(b)?];
        pieces.push((span, std::mem::take(&mut q)));
        if b < m {
            for k in p - mult.min(p)..=p {
                *next.get_mut(k)? = *pts.get(b - p + k)?;
            }
            q = next;
            a = b;
            b += 1;
        }
    }
    Some(pieces)
}

/// The nets of a spline's pieces inside `interval`.
fn spline_cells(knots: &[f64], pts: &[H], interval: [f64; 2]) -> Result<Vec<Cell>, Refusal> {
    let p = knots
        .len()
        .checked_sub(pts.len() + 1)
        .ok_or(Refusal::Kind)?;
    let pieces = bezier_pieces(p, knots, pts).ok_or(Refusal::Kind)?;
    let [t0, t1] = interval;
    let mut out = Vec::new();
    for ([a, b], net) in pieces {
        if b <= t0 || a >= t1 || b <= a {
            continue;
        }
        let mut net = net;
        // trim to the interval: [a, b] to [max(a, t0), min(b, t1)]
        let (lo, hi) = (a.max(t0), b.min(t1));
        if hi < b {
            let u = (ivl(hi) - ivl(a)) / (ivl(b) - ivl(a));
            net = split(&net, u).0;
        }
        if lo > a {
            let u = (ivl(lo) - ivl(a)) / (ivl(hi) - ivl(a));
            net = split(&net, u).1;
        }
        out.push(Cell {
            net,
            exact: None,
            depth: 0,
            before: 0.0,
            after: 0.0,
        });
    }
    Ok(out)
}

/// The cells of one path piece over `interval`.
fn cells(curve: &Curve, interval: [f64; 2]) -> Result<Vec<Cell>, Refusal> {
    let cell = |net: Vec<H>, exact: Option<f64>| Cell {
        net,
        exact,
        depth: 0,
        before: 0.0,
        after: 0.0,
    };
    let [t0, t1] = interval;
    if t1.partial_cmp(&t0) != Some(std::cmp::Ordering::Greater) {
        return Err(Refusal::Kind);
    }
    match curve {
        Curve::Line { start, end } => {
            let at = |t: f64| -> H {
                let t = ivl(t);
                let [x, y, z] = zip3(start.map(ivl), end.map(ivl), |a, b| a + t * (b - a));
                [x, y, z, ivl(1.0)]
            };
            Ok(vec![cell(vec![at(t0), at(t1)], Some(0.0))])
        }
        Curve::Circle { frame, radius } => {
            if radius.is_nan() || *radius <= 0.0 {
                return Err(Refusal::Kind);
            }
            // quadratic arcs of at most a quarter turn: ends on the circle, the middle point
            // at `R / cos h` with the weight `cos h` (h the half angle)
            let turns = ((t1 - t0) / std::f64::consts::FRAC_PI_2).ceil().max(1.0);
            let n = turns as usize;
            let on = |angle: Ivl, scale: Ivl| -> [Ivl; 3] {
                let (s, c) = sin_cos_certified(angle);
                let dir = zip3(frame.x_axis.map(ivl), frame.y_axis.map(ivl), |x, y| {
                    c * x + s * y
                });
                zip3(frame.origin.map(ivl), dir, |o, d| {
                    o + ivl(*radius) * scale * d
                })
            };
            let mut out = Vec::new();
            for i in 0..n {
                let a = ivl(t0) + (ivl(t1) - ivl(t0)) * ivl(i as f64) / ivl(n as f64);
                let b = ivl(t0) + (ivl(t1) - ivl(t0)) * ivl((i + 1) as f64) / ivl(n as f64);
                let half = (b - a) * ivl(0.5);
                let (_, cos_h) = sin_cos_certified(half);
                if !cos_h.is_positive() {
                    return Err(Refusal::Kind);
                }
                let p0 = on(a, ivl(1.0));
                let p2 = on(b, ivl(1.0));
                let p1 = on(a + half, ivl(1.0) / cos_h);
                let w = |p: [Ivl; 3], w: Ivl| -> H {
                    let [x, y, z] = p.map(|c| c * w);
                    [x, y, z, w]
                };
                out.push(cell(
                    vec![w(p0, ivl(1.0)), w(p1, cos_h), w(p2, ivl(1.0))],
                    Some((ivl(1.0) / ivl(*radius)).hi),
                ));
            }
            Ok(out)
        }
        Curve::Polyline { points } => {
            let mut out = Vec::new();
            for (i, w) in points.windows(2).enumerate() {
                let (a, b) = (i as f64, (i + 1) as f64);
                let [start, end] = w else { continue };
                if b <= t0 || a >= t1 {
                    continue;
                }
                let line = Curve::Line {
                    start: *start,
                    end: *end,
                };
                out.extend(cells(&line, [t0.max(a) - a, t1.min(b) - a])?);
            }
            Ok(out)
        }
        Curve::Spline { knots, points } => {
            let pts: Vec<H> = points
                .iter()
                .map(|&[x, y, z]| [ivl(x), ivl(y), ivl(z), ivl(1.0)])
                .collect();
            spline_cells(knots, &pts, interval)
        }
        Curve::RationalSpline { knots, homogeneous } => {
            let pts: Vec<H> = homogeneous.iter().map(|h| h.map(ivl)).collect();
            spline_cells(knots, &pts, interval)
        }
        _ => Err(Refusal::Kind),
    }
}

/// The middle (as numbers) of a cell's end point and its unit tangent there, at its start or
/// its end.
fn end_of(cell: &Cell, at_start: bool) -> Option<([f64; 3], [f64; 3])> {
    let pts: Vec<[f64; 3]> = cell
        .net
        .iter()
        .map(|&[x, y, z, w]| [x.mid() / w.mid(), y.mid() / w.mid(), z.mid() / w.mid()])
        .collect();
    let ordered: Vec<[f64; 3]> = if at_start {
        pts
    } else {
        pts.into_iter().rev().collect()
    };
    let p = *ordered.first()?;
    let d = ordered.iter().skip(1).find_map(|q| {
        let d = sub(*q, p);
        let n = norm(d);
        (n > 0.0).then(|| d.map(|x| x / n))
    })?;
    let t = if at_start { d } else { d.map(|x| -x) };
    Some((p, t))
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    let ([a0, a1, a2], [b0, b1, b2]) = (a, b);
    [a0 - b0, a1 - b1, a2 - b2]
}

fn norm(a: [f64; 3]) -> f64 {
    let [x, y, z] = a;
    crate::math::det::sqrt(x * x + y * y + z * z)
}

/// Whether the discs of radius `r` square to the path at the points of `a` and `b` are proved
/// apart.
fn apart(a: &Bounds, b: &Bounds, r: f64, tolerance: f64) -> bool {
    let d = zip3(b.point, a.point, |q, p| q - p);
    let gap = square_norm(d).sqrt().lo;
    if gap > 2.0 * r + tolerance {
        return true;
    }
    let sine = square_norm(cross(a.tangent, b.tangent)).sqrt().hi;
    let reach = (ivl(r) * ivl(sine)).hi + tolerance;
    dot(d, a.tangent).mig() > reach || dot(d, b.tangent).mig() > reach
}

/// Certifies that the canal of a ball of radius `radius` along `path` (curves end to end, each
/// over its parameter interval) is embedded: the path bends nowhere as tight as the ball and
/// comes nowhere back within its diameter of itself (see the module notes). `tolerance` is the
/// body's: corners and gaps within it are taken as smooth.
///
/// # Errors
/// The [`Refusal`]: why the canal is not certified.
pub fn canal_clear(
    path: &[(Curve, [f64; 2])],
    radius: f64,
    tolerance: f64,
) -> Result<Clearance, Refusal> {
    if radius.is_nan() || radius <= 0.0 || path.is_empty() {
        return Err(Refusal::Kind);
    }
    if !tolerance.is_finite() || tolerance < 0.0 {
        return Err(Refusal::Tolerance);
    }
    // the pieces, end to end and tangent: every pair of neighbouring cells, between two curves
    // and between the Bézier pieces of one curve at its knots alike (a degree-1 spline's corner
    // is a knot of one curve)
    let mut roots: Vec<Cell> = Vec::new();
    for (curve, interval) in path {
        let cs = cells(curve, *interval)?;
        // a piece with no cells over its interval (an interval off its curve) is no path
        if cs.is_empty() {
            return Err(Refusal::Kind);
        }
        roots.extend(cs);
    }
    for pair in roots.windows(2) {
        let [last, first] = pair else {
            continue;
        };
        let (Some((p, s)), Some((q, t))) = (end_of(last, false), end_of(first, true)) else {
            return Err(Refusal::Kind);
        };
        let gap = norm(sub(q, p));
        let turn = {
            let ([s0, s1, s2], [t0, t1, t2]) = (s, t);
            let sine = norm([s1 * t2 - s2 * t1, s2 * t0 - s0 * t2, s0 * t1 - s1 * t0]);
            crate::math::det::atan2(sine, s0 * t0 + s1 * t1 + s2 * t2)
        };
        // a gap or a turn that is not a number is no join either
        let joined = gap <= tolerance && radius * turn <= tolerance;
        if !joined {
            return Err(Refusal::Corner);
        }
    }
    // the fold: halve until each leaf's curvature bound is below 1/r
    let mut leaves: Vec<(Cell, Bounds)> = Vec::new();
    let mut stack: Vec<Cell> = roots.into_iter().rev().collect();
    let mut target = f64::INFINITY;
    let mut rounds = 0;
    loop {
        while let Some(cell) = stack.pop() {
            let b = bounds(&cell);
            let settled = b.is_some_and(|b| b.curvature * radius < 1.0 && b.length <= target);
            if let (true, Some(b)) = (settled, b) {
                // a leaf's lengths before and after it are counted from the leaf itself
                leaves.push((
                    Cell {
                        before: 0.0,
                        after: 0.0,
                        ..cell
                    },
                    b,
                ));
                continue;
            }
            let halves = (cell.depth < MAX_DEPTH).then(|| halve(&cell));
            let Some((first, second)) = halves else {
                // a cell this small: its bound is as good as a sample there
                let bends = bounds(&cell).is_some_and(|b| b.curvature * radius >= 1.0);
                return Err(if bends {
                    Refusal::Bends
                } else {
                    Refusal::Unproved
                });
            };
            stack.push(second);
            stack.push(first);
        }
        let kappa = leaves.iter().map(|(_, b)| b.curvature).fold(0.0, f64::max);
        // s* = π / (2 κ), rounded down
        let near = if kappa > 0.0 {
            (Ivl::checked(core::f64::consts::PI, core::f64::consts::PI) / (ivl(2.0) * ivl(kappa)))
                .lo
        } else {
            f64::INFINITY
        };
        if leaves.iter().all(|(_, b)| b.length <= 0.5 * near) {
            return pairs(&leaves, near, radius, tolerance).map(|pairs| Clearance {
                curvature: kappa,
                pieces: leaves.len(),
                pairs,
            });
        }
        rounds += 1;
        if rounds > 8 {
            return Err(Refusal::Unproved);
        }
        target = 0.5 * near;
        stack = std::mem::take(&mut leaves)
            .into_iter()
            .rev()
            .map(|(c, _)| c)
            .collect();
    }
}

/// The far pairs of `leaves` (in order along the path, each at most `near / 2` long) proved
/// apart; the pair tests made.
fn pairs(leaves: &[(Cell, Bounds)], near: f64, r: f64, tolerance: f64) -> Result<usize, Refusal> {
    let n = leaves.len();
    // upper bounds of the length between leaf i's end and leaf j's start: sums of the leaves
    // between, rounded up
    let mut prefix = vec![ivl(0.0)];
    let mut sum = ivl(0.0);
    for (_, b) in leaves {
        sum = sum + ivl(b.length);
        prefix.push(sum);
    }
    let between = |i: usize, j: usize| -> f64 {
        match (prefix.get(j), prefix.get(i + 1)) {
            (Some(&a), Some(&b)) => (a - b).hi.max(0.0),
            _ => f64::INFINITY,
        }
    };
    let mut tests = 0usize;
    let mut work: Vec<(Cell, Bounds, Cell, Bounds, f64)> = Vec::new();
    // the length from leaf i's start to leaf j's end only grows with j, and shrinks as i
    // moves on: the pairs within `near` along the path are a run from i + 2, whose end only
    // moves forward, skipped in one step (so the scan does no work the budget does not count)
    let within = |i: usize, j: usize| -> bool {
        match (leaves.get(i), leaves.get(j)) {
            (Some((_, ab)), Some((_, bb))) => {
                (ivl(ab.length) + ivl(between(i, j)) + ivl(bb.length)).hi <= near
            }
            _ => false,
        }
    };
    let mut first = 0usize;
    for i in 0..n {
        first = first.max(i + 2);
        while first < n && within(i, first) {
            first += 1;
        }
        for j in first..n {
            let gap = between(i, j);
            let (Some((a, ab)), Some((b, bb))) = (leaves.get(i), leaves.get(j)) else {
                return Err(Refusal::Unproved);
            };
            work.push((a.clone(), *ab, b.clone(), *bb, gap));
            while let Some((a, ab, b, bb, gap)) = work.pop() {
                tests += 1;
                if tests > BUDGET {
                    return Err(Refusal::Unproved);
                }
                let along =
                    ivl(ab.length) + ivl(a.after) + ivl(gap) + ivl(b.before) + ivl(bb.length);
                if along.hi <= near || apart(&ab, &bb, r, tolerance) {
                    continue;
                }
                let split_a = ab.length >= bb.length && a.depth < MAX_DEPTH;
                let split_b = !split_a && b.depth < MAX_DEPTH;
                // halve the longer piece; halves too small to enclose apart from their rounding
                // (no bounds) are settled as at the depth limit
                let halves = if split_a {
                    Some((true, halve(&a)))
                } else if split_b {
                    Some((false, halve(&b)))
                } else {
                    None
                };
                let halved = halves.and_then(|(first, (c1, c2))| {
                    let (b1, b2) = (bounds(&c1)?, bounds(&c2)?);
                    Some((first, [(c1, b1), (c2, b2)]))
                });
                match halved {
                    Some((true, halves)) => {
                        for (c, cb) in halves {
                            work.push((c, cb, b.clone(), bb, gap));
                        }
                    }
                    Some((false, halves)) => {
                        for (c, cb) in halves {
                            work.push((a.clone(), ab, c, cb, gap));
                        }
                    }
                    None => {
                        let mid = |b: &Bounds| b.point.map(Ivl::mid);
                        let d = norm(sub(mid(&bb), mid(&ab)));
                        return Err(if d <= 2.0 * r {
                            Refusal::ComesBack
                        } else {
                            Refusal::Unproved
                        });
                    }
                }
            }
        }
    }
    Ok(tests)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::geometry::Frame;
    use std::f64::consts::{FRAC_PI_2, PI};

    fn line(a: [f64; 3], b: [f64; 3]) -> (Curve, [f64; 2]) {
        (Curve::Line { start: a, end: b }, [0.0, 1.0])
    }

    fn arc(c: [f64; 3], x: [f64; 3], y: [f64; 3], r: f64, from: f64, to: f64) -> (Curve, [f64; 2]) {
        (
            Curve::Circle {
                frame: Frame {
                    origin: c,
                    x_axis: x,
                    y_axis: y,
                },
                radius: r,
            },
            [from, to],
        )
    }

    /// A hairpin: up a line, round a half circle of radius `bend`, back down a line.
    fn hairpin(bend: f64) -> Vec<(Curve, [f64; 2])> {
        vec![
            line([bend, -10.0, 0.0], [bend, 0.0, 0.0]),
            arc([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], bend, 0.0, PI),
            line([-bend, 0.0, 0.0], [-bend, -10.0, 0.0]),
        ]
    }

    #[test]
    fn a_straight_path_is_clear() {
        let c = canal_clear(&[line([0.0; 3], [10.0, 0.0, 0.0])], 3.0, 1e-7).unwrap();
        assert_eq!(c.curvature, 0.0);
    }

    /// A hairpin of bend radius 1.2 r: its legs are 2.4 r apart and its turn wider than the
    /// ball, so its canal is embedded; one of 0.9 r folds; legs closer than 2r would need a
    /// bend under r, so a hairpin that comes back is the one made of a wide turn and closing
    /// legs (below).
    #[test]
    fn a_hairpin_wider_than_the_ball_is_clear_and_a_tighter_one_folds() {
        let c = canal_clear(&hairpin(1.2), 1.0, 1e-7).unwrap();
        assert!(c.curvature < 1.0, "{c:?}");
        assert_eq!(canal_clear(&hairpin(0.9), 1.0, 1e-7), Err(Refusal::Bends));
    }

    /// Nearly a whole turn of a circle of radius 5 brings its end within 2r of its start, but
    /// its discs never meet (their planes cross on the circle's axis, 5 from either): only its
    /// end balls overlap, which the union of the pieces takes. More than a whole turn runs back
    /// over itself, its discs the same discs.
    #[test]
    fn a_path_back_over_itself_is_refused_and_one_that_only_nears_its_start_is_not() {
        let r = 1.0;
        let circle = |turn: f64| {
            vec![arc(
                [0.0; 3],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                5.0,
                0.0,
                turn,
            )]
        };
        assert!(canal_clear(&circle(1.9 * PI), r, 1e-7).is_ok());
        assert_eq!(
            canal_clear(&circle(2.2 * PI), r, 1e-7),
            Err(Refusal::ComesBack)
        );
        // a hairpin whose return leg bends back in across its outgoing one
        let path = vec![
            line([1.2, -10.0, 0.0], [1.2, 0.0, 0.0]),
            arc([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 1.2, 0.0, PI),
            line([-1.2, 0.0, 0.0], [-1.2, -3.0, 0.0]),
            arc(
                [0.0, -3.0, 0.0],
                [-1.0, 0.0, 0.0],
                [0.0, -1.0, 0.0],
                1.2,
                0.0,
                FRAC_PI_2,
            ),
            line([0.0, -4.2, 0.0], [5.0, -4.2, 0.0]),
        ];
        // refused, never built; which name it gets (comes back, or not proved clear) depends on
        // where the halving first settles
        let crossing = canal_clear(&path, r, 1e-7);
        assert!(
            matches!(crossing, Err(Refusal::ComesBack | Refusal::Unproved)),
            "{crossing:?}"
        );
    }

    /// A quarter arc of radius 10 as a rational quadratic (as a sketch hands it over), between
    /// two lines tangent to it: its first enclosure is too wide to bound its speed away from
    /// nought (its weights swing), so it is halved until it is, and the path is clear for a ball
    /// of radius 2.
    #[test]
    fn a_rational_quarter_arc_between_lines_is_clear() {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let quarter = Curve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            homogeneous: vec![
                [30.0, 10.0, 10.0, 1.0],
                [40.0 * w, 10.0 * w, 10.0 * w, w],
                [40.0, 20.0, 10.0, 1.0],
            ],
        };
        let path = vec![
            line([10.0, 10.0, 10.0], [30.0, 10.0, 10.0]),
            (quarter, [0.0, 1.0]),
            line([40.0, 20.0, 10.0], [40.0, 30.0, 10.0]),
        ];
        let c = canal_clear(&path, 2.0, 2e-5).unwrap();
        assert!(c.curvature * 2.0 < 1.0, "{c:?}");
    }

    /// A helix-like spline whose turns are 1.5 r apart comes back; 3 r apart is clear.
    #[test]
    fn coil_turns_closer_than_the_diameter_are_refused() {
        let coil = |pitch: f64| -> Vec<(Curve, [f64; 2])> {
            // quarter arcs of radius 6 lifted by pitch/4 each, as one rational spline per turn
            let mut out = Vec::new();
            let w = std::f64::consts::FRAC_1_SQRT_2;
            for turn in 0..3 {
                let z0 = pitch * f64::from(turn);
                let pts = [
                    [6.0, 0.0, 0.0, 1.0],
                    [6.0, 6.0, 0.125, w],
                    [0.0, 6.0, 0.25, 1.0],
                    [-6.0, 6.0, 0.375, w],
                    [-6.0, 0.0, 0.5, 1.0],
                    [-6.0, -6.0, 0.625, w],
                    [0.0, -6.0, 0.75, 1.0],
                    [6.0, -6.0, 0.875, w],
                    [6.0, 0.0, 1.0, 1.0],
                ];
                let homogeneous = pts
                    .iter()
                    .map(|p| [p[0] * p[3], p[1] * p[3], (z0 + p[2] * pitch) * p[3], p[3]])
                    .collect();
                out.push((
                    Curve::RationalSpline {
                        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0],
                        homogeneous,
                    },
                    [0.0, 4.0],
                ));
            }
            out
        };
        assert!(canal_clear(&coil(3.0), 1.0, 1e-7).is_ok());
        assert_eq!(canal_clear(&coil(1.5), 1.0, 1e-7), Err(Refusal::ComesBack));
    }

    #[test]
    fn a_corner_is_refused() {
        let path = vec![
            line([0.0; 3], [5.0, 0.0, 0.0]),
            line([5.0, 0.0, 0.0], [5.0, 5.0, 0.0]),
        ];
        assert_eq!(canal_clear(&path, 1.0, 1e-7), Err(Refusal::Corner));
    }

    /// A degree-1 spline through (0, 0, 0), (5, 0, 0) and (5, 5, 0): two straight pieces of one
    /// curve with a right-angle corner at its inner knot, where the pipe would fold. Each piece
    /// is straight, so only the join between them shows it: refused as a corner.
    #[test]
    fn a_corner_inside_one_curve_is_refused() {
        let path = vec![(
            Curve::Spline {
                knots: vec![0.0, 0.0, 1.0, 2.0, 2.0],
                points: vec![[0.0, 0.0, 0.0], [5.0, 0.0, 0.0], [5.0, 5.0, 0.0]],
            },
            [0.0, 2.0],
        )];
        assert_eq!(canal_clear(&path, 1.0, 1e-7), Err(Refusal::Corner));
        // the same path's two pieces as two curves are refused alike
        let split = vec![
            (
                Curve::Line {
                    start: [0.0, 0.0, 0.0],
                    end: [5.0, 0.0, 0.0],
                },
                [0.0, 1.0],
            ),
            (
                Curve::Line {
                    start: [5.0, 0.0, 0.0],
                    end: [5.0, 5.0, 0.0],
                },
                [0.0, 1.0],
            ),
        ];
        assert_eq!(canal_clear(&split, 1.0, 1e-7), Err(Refusal::Corner));
    }

    /// A spline asked for over an interval off its own (no cells there) is no path: refused,
    /// never certified as nothing.
    #[test]
    fn a_piece_with_no_cells_is_refused() {
        let curve = Curve::Spline {
            knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![[0.0, 0.0, 0.0], [5.0, 0.0, 0.0]],
        };
        assert_eq!(
            canal_clear(&[(curve.clone(), [2.0, 3.0])], 1.0, 1e-7),
            Err(Refusal::Kind)
        );
        assert!(canal_clear(&[(curve, [0.0, 1.0])], 1.0, 1e-7).is_ok());
    }

    /// A tolerance that is not a number, or below 0, is refused before any join is judged by it
    /// (a NaN would let every corner through).
    #[test]
    fn a_tolerance_that_is_not_a_number_is_refused() {
        let path = vec![(
            Curve::Spline {
                knots: vec![0.0, 0.0, 1.0, 2.0, 2.0],
                points: vec![[0.0, 0.0, 0.0], [5.0, 0.0, 0.0], [5.0, 5.0, 0.0]],
            },
            [0.0, 2.0],
        )];
        for tolerance in [f64::NAN, -1.0, f64::INFINITY] {
            assert_eq!(canal_clear(&path, 1.0, tolerance), Err(Refusal::Tolerance));
        }
    }
}
