//! Free-form sketch curves: ellipses, splines (through fit points, or a clamped B-spline over
//! control points) and conics (rational quadratic Béziers). Evaluation works on positions so
//! the solver can use it with trial values.

use cad_geom::det::DetMath;
use cad_geom::polyline::{point_segment_distance, segment_side};
use solidcraft_geom::prelude::*;
use std::f64::consts::TAU;

use cad_values::{Vec2, Vec3};

/// Polyline samples per spline span / conic / ellipse quarter.
const SPAN_SAMPLES: usize = 24;
/// The length a handle at fit point `i` is measured against: a third of the mean of the chords on
/// either side of it (of the one chord at an open spline's end). A handle stores the curve's
/// derivative per unit chord times this length, so scaling a spline's points and handles scales
/// its curve alike (#6502), and a handle arm is as long as its control offset where the chords
/// are equal: short enough to stay beside the curve instead of reaching across the sketch.
pub(crate) fn handle_unit(p: &[Vec2], periodic: bool, i: usize) -> f64 {
    let chord = |a: usize, b: usize| p.get(a).zip(p.get(b)).map(|(x, y)| x.dist(*y));
    let count = if periodic { p.len().saturating_sub(1) } else { p.len() };
    let before = if i > 0 {
        chord(i - 1, i)
    } else if periodic && count > 0 {
        chord(count - 1, count)
    } else {
        None
    };
    let after = if i + 1 < p.len() { chord(i, i + 1) } else { None };
    let unit = match (before, after) {
        (Some(a), Some(b)) => (a + b) / 2.0,
        (Some(a), None) | (None, Some(a)) => a,
        (None, None) => 1.0,
    };
    let unit = unit / 3.0;
    if unit.is_finite() { unit.max(1e-9) } else { 1.0 }
}
/// Most points a spline may have.
pub const MAX_SPLINE_POINTS: usize = 500;

/// Chords per curved piece when [`point_along`] measures its length.
const ALONG_SAMPLES: usize = 64;

fn point_along_tables(segs: &[cad_values::Seg2]) -> Option<(Vec<Vec<f64>>, Vec<f64>)> {
    use cad_values::Seg2;
    if segs.is_empty() {
        return None;
    }
    let tables: Vec<Vec<f64>> = segs
        .iter()
        .map(|s| match *s {
            Seg2::Line { a, b } => vec![0.0, a.dist(b)],
            Seg2::Arc { radius, sweep, .. } => vec![0.0, (radius * sweep).abs()],
            _ => {
                let mut acc = 0.0;
                let mut prev = s.point_at(0.0);
                let mut table = Vec::with_capacity(ALONG_SAMPLES + 1);
                table.push(0.0);
                for i in 1..=ALONG_SAMPLES {
                    let q = s.point_at(i as f64 / ALONG_SAMPLES as f64);
                    acc += prev.dist(q);
                    prev = q;
                    table.push(acc);
                }
                table
            }
        })
        .collect();
    let mut cumulative = Vec::with_capacity(tables.len() + 1);
    cumulative.push(0.0);
    for table in &tables {
        let length = table.last().copied()?;
        let total = cumulative.last().copied()? + length;
        cumulative.push(total);
    }
    Some((tables, cumulative))
}

/// Cumulative piece lengths at each segment boundary, measured the same way as [`point_along`].
/// Lines and arcs are exact; each other piece uses the same 64 chords as the solver.
pub(crate) fn point_along_length_table(segs: &[cad_values::Seg2]) -> Option<Vec<f64>> {
    point_along_tables(segs).map(|(_, cumulative)| cumulative)
}

/// The point at share `at` (0 to 1) of the length of the pieces `segs`, measured along them from
/// the first one's start. Lines and arcs are measured exactly; other pieces over
/// [`ALONG_SAMPLES`] chords each. The point is evaluated on its piece, so it lies on the curve.
/// `None` without pieces or for a share that is not a number.
pub fn point_along(segs: &[cad_values::Seg2], at: f64) -> Option<Vec2> {
    let first = segs.first()?;
    if !at.is_finite() {
        return None;
    }
    let (tables, cumulative) = point_along_tables(segs)?;
    let total = cumulative.last().copied()?;
    if !(total.is_finite() && total > 1e-12) {
        return Some(first.start());
    }
    let mut left = at.clamp(0.0, 1.0) * total;
    for (seg, table) in segs.iter().zip(&tables) {
        let len = table.last().copied().unwrap_or(0.0);
        if left > len && !std::ptr::eq(seg, segs.last()?) {
            left -= len;
            continue;
        }
        let n = table.len().saturating_sub(1).max(1);
        let i = table.windows(2).position(|w| matches!(w, [_, b] if left <= *b)).unwrap_or(n - 1);
        let (lo, hi) = (table.get(i).copied().unwrap_or(0.0), table.get(i + 1).copied().unwrap_or(len));
        let frac = if hi - lo > 1e-300 { ((left - lo) / (hi - lo)).clamp(0.0, 1.0) } else { 0.0 };
        return Some(seg.point_at((i as f64 + frac) / n as f64));
    }
    segs.last().map(|s| s.end())
}

/// Point on an ellipse with centre `c`, major-axis end `m` and minor radius `r` at angle `t`.
pub fn ellipse_point(c: Vec2, m: Vec2, r: f64, t: f64) -> Vec2 {
    let u = m - c;
    let a = u.len().max(1e-12);
    let v = u.perp() / a * r;
    c + u * t.det_cos() + v * t.det_sin()
}

/// The principal half axes of the ellipse `c + u·cos t + v·sin t` (`u` and `v` two conjugate half
/// axes, as an affine map leaves a circle's): the major one on `u`'s side and the minor one on
/// `toward`'s (a quarter turn counter-clockwise from the major when `toward` is square to it).
pub fn ellipse_axes(u: Vec2, v: Vec2, toward: Vec2) -> (Vec2, Vec2) {
    // The eigenvectors of [u v][u v]^T.
    let (p, s, q) = (u.x * u.x + v.x * v.x, u.y * u.y + v.y * v.y, u.x * u.y + v.x * v.y);
    let spread = (((p - s) / 2.0).det_powi(2) + q * q).sqrt();
    let big = (p + s) / 2.0 + spread;
    // The product of the two eigenvalues is det²: the small one this way does not cancel to 0
    // under a stretch of 65536 one way and 1/65536 the other, as `(p + s) / 2 - spread` does.
    let det = u.x * v.y - u.y * v.x;
    let small = if big > 0.0 { det * det / big } else { 0.0 };
    let phi = 0.5 * (2.0 * q).det_atan2(p - s);
    let mut major = Vec2::new(phi.det_cos(), phi.det_sin()) * big.sqrt();
    if major.dot(u) < 0.0 {
        major = major * -1.0;
    }
    let mut minor = major.perp() * (small.sqrt() / major.len().max(1e-12));
    if toward.dot(minor) < 0.0 {
        minor = minor * -1.0;
    }
    (major, minor)
}

/// The counter-clockwise arc about `o` from `from` to `to` (radius |from − o|; a full turn when
/// they meet) as the exact rational quadratic spline it is, in spans of a quarter turn at most:
/// its control points, from `from` to the point at `to`'s angle, and their knots and weights.
pub fn arc_nurbs(o: Vec2, from: Vec2, to: Vec2) -> (Vec<Vec2>, crate::Nurbs) {
    let r = (from - o).len();
    let start = (from.y - o.y).det_atan2(from.x - o.x);
    let mut sweep = ((to.y - o.y).det_atan2(to.x - o.x) - start).rem_euclid(TAU);
    if sweep < 1e-12 {
        sweep = TAU;
    }
    let spans = (sweep / std::f64::consts::FRAC_PI_2).ceil().clamp(1.0, 4.0) as usize;
    let half = sweep / spans as f64 / 2.0;
    let at = |angle: f64, radius: f64| o + Vec2::new(angle.det_cos(), angle.det_sin()) * radius;
    let (mut pts, mut weights, mut knots) = (vec![from], vec![1.0], vec![0.0; 3]);
    for n in 0..spans {
        let knot = (n + 1) as f64;
        pts.extend([at(start + half * (2 * n + 1) as f64, r / half.det_cos()), at(start + half * (2 * n + 2) as f64, r)]);
        weights.extend([half.det_cos(), 1.0]);
        knots.extend(std::iter::repeat_n(knot, if n + 1 == spans { 3 } else { 2 }));
    }
    (pts, crate::Nurbs { knots, weights })
}

/// The middle of the counter-clockwise arc about `o` from `start` to `end`, at the radius of
/// `start`. `None` for an arc of no radius.
pub fn arc_middle(o: Vec2, start: Vec2, end: Vec2) -> Option<Vec2> {
    let (u, v) = (start - o, end - o);
    let r = u.x.det_hypot(u.y);
    if r <= f64::EPSILON || !r.is_finite() {
        return None;
    }
    let a0 = u.y.det_atan2(u.x);
    let mut sweep = v.y.det_atan2(v.x) - a0;
    // Equal ends: a full turn, as the planar arc draws it.
    while sweep <= 1e-12 {
        sweep += std::f64::consts::TAU;
    }
    let half = a0 + sweep / 2.0;
    Some(Vec2::new(o.x + r * half.det_cos(), o.y + r * half.det_sin()))
}

pub fn ellipse_polyline(c: Vec2, m: Vec2, r: f64) -> Vec<Vec2> {
    let n = SPAN_SAMPLES * 4;
    (0..=n).map(|i| ellipse_point(c, m, r, TAU * i as f64 / n as f64)).collect()
}

/// Rational quadratic Bézier from `a` to `b` with control `apex` and shape `rho` in (0, 1)
/// (0.5 = parabola, below = ellipse, above = hyperbola).
pub fn conic_point(a: Vec2, apex: Vec2, b: Vec2, rho: f64, t: f64) -> Vec2 {
    let w = rho / (1.0 - rho).max(1e-9);
    let (b0, b1, b2) = ((1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t) * w, t * t);
    let den = b0 + b1 + b2;
    (a * b0 + apex * b1 + b * b2) / den.max(1e-12)
}

/// The `rho` that puts the conic's midpoint (`conic_point` at `t = 0.5`) at `p`, projected onto
/// the segment from the chord's midpoint to `apex`: at `t = 0.5`, `conic_point` is exactly
/// `mid + rho * (apex - mid)` (its two chord weights are equal there), so `rho` is `p`'s fraction
/// along that segment. Lets a UI turn a dragged or hovered point into a shape (drag the apex and
/// `rho` stays; drag the curve's midpoint handle and `rho` follows the drag instead). Clamped
/// well inside (0, 1) so the result is always a usable conic; `apex` on the chord's midpoint (no
/// segment to project onto) falls back to a parabola.
pub fn conic_rho_from_point(a: Vec2, apex: Vec2, b: Vec2, p: Vec2) -> f64 {
    let mid = (a + b) * 0.5;
    let d = apex - mid;
    let len2 = d.len2();
    if !len2.is_finite() || len2 < 1e-12 {
        return 0.5;
    }
    let t = (p - mid).dot(d) / len2;
    if t.is_finite() { t.clamp(1e-3, 1.0 - 1e-3) } else { 0.5 }
}

pub fn conic_polyline(a: Vec2, apex: Vec2, b: Vec2, rho: f64) -> Vec<Vec2> {
    // Samples by how far the curve bows from its chord (small text curves need few).
    let chord = b - a;
    let bow = chord.cross(apex - a).abs() / chord.len().max(1e-12);
    let n = ((bow / 2e-3).sqrt().ceil() as usize).clamp(2, SPAN_SAMPLES * 2);
    (0..=n).map(|i| conic_point(a, apex, b, rho, i as f64 / n as f64)).collect()
}

/// Natural cubic interpolation through `p` (chord-length parameters): per span the cubic
/// Hermite data (start, end, start tangent, end tangent) in span-parameter units.
fn fit_spans(p: &[Vec2]) -> Vec<(Vec2, Vec2, Vec2, Vec2)> {
    solidcraft_kernel::curves::natural_spans(p).unwrap_or_default()
}

fn hermite(p0: Vec2, p1: Vec2, t0: Vec2, t1: Vec2, s: f64) -> Vec2 {
    let (s2, s3) = (s * s, s * s * s);
    p0 * (2.0 * s3 - 3.0 * s2 + 1.0) + t0 * (s3 - 2.0 * s2 + s) + p1 * (-2.0 * s3 + 3.0 * s2) + t1 * (s3 - s2)
}

/// Clamped uniform B-spline of `degree` over control points `p` at `t` in [0, 1] (de Boor).
fn bspline_at(p: &[Vec2], degree: usize, t: f64) -> Vec2 {
    let n = p.len();
    let k = degree.min(n.saturating_sub(1)).max(1);
    let spans = n - k;
    let mut knots = vec![0.0; k + 1];
    for i in 1..spans {
        knots.push(i as f64 / spans as f64);
    }
    knots.extend(std::iter::repeat_n(1.0, k + 1));
    let mut s = k;
    while s + 1 < n && knots.get(s + 1).is_some_and(|x| *x <= t) {
        s += 1;
    }
    let mut d: Vec<Vec2> = (0..=k).map(|j| p.get(j + s - k).copied().unwrap_or_default()).collect();
    for r in 1..=k {
        for j in (r..=k).rev() {
            let i0 = j + s - k;
            let (lo, hi) = (knots.get(i0).copied().unwrap_or(0.0), knots.get(i0 + k + 1 - r).copied().unwrap_or(1.0));
            let a = if hi - lo > 1e-15 { (t - lo) / (hi - lo) } else { 0.0 };
            d[j] = d[j - 1] * (1.0 - a) + d[j] * a;
        }
    }
    d[k]
}

/// Clamped uniform B-spline of `degree` over control points `p`, sampled.
fn bspline_polyline(p: &[Vec2], degree: usize) -> Vec<Vec2> {
    let n = p.len();
    let k = degree.min(n.saturating_sub(1)).max(1);
    let total = SPAN_SAMPLES * (n - k);
    (0..=total).map(|i| bspline_at(p, degree, i as f64 / total as f64)).collect()
}

/// Point of a spline at global parameter `t` in [0, 1].
pub fn spline_point(p: &[Vec2], control: bool, degree: u8, t: f64) -> Vec2 {
    let t = t.clamp(0.0, 1.0);
    if p.len() < 2 {
        return p.first().copied().unwrap_or_default();
    }
    if control {
        return bspline_at(p, degree.clamp(1, cad_values::MAX_BEZIER_DEGREE as u8) as usize, t);
    }
    let spans = fit_spans(p);
    let n = spans.len().max(1);
    let x = t * n as f64;
    let i = (x.floor() as usize).min(n - 1);
    match spans.get(i) {
        Some((p0, p1, t0, t1)) => hermite(*p0, *p1, *t0, *t1, x - i as f64),
        None => p[0],
    }
}

/// Curvature vector (towards the centre of curvature, magnitude 1/radius) of a parametric
/// curve at an end (`at_end`), by one-sided second-order differences.
pub fn end_curvature(f: &dyn Fn(f64) -> Vec2, at_end: bool) -> Vec2 {
    let h = 1e-3;
    let (t0, sgn) = if at_end { (1.0, -1.0) } else { (0.0, 1.0) };
    let (f0, f1, f2, f3) = (f(t0), f(t0 + sgn * h), f(t0 + sgn * 2.0 * h), f(t0 + sgn * 3.0 * h));
    let d1 = (f0 * -3.0 + f1 * 4.0 - f2) / (2.0 * h) * sgn;
    let d2 = (f0 * 2.0 - f1 * 5.0 + f2 * 4.0 - f3) / (h * h);
    let l2 = d1.len2();
    if l2 < 1e-24 {
        return Vec2::ZERO;
    }
    let t = d1 / l2.sqrt();
    (d2 - t * t.dot(d2)) / l2
}

/// The cubic Bézier pieces of a fit spline (exact: each span is a cubic Hermite).
pub fn fit_beziers(p: &[Vec2]) -> Vec<[Vec2; 4]> {
    solidcraft_kernel::curves::fit_beziers(p, false).unwrap_or_default()
}

/// Fit pieces in the explicitly selected interpolation mode.
pub fn fit_beziers_mode(p: &[Vec2], periodic: bool) -> crate::model::Result<Vec<[Vec2; 4]>> {
    if periodic {
        crate::periodic_beziers(p)
    } else {
        solidcraft_kernel::curves::fit_beziers(p, false).map_err(|e| crate::SketchError::Invalid(e.to_string()))
    }
}

/// The distance (mm) from `q` to a cubic Bézier piece. The closest point on the piece is at a
/// root of the derivative of the squared distance, a degree-5 polynomial in the parameter, so
/// the roots are bracketed between samples and bisected, and the nearest of them and the two
/// ends is the answer: never less than the true distance. (A pair of roots inside one sample
/// interval would be missed, which can only leave the answer too large, never too small.)
pub fn bezier_distance(b: &[Vec2; 4], q: Vec2) -> f64 {
    let at = |t: f64| {
        let s = 1.0 - t;
        b[0] * (s * s * s) + b[1] * (3.0 * t * s * s) + b[2] * (3.0 * t * t * s) + b[3] * (t * t * t)
    };
    let slope = |t: f64| {
        let s = 1.0 - t;
        let d1 = (b[1] - b[0]) * (3.0 * s * s) + (b[2] - b[1]) * (6.0 * t * s) + (b[3] - b[2]) * (3.0 * t * t);
        let d0 = at(t) - q;
        d0.x * d1.x + d0.y * d1.y
    };
    let mut best = at(0.0).dist(q).min(at(1.0).dist(q));
    const SAMPLES: usize = 64;
    let (mut prev_t, mut prev_s) = (0.0, slope(0.0));
    for i in 1..=SAMPLES {
        let t = i as f64 / SAMPLES as f64;
        let s = slope(t);
        if prev_s * s <= 0.0 {
            // The squared distance turns around between the two samples: bisect the root.
            let (mut lo, mut hi) = (prev_t, t);
            for _ in 0..50 {
                let mid = 0.5 * (lo + hi);
                if slope(lo) * slope(mid) <= 0.0 {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            best = best.min(at(0.5 * (lo + hi)).dist(q));
        }
        prev_t = t;
        prev_s = s;
    }
    best
}

/// Distance from `q` to the cubic Bézier `b` in space, sampled finely.
pub fn bezier_distance3(b: &[Vec3; 4], q: Vec3) -> f64 {
    const STEPS: usize = 32;
    let at = |t: f64| {
        let s = 1.0 - t;
        b[0] * (s * s * s) + b[1] * (3.0 * t * s * s) + b[2] * (3.0 * t * t * s) + b[3] * (t * t * t)
    };
    let mut best = f64::INFINITY;
    let mut prev = at(0.0);
    for i in 1..=STEPS {
        let next = at(i as f64 / STEPS as f64);
        let d = next - prev;
        let l2 = d.len2();
        let t = if l2 > 0.0 { ((q - prev).dot(d) / l2).clamp(0.0, 1.0) } else { 0.0 };
        best = best.min(q.dist(prev + d * t));
        prev = next;
    }
    best
}

/// A fit of given contour points within a tolerance (#20048): the points a spline passes
/// through, and how far the furthest given point strays from it.
#[derive(Clone, Debug, PartialEq)]
pub struct ToleranceFit {
    /// The points the spline passes through, in their order along the contour. A closed
    /// contour's list holds each point once; the closing repeat is the caller's, as
    /// `sketch.spline.fit_point` takes it.
    pub chosen: Vec<Vec2>,
    /// The largest distance (mm) from any given point to the spline through `chosen`.
    pub deviation: f64,
}

/// How near (mm) two given points must be to count as one, so spans of no length are not made:
/// relative to the contour's size, and never more than a thousandth of the tolerance, so no
/// point the tolerance could tell apart is folded away (#20048 review).
fn dup_tolerance(points: &[Vec2], tolerance: f64) -> f64 {
    let size = points.iter().fold(f64::MIN, |m, p| m.max(p.x.abs()).max(p.y.abs()));
    (1e-9 * size.max(1.0)).min(tolerance * 1e-3)
}

/// The distance (mm) from `given[i]` to the nearest of the pieces `window` indexes: for a point
/// of the span between `chosen[j]` and `chosen[j+1]`, the span's own piece and its neighbours.
/// The window is some of the spline's pieces, so its answer is never nearer than the spline as
/// a whole: a tolerance this meets, the whole spline meets.
fn spanned_distance(given: &[Vec2], pieces: &[[Vec2; 4]], i: usize, window: [usize; 3]) -> f64 {
    window.iter().filter_map(|w| pieces.get(*w)).map(|p| bezier_distance(p, given[i])).fold(f64::INFINITY, f64::min)
}

/// Fit one spline through as few of `points` — in order along the contour — as keep every given
/// point within `tolerance` (mm) (#20048). Starts from the two ends of the contour (a closed
/// one from three spread points) and adds, each round, the given point furthest from the spline
/// in each span between chosen points, until every given point is within the tolerance or the
/// spline's [`MAX_SPLINE_POINTS`] points cannot reach it; then the error names the deviation
/// reached, so a caller can raise the tolerance. The returned `deviation` is measured against
/// the whole spline, not only each span's neighbourhood.
///
/// The distance watched while fitting is each span's own piece and its neighbours, which is
/// never nearer than the spline as a whole, so the tolerance is met honestly; the reported
/// deviation is measured against every piece at the end.
pub fn fit_within_tolerance(points: &[Vec2], tolerance: f64, periodic: bool) -> crate::model::Result<ToleranceFit> {
    if !tolerance.is_finite() || tolerance <= 0.0 {
        return Err(crate::SketchError::Invalid("the tolerance must be a positive number of mm".into()));
    }
    // Duplicates would make spans of no length between the same place. A folded point is
    // within `eps` of the point kept in its place, and distance is 1-Lipschitz, so the fold is
    // reserved in the budget: the fit aims a little inside the tolerance, and then every given
    // point, folded ones included, is within it (#20048 review).
    let eps = dup_tolerance(points, tolerance);
    let budget = tolerance - eps;
    let mut given: Vec<Vec2> = Vec::with_capacity(points.len());
    for p in points {
        if !p.is_finite() {
            return Err(crate::SketchError::Invalid("a point is not a finite position".into()));
        }
        if given.last().is_none_or(|q| q.dist(*p) > eps) {
            given.push(*p);
        }
    }
    if periodic && given.len() >= 2 && given[0].dist(given[given.len() - 1]) <= eps {
        given.pop();
    }
    let (least, what) =
        if periodic { (3, "a closed contour needs at least 3 distinct points") } else { (2, "a curve needs at least 2 distinct points") };
    if given.len() < least {
        return Err(crate::SketchError::Invalid(what.into()));
    }
    let n = given.len();
    // The closing repeat counts towards the spline's point limit, as the sketch stores it.
    let cap = (MAX_SPLINE_POINTS - usize::from(periodic)).min(n);
    let mut chosen: Vec<usize> = if periodic {
        // A seed point away from both ends, so no seed chord is of no length: a contour may
        // repeat a position without being adjacent to it (#20048 review).
        let away = |i: usize| given[i].dist(given[0]) > eps && given[i].dist(given[n - 1]) > eps;
        let far = |i: usize| given[0].dist(given[i]);
        let farthest = |f: &dyn Fn(usize) -> bool| (1..n - 1).filter(|i| f(*i)).max_by(|a, b| far(*a).total_cmp(&far(*b)));
        let far = farthest(&away).or_else(|| farthest(&|_| true)).unwrap_or(1);
        vec![0, far, n - 1]
    } else {
        vec![0, n - 1]
    };
    // The list `fit_beziers_mode` takes: the chosen points, a closed one ending where it starts.
    let closed_list = |chosen: &[usize]| -> Vec<Vec2> {
        let mut v: Vec<Vec2> = chosen.iter().map(|&i| given[i]).collect();
        if periodic {
            v.push(given[chosen[0]]);
        }
        v
    };
    loop {
        let pieces = fit_beziers_mode(&closed_list(&chosen), periodic)?;
        let last_piece = pieces.len().saturating_sub(1);
        let mut insert: Vec<(usize, usize)> = Vec::new();
        let mut worst_seen: f64 = 0.0;
        for j in 0..chosen.len() - 1 {
            // A point of this span may sit nearest the piece before or after it, or (on a
            // closed contour, for the first span) the piece that closes the contour.
            let window = [if periodic && j == 0 { last_piece } else { j.saturating_sub(1) }, j, (j + 1).min(last_piece)];
            let (a, b) = (chosen[j], chosen[j + 1]);
            let mut worst: Option<(f64, usize)> = None;
            for i in a + 1..b {
                let d = spanned_distance(&given, &pieces, i, window);
                worst_seen = worst_seen.max(d);
                if d > budget && worst.is_none_or(|(w, _)| d > w) {
                    worst = Some((d, i));
                }
            }
            if let Some((_, i)) = worst {
                insert.push((j + 1, i));
            }
        }
        if insert.is_empty() {
            // Every given point is within the tolerance of its span's neighbourhood, and so of
            // the spline; measure against every piece and every point as supplied, folded
            // duplicates included, for the honest deviation to report.
            let deviation =
                points.iter().map(|q| pieces.iter().map(|piece| bezier_distance(piece, *q)).fold(f64::INFINITY, f64::min)).fold(0.0, f64::max);
            return Ok(ToleranceFit { chosen: chosen.iter().map(|&i| given[i]).collect(), deviation });
        }
        if chosen.len() + insert.len() > cap {
            return Err(crate::SketchError::Invalid(format!(
                "even {MAX_SPLINE_POINTS} spline points do not reach the tolerance: the largest deviation is still {worst_seen:.4} mm; the points may be too rough for a smooth spline, or the tolerance too tight"
            )));
        }
        for (pos, i) in insert.iter().rev() {
            chosen.insert(*pos, *i);
        }
    }
}

/// Tangent endpoints for one editable handle at each fit point. Each handle stores the natural
/// tangent derivative per unit chord length times [`handle_unit`]; evaluation divides it back
/// out, preserving the natural interpolant until a handle is moved.
pub fn fit_tangent_handles(p: &[Vec2], periodic: bool) -> crate::model::Result<Vec<Vec2>> {
    let mut derivatives = Vec::new();
    if periodic {
        let pieces = crate::periodic_beziers(p)?;
        let count = p.len().saturating_sub(1);
        derivatives.reserve(count);
        for i in 0..count {
            let chord = p.get(i).zip(p.get(i + 1)).map_or(0.0, |(a, b)| a.dist(*b));
            let Some(piece) = pieces.get(i) else {
                return Err(crate::model::SketchError::Invalid("periodic spline tangent data is incomplete".into()));
            };
            derivatives.push((piece[1] - piece[0]) * (3.0 / chord));
        }
        let mut handles: Vec<Vec2> = p.iter().take(count).enumerate().map(|(i, point)| *point + derivatives[i] * handle_unit(p, true, i)).collect();
        for i in 0..count {
            if handles[i].dist(p[i]) <= 1e-9 {
                let next = p.get(i + 1).copied().unwrap_or(p[0]);
                let direction =
                    (next - p[i]).normalized().ok_or_else(|| crate::model::SketchError::Invalid("periodic spline has a degenerate chord".into()))?;
                handles[i] = p[i] + direction * 1e-6;
            }
        }
        return Ok(handles);
    }

    let spans = fit_spans(p);
    if spans.is_empty() {
        return Err(crate::model::SketchError::Invalid("a spline needs at least two fit points".into()));
    }
    for i in 0..p.len() {
        let (span, tangent, chord) = if i == 0 { (spans.first(), true, p[0].dist(p[1])) } else { (spans.get(i - 1), false, p[i - 1].dist(p[i])) };
        let Some(span) = span else {
            return Err(crate::model::SketchError::Invalid("spline tangent data is incomplete".into()));
        };
        let derivative = if tangent { span.2 } else { span.3 } / chord.max(1e-9);
        derivatives.push(derivative);
    }
    let mut handles: Vec<Vec2> =
        p.iter()
            .enumerate()
            .map(|(i, point)| {
                if i + 1 == p.len() { *point - derivatives[i] * handle_unit(p, false, i) } else { *point + derivatives[i] * handle_unit(p, false, i) }
            })
            .collect();
    for i in 0..handles.len() {
        if handles[i].dist(p[i]) <= 1e-9 {
            let direction = if i + 1 < p.len() { (p[i + 1] - p[i]).normalized() } else { (p[i] - p[i - 1]).normalized() };
            let direction = direction.ok_or_else(|| crate::model::SketchError::Invalid("spline has a degenerate tangent".into()))?;
            handles[i] = if i + 1 == p.len() { p[i] - direction * 1e-6 } else { p[i] + direction * 1e-6 };
        }
    }
    Ok(handles)
}

/// Cubic pieces using tangent-handle positions. Dividing by [`handle_unit`] preserves the natural
/// interpolant; adjacent spans scale each derivative by their chord so the tangent remains smooth.
pub fn fit_beziers_with_handles(p: &[Vec2], handles: &[Vec2], periodic: bool) -> crate::model::Result<Vec<[Vec2; 4]>> {
    if handles.is_empty() {
        return fit_beziers_mode(p, periodic);
    }
    let count = if periodic { p.len().saturating_sub(1) } else { p.len() };
    if handles.len() != count || p.len() < 2 || p.iter().chain(handles).any(|point| !crate::model::in_range(*point)) {
        return Err(crate::model::SketchError::Invalid("spline tangent handles do not match its fit points".into()));
    }
    if periodic {
        crate::periodic::validate_periodic_points(p)?;
    }
    let derivatives: Vec<Vec2> = handles
        .iter()
        .enumerate()
        .map(|(i, handle)| {
            let point = p[i];
            let vector = if periodic || i + 1 < p.len() { *handle - point } else { point - *handle };
            vector / handle_unit(p, periodic, i)
        })
        .collect();
    let spans = if periodic { count } else { p.len() - 1 };
    let mut pieces = Vec::with_capacity(spans);
    for i in 0..spans {
        let next = if i + 1 == count { 0 } else { i + 1 };
        let (Some(start), Some(end), Some(d0), Some(d1)) = (p.get(i), p.get(i + 1), derivatives.get(i), derivatives.get(next)) else {
            return Err(crate::model::SketchError::Invalid("spline tangent data is incomplete".into()));
        };
        let chord = start.dist(*end).max(1e-9);
        let piece = [*start, *start + *d0 * (chord / 3.0), *end - *d1 * (chord / 3.0), *end];
        if piece.iter().any(|point| !crate::model::in_range(*point)) {
            return Err(crate::model::SketchError::Invalid("spline tangent handle produces an out-of-range curve".into()));
        }
        pieces.push(piece);
    }
    Ok(pieces)
}

/// Default dense derivative tips, preserving the cubic fit's chord-based tangent convention.
pub fn default_fit_point_spline_handle_tips(p: &[Vec2], degree: u8, periodic: bool) -> crate::model::Result<Vec<Vec<Vec2>>> {
    if degree == 3 {
        return fit_tangent_handles(p, periodic).map(|tangents| tangents.into_iter().map(|tip| vec![tip]).collect());
    }
    if periodic {
        return Err(crate::model::SketchError::Invalid("periodic fit-point splines currently require degree three".into()));
    }
    solidcraft_kernel::curves::default_fit_point_spline_handle_tips(p, usize::from(degree))
        .map_err(|e| crate::model::SketchError::Invalid(e.to_string()))
}

/// Natural handle tips for the explicit polynomial representation, including cubic splines.
pub(crate) fn default_polynomial_fit_point_spline_handle_tips(p: &[Vec2], degree: u8, periodic: bool) -> crate::model::Result<Vec<Vec<Vec2>>> {
    if periodic {
        return Err(crate::model::SketchError::Invalid("periodic fit-point splines currently require the chord-scaled cubic representation".into()));
    }
    solidcraft_kernel::curves::default_fit_point_spline_handle_tips(p, usize::from(degree))
        .map_err(|e| crate::model::SketchError::Invalid(e.to_string()))
}

/// Exact Bernstein spans from dense derivative tips. Cubic C1 keeps its established handle
/// encoding; higher-degree spans and cubic C2 use the unit-interval Hermite solver.
pub fn fit_point_spline_beziers(
    p: &[Vec2],
    handle_tips: &[Vec<Vec2>],
    degree: u8,
    periodic: bool,
    continuity: u8,
) -> crate::model::Result<(Vec<Vec<Vec2>>, Vec<Vec<Vec2>>)> {
    fit_point_spline_beziers_with_parameters(p, handle_tips, degree, periodic, continuity, &[])
}

/// Exact Bernstein spans using the stored fit-point parameter values; an empty slice means unit
/// intervals.
pub fn fit_point_spline_beziers_with_parameters(
    p: &[Vec2],
    handle_tips: &[Vec<Vec2>],
    degree: u8,
    periodic: bool,
    continuity: u8,
    fit_parameters: &[f64],
) -> crate::model::Result<(Vec<Vec<Vec2>>, Vec<Vec<Vec2>>)> {
    // Legacy cubic fit splines can have no stored derivative rows. Match the exact reader: let
    // the established natural cubic fit handle them, including repeated fit points, rather than
    // synthesizing tangent tips from potentially degenerate chords.
    if degree == 3 && continuity == 1 && fit_parameters.is_empty() && handle_tips.is_empty() {
        let spans = fit_beziers_with_handles(p, &[], periodic)?;
        return Ok((spans.into_iter().map(|span| span.to_vec()).collect(), Vec::new()));
    }
    let tips = if handle_tips.is_empty() { default_fit_point_spline_handle_tips(p, degree, periodic)? } else { handle_tips.to_vec() };
    if degree == 3 && continuity == 1 && fit_parameters.is_empty() {
        let tangents: Vec<Vec2> = tips
            .iter()
            .map(|row| row.first().copied().ok_or_else(|| crate::model::SketchError::Invalid("cubic tangent handle is missing".into())))
            .collect::<crate::model::Result<_>>()?;
        let spans = fit_beziers_with_handles(p, &tangents, periodic)?;
        let resolved = tangents.into_iter().map(|tip| vec![tip]).collect();
        return Ok((spans.into_iter().map(|span| span.to_vec()).collect(), resolved));
    }
    if periodic {
        return Err(crate::model::SketchError::Invalid("periodic fit-point splines currently require degree-three C1 continuity".into()));
    }
    solidcraft_kernel::curves::fit_point_spline_beziers_with_parameters(p, &tips, usize::from(degree), usize::from(continuity), fit_parameters)
        .map_err(|e| crate::model::SketchError::Invalid(e.to_string()))
}

fn bezier_at(piece: [Vec2; 4], t: f64) -> Vec2 {
    let u = 1.0 - t;
    piece[0] * (u * u * u) + piece[1] * (3.0 * u * u * t) + piece[2] * (3.0 * u * t * t) + piece[3] * (t * t * t)
}

pub fn spline_point_with_handles(p: &[Vec2], handles: &[Vec2], periodic: bool, t: f64) -> Vec2 {
    let Ok(pieces) = fit_beziers_with_handles(p, handles, periodic) else {
        return p.first().copied().unwrap_or_default();
    };
    if pieces.is_empty() {
        return p.first().copied().unwrap_or_default();
    }
    let t = t.clamp(0.0, 1.0);
    if periodic {
        let lengths: Vec<f64> = p.windows(2).map(|pair| pair[0].dist(pair[1])).collect();
        let total: f64 = lengths.iter().sum();
        if !total.is_finite() || total <= 1e-9 {
            return p.first().copied().unwrap_or_default();
        }
        let mut remaining = t * total;
        for (i, piece) in pieces.iter().enumerate() {
            let length = lengths.get(i).copied().unwrap_or(0.0);
            if remaining <= length || i + 1 == pieces.len() {
                return bezier_at(*piece, (remaining / length.max(1e-9)).clamp(0.0, 1.0));
            }
            remaining -= length;
        }
        return p.first().copied().unwrap_or_default();
    }
    let x = t * pieces.len() as f64;
    let i = (x.floor() as usize).min(pieces.len() - 1);
    pieces.get(i).copied().map(|piece| bezier_at(piece, x - i as f64)).unwrap_or_default()
}

pub fn spline_polyline_with_handles(p: &[Vec2], handles: &[Vec2], periodic: bool) -> Vec<Vec2> {
    let Ok(pieces) = fit_beziers_with_handles(p, handles, periodic) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(pieces.len() * SPAN_SAMPLES + 1);
    for piece in pieces {
        for i in 0..SPAN_SAMPLES {
            out.push(bezier_at(piece, i as f64 / SPAN_SAMPLES as f64));
        }
    }
    if let Some(last) = p.last() {
        out.push(*last);
    }
    out
}

pub fn spline_end_tangent_with_handles(p: &[Vec2], handles: &[Vec2], periodic: bool, at_end: bool) -> Option<Vec2> {
    let pieces = fit_beziers_with_handles(p, handles, periodic).ok()?;
    let piece = if at_end { pieces.last()? } else { pieces.first()? };
    if at_end { (piece[3] - piece[2]).normalized() } else { (piece[1] - piece[0]).normalized() }
}

/// Point of a spline at `t` in [0, 1]: through its points, over them as a clamped uniform
/// B-spline, or with its own knots and weights (`nurbs`).
pub fn spline_point_mode(p: &[Vec2], control: bool, degree: u8, periodic: bool, nurbs: Option<&crate::Nurbs>, t: f64) -> Vec2 {
    if let Some(nurbs) = nurbs {
        return nurbs.point(p, degree, t).unwrap_or_else(|| p.first().copied().unwrap_or_default());
    }
    if periodic && control {
        return closed_control_point(p, degree, t);
    }
    if !periodic {
        return spline_point(p, control, degree, t);
    }
    let Ok(pieces) = crate::periodic_beziers(p) else {
        return p.first().copied().unwrap_or_default();
    };
    let lengths: Vec<f64> = p.windows(2).map(|p| p[0].dist(p[1])).collect();
    let total = lengths.iter().sum::<f64>();
    let mut remaining = t.clamp(0.0, 1.0) * total;
    let mut i = 0;
    while i + 1 < pieces.len() && remaining > lengths[i] {
        remaining -= lengths[i];
        i += 1;
    }
    let Some([a, b, c, d]) = pieces.get(i).copied() else {
        return Vec2::ZERO;
    };
    let t = (remaining / lengths[i]).clamp(0.0, 1.0);
    a * (1.0 - t).det_powi(3) + b * (3.0 * t * (1.0 - t).det_powi(2)) + c * (3.0 * t * t * (1.0 - t)) + d * t.det_powi(3)
}
/// Polyline of a spline, as [`spline_point_mode`] reads it.
pub fn spline_polyline_mode(p: &[Vec2], control: bool, degree: u8, periodic: bool, nurbs: Option<&crate::Nurbs>) -> Vec<Vec2> {
    if let Some(nurbs) = nurbs {
        return nurbs.polyline(p, degree);
    }
    if periodic && control {
        return closed_control_polyline(p, degree);
    }
    if !periodic {
        return spline_polyline(p, control, degree);
    }
    let Ok(pieces) = crate::periodic_beziers(p) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(pieces.len() * SPAN_SAMPLES + 1);
    for [a, b, c, d] in pieces {
        for i in 0..SPAN_SAMPLES {
            let t = i as f64 / SPAN_SAMPLES as f64;
            out.push(a * (1.0 - t).det_powi(3) + b * (3.0 * t * (1.0 - t).det_powi(2)) + c * (3.0 * t * t * (1.0 - t)) + d * t.det_powi(3));
        }
    }
    if let Some(first) = p.first() {
        out.push(*first);
    }
    out
}
/// Point of a closed control spline at `t` in [0, 1], over its pieces in turn.
fn closed_control_point(p: &[Vec2], degree: u8, t: f64) -> Vec2 {
    let Some(pieces) = crate::nurbs::closed_control_beziers(p, degree) else {
        return p.first().copied().unwrap_or_default();
    };
    let x = t.clamp(0.0, 1.0) * pieces.len() as f64;
    let i = (x.floor() as usize).min(pieces.len().saturating_sub(1));
    let Some(seg) = pieces.get(i).and_then(|piece| solidcraft_geom::bezier(piece)) else {
        return Vec2::ZERO;
    };
    seg.point_at((x - i as f64).clamp(0.0, 1.0))
}

/// Polyline of a closed control spline, its pieces sampled in turn; the last point is the first.
fn closed_control_polyline(p: &[Vec2], degree: u8) -> Vec<Vec2> {
    let Some(pieces) = crate::nurbs::closed_control_beziers(p, degree) else {
        return Vec::new();
    };
    let mut out: Vec<Vec2> = Vec::new();
    for seg in pieces.iter().filter_map(|piece| solidcraft_geom::bezier(piece)) {
        for q in seg.polyline(CLOSED_SPLINE_TOL) {
            if out.last().is_none_or(|l| l.dist(q) > 1e-12) {
                out.push(q);
            }
        }
    }
    out
}

/// Sampling tolerance (mm) of a closed control spline's polyline.
const CLOSED_SPLINE_TOL: f64 = 1e-3;

pub fn spline_end_tangent_mode(p: &[Vec2], control: bool, periodic: bool, at_end: bool) -> Option<Vec2> {
    if periodic && control {
        // A closed control spline has no end, and its control points lie off the curve.
        return None;
    }
    if !periodic {
        return spline_end_tangent(p, control, at_end);
    }
    let pieces = crate::periodic_beziers(p).ok()?;
    if at_end {
        let c = pieces.last()?;
        (c[3] - c[2]).normalized()
    } else {
        let c = pieces.first()?;
        (c[1] - c[0]).normalized()
    }
}

/// The Bézier pieces (each `degree + 1` points) of the clamped uniform B-spline over `ctrl`
/// (Boehm knot insertion until every interior knot has multiplicity `degree`). Fewer than two
/// control points make no piece, as they make no curve in [`spline_point`] and
/// [`spline_polyline`]: a design file can hold a spline with no points, and the span count
/// below would be `0 - 1`.
pub fn bspline_beziers(ctrl: &[Vec2], degree: usize) -> Vec<Vec<Vec2>> {
    let n = ctrl.len();
    if n < 2 {
        return Vec::new();
    }
    let k = degree.min(n.saturating_sub(1)).max(1);
    let spans = n - k;
    let mut knots = vec![0.0; k + 1];
    for i in 1..spans {
        knots.push(i as f64 / spans as f64);
    }
    knots.extend(std::iter::repeat_n(1.0, k + 1));
    let mut pts = ctrl.to_vec();
    for s in 1..spans {
        let u = s as f64 / spans as f64;
        for _ in 1..k {
            // Span holding u (the last knot ≤ u).
            let Some(span) = knots.iter().rposition(|x| *x <= u + 1e-15) else { break };
            let mut q = Vec::with_capacity(pts.len() + 1);
            for i in 0..=pts.len() {
                let p = if i + k <= span {
                    pts.get(i).copied()
                } else if i > span {
                    pts.get(i - 1).copied()
                } else {
                    let (lo, hi) = (knots.get(i).copied().unwrap_or(0.0), knots.get(i + k).copied().unwrap_or(1.0));
                    let a = if hi - lo > 1e-15 { (u - lo) / (hi - lo) } else { 0.0 };
                    match (pts.get(i.wrapping_sub(1)), pts.get(i)) {
                        (Some(x), Some(y)) => Some(*x * (1.0 - a) + *y * a),
                        _ => None,
                    }
                };
                if let Some(p) = p {
                    q.push(p);
                }
            }
            knots.insert(span + 1, u);
            pts = q;
        }
    }
    pts.windows(k + 1).step_by(k).map(|w| w.to_vec()).collect()
}

/// Polyline of a spline through (`control == false`) or over (`control`) the points.
pub fn spline_polyline(p: &[Vec2], control: bool, degree: u8) -> Vec<Vec2> {
    if p.len() < 2 {
        return p.to_vec();
    }
    if control {
        return bspline_polyline(p, degree.clamp(1, cad_values::MAX_BEZIER_DEGREE as u8) as usize);
    }
    let mut out = Vec::new();
    for (p0, p1, t0, t1) in fit_spans(p) {
        for i in 0..SPAN_SAMPLES {
            out.push(hermite(p0, p1, t0, t1, i as f64 / SPAN_SAMPLES as f64));
        }
    }
    if let Some(l) = p.last() {
        out.push(*l);
    }
    out
}

/// Unit tangent of a spline at its start (`at_end == false`) or end, pointing along the curve.
/// A control spline's runs along its end leg whatever its knots and (positive) weights.
pub fn spline_end_tangent(p: &[Vec2], control: bool, at_end: bool) -> Option<Vec2> {
    let n = p.len();
    if n < 2 {
        return None;
    }
    if control {
        return if at_end { (p[n - 1] - p[n - 2]).normalized() } else { (p[1] - p[0]).normalized() };
    }
    let spans = fit_spans(p);
    if at_end { spans.last().and_then(|s| s.3.normalized()) } else { spans.first().and_then(|s| s.2.normalized()) }
}

/// Signed distance from `q` to a polyline (positive on the left of the nearest segment).
pub fn polyline_signed_dist(poly: &[Vec2], q: Vec2) -> f64 {
    #[cfg(test)]
    dist_work::add(poly.len().saturating_sub(1), poly.len().saturating_sub(1));
    let mut best = (f64::INFINITY, 1.0);
    for w in poly.windows(2) {
        let (a, b) = (w[0], w[1]);
        let dist = point_segment_distance(q, a, b);
        if dist < best.0 {
            best = (dist, segment_side(q, a, b));
        }
    }
    best.0 * best.1
}

/// Segments of a polyline that share one bounding box in [`polyline_signed_dists`].
const DIST_CHUNK: usize = 16;

/// Consecutive segments of a polyline (the first is its segment `first`) and their bounding box.
struct Chunk<'a> {
    first: usize,
    points: &'a [Vec2],
    bounds: cad_geom::Aabb2,
}

/// [`polyline_signed_dist`] of each of `points`, the same to the last bit. Segments whose
/// bounding box is farther off than one already measured are passed over, and each point starts
/// at the segments nearest the point before it: along a curve's samples, few are left to measure
/// (#38663).
pub(crate) fn polyline_signed_dists(poly: &[Vec2], points: &[Vec2]) -> Vec<f64> {
    #[cfg(test)]
    dist_work::add(0, points.len() * poly.len().saturating_sub(1));
    let chunks: Vec<Chunk<'_>> = (0..poly.len().saturating_sub(1))
        .step_by(DIST_CHUNK)
        .filter_map(|first| {
            let points = poly.get(first..(first + DIST_CHUNK + 1).min(poly.len()))?;
            let mut bounds = cad_geom::Aabb2::EMPTY;
            points.iter().for_each(|p| bounds.add(*p));
            Some(Chunk { first, points, bounds })
        })
        .collect();
    let size = |p: &Vec2| p.x.abs().max(p.y.abs());
    let scale = poly.iter().map(size).fold(0.0, f64::max);
    let mut near = 0;
    points
        .iter()
        .map(|&q| {
            let scale = scale.max(size(&q));
            // The least distance, its side and its segment: of equal ones the first, as there.
            let mut best = (f64::INFINITY, 1.0, usize::MAX);
            let start = near;
            let others = chunks.iter().enumerate().filter(|(k, _)| *k != start);
            for (k, chunk) in chunks.get(start).map(|c| (start, c)).into_iter().chain(others) {
                // Room for the rounding of the measured distances, far above it.
                let reach = best.0 + 1e-12 * (best.0 + scale);
                let skip = chunk.bounds.distance2_to(q) > reach * reach;
                #[cfg(test)]
                dist_work::add(1 + if skip { 0 } else { chunk.points.len().saturating_sub(1) }, 0);
                if skip {
                    continue;
                }
                for (i, w) in chunk.points.windows(2).enumerate() {
                    let [a, b] = w else { continue };
                    let dist = point_segment_distance(q, *a, *b);
                    let i = chunk.first + i;
                    if dist < best.0 || (dist == best.0 && dist.is_finite() && i < best.2) {
                        best = (dist, segment_side(q, *a, *b), i);
                        near = k;
                    }
                }
            }
            best.0 * best.1
        })
        .collect()
}

/// The work of the polyline distances on this thread, for tests that bound it.
#[cfg(test)]
pub(crate) mod dist_work {
    use std::cell::Cell;

    thread_local! {
        static WORK: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
    }

    pub(super) fn add(measured: usize, pairs: usize) {
        WORK.with(|c| c.set((c.get().0 + measured, c.get().1 + pairs)));
    }

    /// The segments measured and bounding boxes tested, and the pairs of a point and a segment
    /// asked about, since the last call.
    pub(crate) fn take() -> (usize, usize) {
        WORK.with(|c| c.replace((0, 0)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;

    #[test]
    fn an_arc_s_spline_lies_on_its_circle_from_end_to_end() {
        let o = Vec2::new(40.0, 0.0);
        for (from, to, spans) in [(Vec2::new(50.0, 0.0), Vec2::new(30.0, 0.0), 2), (Vec2::new(50.0, 0.0), Vec2::new(50.0, 0.0), 4)] {
            let (pts, nurbs) = arc_nurbs(o, from, to);
            assert_eq!((pts.len(), nurbs.knots.len()), (2 * spans + 1, 2 * spans + 4), "{pts:?} {nurbs:?}");
            nurbs.check(pts.len(), 2).unwrap();
            assert!(pts[0].dist(from) < 1e-12 && pts[pts.len() - 1].dist(to) < 1e-9, "{pts:?}");
            for q in nurbs.polyline(&pts, 2) {
                assert!(((q - o).len() - 10.0).abs() < 1e-9, "{q:?} is off the circle");
            }
        }
    }

    #[test]
    fn a_stretched_circle_s_principal_axes_are_found_from_any_conjugate_pair() {
        // A circle of radius 1 stretched 3 along x and 1 along y, its half axes turned 30 degrees first.
        let (s, c) = 30f64.to_radians().det_sin_cos();
        let (u, v) = (Vec2::new(3.0 * c, s), Vec2::new(-3.0 * s, c));
        let (major, minor) = ellipse_axes(u, v, Vec2::new(0.0, -1.0));
        assert!(major.dist(Vec2::new(3.0, 0.0)) < 1e-12 && minor.dist(Vec2::new(0.0, -1.0)) < 1e-12, "{major:?} {minor:?}");
        let (_, minor) = ellipse_axes(u, v, Vec2::new(0.0, 0.0));
        assert!(minor.dist(Vec2::new(0.0, 1.0)) < 1e-12, "{minor:?}");
    }

    #[test]
    fn an_extreme_stretch_keeps_the_minor_axis() {
        let (major, minor) = ellipse_axes(Vec2::new(65536.0, 0.0), Vec2::new(0.0, 1.0 / 65536.0), Vec2::new(0.0, 1.0));
        assert!(major.dist(Vec2::new(65536.0, 0.0)) < 1e-9, "{major:?}");
        assert!((minor.y * 65536.0 - 1.0).abs() < 1e-12 && minor.x.abs() < 1e-18, "{minor:?}");
    }

    #[test]
    fn editable_fit_handles_preserve_natural_curves_and_change_the_curvature() {
        let points = [Vec2::new(0.0, 0.0), Vec2::new(7.0, 8.0), Vec2::new(20.0, 4.0), Vec2::new(32.0, 13.0)];
        let handles = fit_tangent_handles(&points, false).unwrap();
        let natural = fit_beziers(&points);
        let represented = fit_beziers_with_handles(&points, &handles, false).unwrap();
        for (actual, expected) in represented.iter().zip(&natural) {
            for (a, b) in actual.iter().zip(expected) {
                assert!(a.dist(*b) < 1e-12, "{actual:?} differs from {expected:?}");
            }
        }

        let mut edited = handles.clone();
        edited[1] += Vec2::new(0.0, 3.0);
        let changed = fit_beziers_with_handles(&points, &edited, false).unwrap();
        assert_eq!(changed[0][0], points[0]);
        assert_eq!(changed[0][3], points[1]);
        assert_ne!(changed[0][2], represented[0][2]);
        assert!(spline_end_tangent_with_handles(&points, &edited, false, false).is_some());
    }

    #[test]
    fn legacy_cubic_without_handles_uses_the_natural_fit_for_repeated_points() {
        let points = [Vec2::new(10.0, 0.0), Vec2::new(10.0, 0.0), Vec2::new(11.0, 0.0)];
        let (spans, handles) = fit_point_spline_beziers_with_parameters(&points, &[], 3, false, 1, &[]).unwrap();

        assert_eq!(spans.len(), 2);
        assert!(handles.is_empty());
        assert_eq!(spans[0][0], points[0]);
        assert_eq!(spans[0][3], points[1]);
        assert_eq!(spans[1][0], points[1]);
        assert_eq!(spans[1][3], points[2]);
    }

    #[test]
    fn editable_periodic_fit_handles_preserve_the_cyclic_interpolant() {
        let points = [Vec2::new(0.0, 0.0), Vec2::new(8.0, 0.0), Vec2::new(6.0, 5.0), Vec2::new(-2.0, 4.0), Vec2::new(0.0, 0.0)];
        let handles = fit_tangent_handles(&points, true).unwrap();
        let natural = crate::periodic_beziers(&points).unwrap();
        let represented = fit_beziers_with_handles(&points, &handles, true).unwrap();
        for (actual, expected) in represented.iter().zip(&natural) {
            for (a, b) in actual.iter().zip(expected) {
                assert!(a.dist(*b) < 1e-12, "{actual:?} differs from {expected:?}");
            }
        }
    }

    #[test]
    fn fit_spline_passes_through_its_points_and_is_smooth() {
        let p = [Vec2::new(0.0, 0.0), Vec2::new(10.0, 5.0), Vec2::new(20.0, 0.0), Vec2::new(30.0, 8.0)];
        let poly = spline_polyline(&p, false, 3);
        for q in p {
            assert!(poly.iter().any(|x| x.dist(q) < 1e-9));
        }

        // A straight row of points stays straight.
        let line = [Vec2::new(0.0, 0.0), Vec2::new(1.0, 1.0), Vec2::new(3.0, 3.0)];
        assert!(spline_polyline(&line, false, 3).iter().all(|q| (q.x - q.y).abs() < 1e-9));
        let t = spline_end_tangent(&line, false, false).unwrap();
        assert!((t.x - t.y).abs() < 1e-9);
    }

    #[test]
    fn end_curvature_of_a_circle_quarter() {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let rho = w / (1.0 + w);
        let (a, x, b) = (Vec2::new(10.0, 0.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0));
        let k = end_curvature(&|t| conic_point(a, x, b, rho, t), false);
        assert!(k.dist(Vec2::new(-0.1, 0.0)) < 1e-5, "{k:?}");
        let k1 = end_curvature(&|t| conic_point(a, x, b, rho, t), true);
        assert!(k1.dist(Vec2::new(0.0, -0.1)) < 1e-5, "{k1:?}");
        // Fit splines have natural (straight) ends.
        let p = [Vec2::new(0.0, 0.0), Vec2::new(10.0, 5.0), Vec2::new(20.0, 0.0)];
        assert!(end_curvature(&|t| spline_point(&p, false, 3, t), false).len() < 1e-3);
    }

    #[test]
    fn spline_bezier_pieces_match_the_spline() {
        let p = [Vec2::new(0.0, 0.0), Vec2::new(10.0, 5.0), Vec2::new(20.0, -3.0), Vec2::new(30.0, 8.0), Vec2::new(35.0, 0.0)];
        let bez = |c: &[Vec2], t: f64| -> Vec2 {
            // de Casteljau.
            let mut v = c.to_vec();
            while v.len() > 1 {
                v = v.windows(2).map(|w| w[0] * (1.0 - t) + w[1] * t).collect();
            }
            v[0]
        };
        for degree in [2usize, 3] {
            let pieces = bspline_beziers(&p, degree);
            assert_eq!(pieces.len(), p.len() - degree, "degree {degree}");
            let spans = pieces.len();
            for (i, c) in pieces.iter().enumerate() {
                for t in [0.0, 0.3, 0.7, 1.0] {
                    let g = (i as f64 + t) / spans as f64;
                    let want = spline_point(&p, true, degree as u8, g);
                    assert!(bez(c, t).dist(want) < 1e-9, "degree {degree} piece {i} t {t}: {:?} vs {want:?}", bez(c, t));
                }
            }
        }
        for (i, c) in fit_beziers(&p).iter().enumerate() {
            let g = (i as f64 + 0.4) / 4.0;
            assert!(bez(c, 0.4).dist(spline_point(&p, false, 3, g)) < 1e-9);
        }
    }

    /// A control spline whose list of points is empty, which no command draws but a damaged
    /// design file can hold (the file's reader takes it), has no pieces. The span count was
    /// `0 - 1`: "attempt to subtract with overflow" where that is checked, and where it is not
    /// (a release build) a number of knots to push that has no end. The design opens and the
    /// sketch's exact curves are asked for as before.
    #[test]
    fn a_control_spline_without_points_has_no_pieces() {
        for degree in 1..=3 {
            assert!(bspline_beziers(&[], degree).is_empty(), "no points, degree {degree}");
            assert!(bspline_beziers(&[Vec2::new(1.0, 2.0)], degree).is_empty(), "one point, degree {degree}");
        }
        let mut sketch = crate::Sketch::new();
        let pts: Vec<usize> =
            [(0.0, 0.0), (10.0, 5.0), (20.0, -3.0), (30.0, 8.0)].iter().map(|(x, y)| sketch.add_point(Vec2::new(*x, *y), None).unwrap()).collect();
        let spline = crate::CurveKind::Spline { pts, handles: Vec::new(), degree: 3, control: true, periodic: false, nurbs: None };
        let index = sketch.add_curve(spline, Some("s1")).unwrap();
        assert_eq!(sketch.exact_segs(index).map(|segs| segs.len()), Some(1), "four control points of degree 3 are one piece");
        // The same sketch as a file holds it, with the spline's points gone.
        let mut saved = serde_json::to_value(&sketch).unwrap();
        saved["curves"][index]["pts"] = serde_json::json!([]);
        let damaged: crate::Sketch = serde_json::from_value(saved).unwrap();
        assert_eq!(damaged.exact_segs(index).map(|segs| segs.len()), Some(0));
    }

    #[test]
    fn conic_rho_from_point_round_trips_through_the_midpoint() {
        let (a, apex, b) = (Vec2::new(0.0, 0.0), Vec2::new(20.0, 40.0), Vec2::new(40.0, 0.0));
        for rho in [0.1, 0.3, 0.5, 0.7, 0.9] {
            let mid_point = conic_point(a, apex, b, rho, 0.5);
            let back = conic_rho_from_point(a, apex, b, mid_point);
            assert!((back - rho).abs() < 1e-9, "rho {rho} back {back}");
        }
        // A point off the apex-chord-midpoint segment is projected onto it, not just measured
        // as a raw distance: well off to the side at the same height as a known rho still
        // recovers that rho.
        let on_axis = conic_point(a, apex, b, 0.6, 0.5);
        let off_axis = on_axis + Vec2::new(15.0, 0.0);
        assert!((conic_rho_from_point(a, apex, b, off_axis) - 0.6).abs() < 1e-9);
        // Degenerate apex (on the chord's midpoint): no segment to project onto, so the
        // fallback is a parabola rather than a division by zero.
        let mid = (a + b) * 0.5;
        assert_eq!(conic_rho_from_point(a, mid, b, Vec2::new(100.0, 100.0)), 0.5);
        // Always stays a valid, usable conic even for points far past either end.
        let far = mid + (apex - mid) * 50.0;
        let r = conic_rho_from_point(a, apex, b, far);
        assert!(r > 0.0 && r < 1.0);
    }

    #[test]
    fn control_spline_is_clamped_and_conic_hits_its_ends() {
        let p = [Vec2::new(0.0, 0.0), Vec2::new(0.0, 10.0), Vec2::new(10.0, 10.0), Vec2::new(10.0, 0.0)];
        let poly = spline_polyline(&p, true, 3);
        assert!(poly.first().unwrap().dist(p[0]) < 1e-12 && poly.last().unwrap().dist(p[3]) < 1e-12);
        // Cubic Bézier midpoint.
        let mid = poly[poly.len() / 2];
        assert!(mid.dist(Vec2::new(5.0, 7.5)) < 1e-9, "{mid:?}");
        let c = conic_polyline(
            Vec2::new(10.0, 0.0),
            Vec2::new(10.0, 10.0),
            Vec2::new(0.0, 10.0),
            std::f64::consts::FRAC_1_SQRT_2 / (1.0 + std::f64::consts::FRAC_1_SQRT_2),
        );
        // w = cos(45°): a quarter circle of radius 10 about the origin.
        assert!(c.iter().all(|q| (q.len() - 10.0).abs() < 1e-9));
        let e = ellipse_polyline(Vec2::ZERO, Vec2::new(5.0, 0.0), 2.0);
        assert!(e.iter().all(|q| ((q.x / 5.0).det_powi(2) + (q.y / 2.0).det_powi(2) - 1.0).abs() < 1e-9));
    }

    /// #38663: the distances of many points at once are those of one point at a time, to the last
    /// bit: along a wave (as a tangency's samples run), on ties (a closed square from its centre
    /// and corners, a grid whose segments repeat), far from the origin, with values that are not
    /// finite, and for polylines of every length around a chunk's.
    #[test]
    fn distances_of_many_points_match_one_at_a_time_bit_for_bit() {
        let wave = |n: usize, x0: f64| -> Vec<Vec2> { (0..n).map(|i| Vec2::new(x0 + 0.1 * i as f64, 6.0 * (0.05 * i as f64).det_sin())).collect() };
        let mut rng = crate::tests::Lcg(38663);
        let mut scatter = |n: usize, whole: bool| -> Vec<Vec2> {
            (0..n)
                .map(|_| {
                    let (x, y) = (rng.range(0.0, 5.0), rng.range(0.0, 5.0));
                    if whole { Vec2::new(x.floor(), y.floor()) } else { Vec2::new(x, y) }
                })
                .collect()
        };
        let square: Vec<Vec2> = (0..=80)
            .map(|i| {
                let t = f64::from(i % 20);
                match i / 20 % 4 {
                    0 => Vec2::new(t, 0.0),
                    1 => Vec2::new(20.0, t),
                    2 => Vec2::new(20.0 - t, 20.0),
                    _ => Vec2::new(0.0, 20.0 - t),
                }
            })
            .collect();
        let mut on_square = vec![Vec2::new(10.0, 10.0), Vec2::new(-3.0, -3.0)];
        on_square.extend(&square);
        let grid = scatter(150, true);
        let mut odd = scatter(100, false);
        odd[20].x = f64::NAN;
        odd[40].y = f64::INFINITY;
        odd[60] = Vec2::new(-1e300, 1e300);
        let far = |p: Vec<Vec2>| p.into_iter().map(|p| p + Vec2::new(1e7, -1e7)).collect::<Vec<_>>();
        let mut cases = vec![
            (wave(601, 60.0), wave(601, 0.0)),
            (wave(300, 0.0), wave(300, 0.0)),
            (far(wave(200, 20.0)), far(wave(200, 0.0))),
            (square, on_square),
            (grid.clone(), grid),
            (scatter(200, false), scatter(200, false)),
            (odd.clone(), odd.clone()),
            (wave(100, 0.0), odd),
        ];
        cases.extend((0..36).map(|n| (wave(n, 1.0), wave(20, 0.0))));
        for (case, (poly, points)) in cases.iter().enumerate() {
            let one: Vec<u64> = points.iter().map(|q| polyline_signed_dist(poly, *q).to_bits()).collect();
            let many: Vec<u64> = polyline_signed_dists(poly, points).into_iter().map(f64::to_bits).collect();
            assert_eq!(many, one, "case {case}");
        }
    }
}
