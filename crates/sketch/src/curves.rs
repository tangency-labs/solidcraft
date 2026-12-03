//! Free-form sketch curves: ellipses, splines (through fit points, or a clamped B-spline over
//! control points) and conics (rational quadratic Béziers). Evaluation works on positions so
//! the solver can use it with trial values.

use solidcraft_geom::prelude::*;
use std::f64::consts::TAU;

use solidcraft_kernel::api::record::{MAX_BEZIER_DEGREE, Seg2, Vec2, Vec3};

/// Maximum number of active control points per B-spline span (`MAX_BEZIER_DEGREE + 1`).
pub(crate) const MAX_BSPLINE_COLS: usize = MAX_BEZIER_DEGREE + 1;

/// Exact closest-point result on a non-rational B-spline, including the active control point
/// indices, basis weights, and unit left normal for the envelope-theorem Jacobian of
/// `PointOnCurve` constraints.
pub(crate) struct BsplineClosest {
    pub(crate) signed_dist: f64,
    pub(crate) normal: Vec2,
    pub(crate) degree: usize,
    pub(crate) cp_indices: [usize; MAX_BSPLINE_COLS],
    pub(crate) basis: [f64; MAX_BSPLINE_COLS],
    pub(crate) analytic_grad_ok: bool,
}

/// Exact squared distance from `q` to the axis-aligned bounding box of a segment's control points
/// (a guaranteed lower bound on `min_t |q - seg(t)|^2` for convex-hull curves).
pub(crate) fn seg_ctrl_aabb_dist2(seg: &Seg2, q: Vec2) -> f64 {
    match *seg {
        Seg2::Line { a, b } => points_aabb_dist2([a, b].into_iter(), q),
        Seg2::Cubic { p0, p1, p2, p3 } => points_aabb_dist2([p0, p1, p2, p3].into_iter(), q),
        Seg2::Bezier { n, ref p } => {
            let count = (usize::from(n) + 1).min(p.len());
            points_aabb_dist2(p.iter().take(count).copied(), q)
        }
        Seg2::Conic { a, apex, b, w } if w > 0.0 => points_aabb_dist2([a, apex, b].into_iter(), q),
        Seg2::Arc { .. } | Seg2::Conic { .. } => 0.0,
    }
}

fn points_aabb_dist2(mut pts: impl Iterator<Item = Vec2>, q: Vec2) -> f64 {
    let Some(first) = pts.next() else { return 0.0 };
    let (mut min_x, mut max_x, mut min_y, mut max_y) = (first.x, first.x, first.y, first.y);
    for p in pts {
        min_x = min_x.min(p.x);
        max_x = max_x.max(p.x);
        min_y = min_y.min(p.y);
        max_y = max_y.max(p.y);
    }
    let dx = if q.x < min_x {
        min_x - q.x
    } else if q.x > max_x {
        q.x - max_x
    } else {
        0.0
    };
    let dy = if q.y < min_y {
        min_y - q.y
    } else if q.y > max_y {
        q.y - max_y
    } else {
        0.0
    };
    dx * dx + dy * dy
}

/// Basis functions `N[0..=k]`, first derivatives `dN[0..=k]`, and second derivatives `ddN[0..=k]`
/// at parameter `u` inside knot span `[knot(s), knot(s + 1)]` (Piegl & Tiller, Algorithm A2.3).
fn bspline_basis_ders2(
    s: usize,
    k: usize,
    u: f64,
    knot: &dyn Fn(usize) -> f64,
) -> Option<([f64; MAX_BSPLINE_COLS], [f64; MAX_BSPLINE_COLS], [f64; MAX_BSPLINE_COLS])> {
    if k == 0 || k > MAX_BEZIER_DEGREE || !u.is_finite() {
        return None;
    }
    let mut ndu = [[0.0_f64; MAX_BSPLINE_COLS]; MAX_BSPLINE_COLS];
    let mut left = [0.0_f64; MAX_BSPLINE_COLS];
    let mut right = [0.0_f64; MAX_BSPLINE_COLS];
    ndu[0][0] = 1.0;
    for j in 1..=k {
        let ku_l = knot(s.checked_add(1)?.checked_sub(j)?);
        let ku_r = knot(s.checked_add(j)?);
        *left.get_mut(j)? = u - ku_l;
        *right.get_mut(j)? = ku_r - u;
        let mut saved = 0.0;
        for r in 0..j {
            let denom = *right.get(r + 1)? + *left.get(j - r)?;
            if !(denom.abs() > 1e-300) || !denom.is_finite() {
                return None;
            }
            *ndu.get_mut(j)?.get_mut(r)? = denom;
            let temp = *ndu.get(r)?.get(j - 1)? / denom;
            *ndu.get_mut(r)?.get_mut(j)? = saved + *right.get(r + 1)? * temp;
            saved = *left.get(j - r)? * temp;
        }
        *ndu.get_mut(j)?.get_mut(j)? = saved;
    }
    let mut ders = [[0.0_f64; MAX_BSPLINE_COLS]; 3];
    for j in 0..=k {
        *ders[0].get_mut(j)? = *ndu.get(j)?.get(k)?;
    }
    let max_d = k.min(2);
    let mut a = [[0.0_f64; MAX_BSPLINE_COLS]; 2];
    for r in 0..=k {
        let (mut s1, mut s2) = (0usize, 1usize);
        a[0][0] = 1.0;
        for d in 1..=max_d {
            let mut sum = 0.0;
            let rk = r as isize - d as isize;
            let pk = k - d;
            if r >= d {
                let idx = r - d;
                let denom = *ndu.get(pk + 1)?.get(idx)?;
                if !(denom.abs() > 1e-300) {
                    return None;
                }
                let val = *a.get(s1)?.first()? / denom;
                *a.get_mut(s2)?.first_mut()? = val;
                sum = val * *ndu.get(idx)?.get(pk)?;
            }
            let j1: usize = if rk >= -1 { 1 } else { (-rk) as usize };
            let j2: usize = if (r as isize) - 1 <= pk as isize { d - 1 } else { k - r };
            for j in j1..=j2 {
                let idx = usize::try_from(rk + j as isize).ok()?;
                let denom = *ndu.get(pk + 1)?.get(idx)?;
                if !(denom.abs() > 1e-300) {
                    return None;
                }
                let val = (*a.get(s1)?.get(j)? - *a.get(s1)?.get(j - 1)?) / denom;
                *a.get_mut(s2)?.get_mut(j)? = val;
                sum += val * *ndu.get(idx)?.get(pk)?;
            }
            if r <= pk {
                let denom = *ndu.get(pk + 1)?.get(r)?;
                if !(denom.abs() > 1e-300) {
                    return None;
                }
                let val = -*a.get(s1)?.get(d - 1)? / denom;
                *a.get_mut(s2)?.get_mut(d)? = val;
                sum += val * *ndu.get(r)?.get(pk)?;
            }
            *ders.get_mut(d)?.get_mut(r)? = sum;
            std::mem::swap(&mut s1, &mut s2);
        }
    }
    let f1 = k as f64;
    let f2 = (k * k.saturating_sub(1)) as f64;
    for j in 0..=k {
        *ders[1].get_mut(j)? *= f1;
        *ders[2].get_mut(j)? *= f2;
    }
    Some((ders[0], ders[1], ders[2]))
}

/// Evaluate only the basis functions `N[0..=k]` (without derivatives) on span `s` at `u`, for
/// fast coarse sampling before Newton refinement.
fn bspline_eval_point(s: usize, k: usize, u: f64, span_ctrl: &[Vec2; MAX_BSPLINE_COLS], knot: &dyn Fn(usize) -> f64) -> Option<Vec2> {
    if k == 0 || k > MAX_BEZIER_DEGREE || !u.is_finite() {
        return None;
    }
    let mut n = [0.0_f64; MAX_BSPLINE_COLS];
    let mut left = [0.0_f64; MAX_BSPLINE_COLS];
    let mut right = [0.0_f64; MAX_BSPLINE_COLS];
    n[0] = 1.0;
    for j in 1..=k {
        *left.get_mut(j)? = u - knot(s.checked_add(1)?.checked_sub(j)?);
        *right.get_mut(j)? = knot(s.checked_add(j)?) - u;
        let mut saved = 0.0;
        for r in 0..j {
            let denom = *right.get(r + 1)? + *left.get(j - r)?;
            if !(denom.abs() > 1e-300) || !denom.is_finite() {
                return None;
            }
            let temp = *n.get(r)? / denom;
            *n.get_mut(r)? = saved + *right.get(r + 1)? * temp;
            saved = *left.get(j - r)? * temp;
        }
        *n.get_mut(j)? = saved;
    }
    let mut pt = Vec2::ZERO;
    for r in 0..=k {
        pt += *span_ctrl.get(r)? * *n.get(r)?;
    }
    Some(pt)
}

/// Exact closest point on a non-rational control B-spline (open uniform, closed periodic uniform,
/// or non-rational custom-knot NURBS) evaluated directly via Cox–de Boor with exact convex-hull
/// AABB pruning per span — avoiding Bézier conversion and irrelevant spans.
pub(crate) fn bspline_closest(ctrl: &[Vec2], degree: u8, periodic: bool, nurbs: Option<&crate::nurbs::Nurbs>, q: Vec2) -> Option<BsplineClosest> {
    let n = ctrl.len();
    if n < 2 || !q.x.is_finite() || !q.y.is_finite() || ctrl.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
        return None;
    }
    enum KnotMode<'a> {
        OpenUniform { k: usize, n: usize, spans: f64 },
        ClosedUniform,
        Custom(&'a [f64]),
    }
    let (k, span_range, mode, u_min, u_max) = if let Some(nurbs) = nurbs {
        if periodic || nurbs.weights.windows(2).any(|pair| pair[0] != pair[1]) || nurbs.check(n, degree).is_err() {
            return None;
        }
        let k = usize::from(degree);
        if k == 0 || k > MAX_BEZIER_DEGREE {
            return None;
        }
        let u_min = *nurbs.knots.get(k)?;
        let u_max = *nurbs.knots.get(n)?;
        (k, k..n, KnotMode::Custom(&nurbs.knots), u_min, u_max)
    } else if periodic {
        let k = usize::from(degree);
        if k == 0 || k > MAX_BEZIER_DEGREE || n < k + 1 {
            return None;
        }
        (k, k..(n + k), KnotMode::ClosedUniform, k as f64, (n + k) as f64)
    } else {
        let k = usize::from(degree).min(MAX_BEZIER_DEGREE).min(n.saturating_sub(1)).max(1);
        let spans = (n - k) as f64;
        (k, k..n, KnotMode::OpenUniform { k, n, spans }, 0.0, 1.0)
    };
    let domain_len = u_max - u_min;
    if !(domain_len > 1e-15) || !domain_len.is_finite() {
        return None;
    }
    let knot = |j: usize| -> f64 {
        match mode {
            KnotMode::OpenUniform { k, n, spans } => {
                if j <= k {
                    0.0
                } else if j >= n {
                    1.0
                } else {
                    (j - k) as f64 / spans
                }
            }
            KnotMode::ClosedUniform => j as f64,
            KnotMode::Custom(knots) => knots.get(j).copied().unwrap_or(u_max),
        }
    };

    // Exact convex-hull AABB lower bound per knot span.
    let mut candidates: Vec<(f64, usize)> = Vec::with_capacity(span_range.len());
    for s in span_range {
        let (u_lo, u_hi) = (knot(s), knot(s + 1));
        if !(u_hi > u_lo + 1e-15) {
            continue;
        }
        let mut lb_pts = [Vec2::ZERO; MAX_BSPLINE_COLS];
        for r in 0..=k {
            let idx = if periodic { (s - k + r) % n } else { s - k + r };
            *lb_pts.get_mut(r)? = *ctrl.get(idx)?;
        }
        let lb2 = points_aabb_dist2(lb_pts.iter().take(k + 1).copied(), q);
        candidates.push((lb2, s));
    }
    if candidates.is_empty() {
        return None;
    }
    candidates.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let samples = (3 * k).max(12);
    let mut best_d = f64::INFINITY;
    let mut best_u = u_min;
    let mut best_span = 0usize;
    let mut best_pt = Vec2::ZERO;
    let mut best_d1 = Vec2::ZERO;
    let mut best_basis = [0.0_f64; MAX_BSPLINE_COLS];
    let mut best_cp = [0usize; MAX_BSPLINE_COLS];
    let mut near_tie = false;

    let param_sep = |a: f64, b: f64| -> f64 {
        let diff = (a - b).abs();
        if periodic { diff.min((domain_len - diff).abs()) } else { diff }
    };

    for (lb2, s) in candidates {
        if best_d.is_finite() {
            // Keep a margin above best_d so we also catch distinct branches within the tie band.
            let guard = best_d + 1e-4 * (1.0 + best_d);
            if lb2 > guard * guard {
                break;
            }
        }
        let (u_lo, u_hi) = (knot(s), knot(s + 1));
        let span_len = u_hi - u_lo;
        let mut span_ctrl = [Vec2::ZERO; MAX_BSPLINE_COLS];
        let mut span_cp = [0usize; MAX_BSPLINE_COLS];
        for r in 0..=k {
            let idx = if periodic { (s - k + r) % n } else { s - k + r };
            *span_ctrl.get_mut(r)? = *ctrl.get(idx)?;
            *span_cp.get_mut(r)? = idx;
        }
        let mut sample_d = [f64::INFINITY; 32];
        let m = samples.min(sample_d.len() - 1);
        for (j, slot) in sample_d.iter_mut().take(m + 1).enumerate() {
            let u = u_lo + span_len * (j as f64 / m as f64);
            if let Some(pt) = bspline_eval_point(s, k, u, &span_ctrl, &knot) {
                *slot = pt.dist(q);
            }
        }
        let lowest = sample_d.iter().take(m + 1).enumerate().min_by(|a, b| a.1.total_cmp(b.1)).map_or(0, |(j, _)| j);
        let refine_at = |j: usize| -> Option<(f64, Vec2, Vec2, [f64; MAX_BSPLINE_COLS])> {
            let mut u = u_lo + span_len * (j as f64 / m as f64);
            let mut lo = u_lo + span_len * (j.saturating_sub(1) as f64 / m as f64);
            let mut hi = u_lo + span_len * ((j + 1).min(m) as f64 / m as f64);
            let tol = 1e-14 * span_len;
            for _ in 0..24 {
                let (nv, dnv, ddnv) = bspline_basis_ders2(s, k, u, &knot)?;
                let (mut pt, mut d1, mut d2) = (Vec2::ZERO, Vec2::ZERO, Vec2::ZERO);
                for r in 0..=k {
                    let cp = *span_ctrl.get(r)?;
                    pt += cp * *nv.get(r)?;
                    d1 += cp * *dnv.get(r)?;
                    d2 += cp * *ddnv.get(r)?;
                }
                let h = pt - q;
                let f = h.dot(d1);
                let df = d1.dot(d1) + h.dot(d2);
                if f < 0.0 {
                    lo = u;
                } else if f > 0.0 {
                    hi = u;
                } else {
                    return Some((u, pt, d1, nv));
                }
                let next = if df.is_finite() && df > 1e-300 {
                    let step = u - f / df;
                    if (step - u).abs() <= tol {
                        return Some((u, pt, d1, nv));
                    }
                    if step > lo && step < hi { step } else { 0.5 * (lo + hi) }
                } else {
                    0.5 * (lo + hi)
                };
                if (hi - lo) <= tol {
                    u = next;
                    break;
                }
                u = next;
            }
            let (nv, dnv, _) = bspline_basis_ders2(s, k, u, &knot)?;
            let (mut pt, mut d1) = (Vec2::ZERO, Vec2::ZERO);
            for r in 0..=k {
                let cp = *span_ctrl.get(r)?;
                pt += cp * *nv.get(r)?;
                d1 += cp * *dnv.get(r)?;
            }
            Some((u, pt, d1, nv))
        };

        let mut consider = |j: usize| {
            let Some((u, pt, d1, nv)) = refine_at(j) else { return };
            let d = pt.dist(q);
            if !d.is_finite() {
                return;
            }
            let distinct = best_d.is_finite() && param_sep(u, best_u) > 1e-4 * domain_len && pt.dist(best_pt) > 1e-5 * (1.0 + best_d.min(d));
            if best_d.is_finite() && distinct && (d - best_d).abs() <= 1e-5 * (1.0 + best_d.min(d)) {
                near_tie = true;
            }
            let better = !best_d.is_finite() || d + 1e-12 * (1.0 + d) < best_d || ((d - best_d).abs() <= 1e-12 * (1.0 + d) && u < best_u);
            if better {
                best_d = d;
                best_u = u;
                best_span = s;
                best_pt = pt;
                best_d1 = d1;
                best_basis = nv;
                best_cp = span_cp;
            }
        };

        consider(lowest);
        for j in 0..=m {
            if j == lowest {
                continue;
            }
            let dj = sample_d.get(j).copied().unwrap_or(f64::INFINITY);
            let left_ok = j == 0 || dj < sample_d.get(j - 1).copied().unwrap_or(f64::INFINITY);
            let right_ok = j == m || dj <= sample_d.get(j + 1).copied().unwrap_or(f64::INFINITY);
            if left_ok && right_ok {
                consider(j);
            }
        }
    }

    if !best_d.is_finite() {
        return None;
    }
    let delta = q - best_pt;
    let d = delta.len();
    let signed_dist = if best_d1.cross(delta) >= 0.0 { d } else { -d };
    let t_len = best_d1.len();
    let is_interior = periodic || (best_u > u_min + 1e-7 * domain_len && best_u < u_max - 1e-7 * domain_len);
    let (span_lo, span_hi) = (knot(best_span), knot(best_span + 1));
    let span_eps = 1e-7 * (span_hi - span_lo);
    let at_left_c0 = (best_u - span_lo).abs() <= span_eps && (knot(best_span) - knot(best_span.saturating_sub(k - 1))).abs() <= 1e-12;
    let at_right_c0 = (span_hi - best_u).abs() <= span_eps && (knot(best_span + k) - knot(best_span + 1)).abs() <= 1e-12;
    let smooth_c1 = !at_left_c0 && !at_right_c0;
    let ortho_ok = t_len > 1e-12 && delta.dot(best_d1).abs() <= 1e-6 * t_len * (1.0 + d);
    let normal = if t_len > 1e-12 { Vec2::new(-best_d1.y / t_len, best_d1.x / t_len) } else { Vec2::ZERO };
    let analytic_grad_ok =
        is_interior && smooth_c1 && ortho_ok && !near_tie && signed_dist.is_finite() && normal.x.is_finite() && normal.y.is_finite();
    Some(BsplineClosest { signed_dist, normal, degree: k, cp_indices: best_cp, basis: best_basis, analytic_grad_ok })
}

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

/// The point at share `at` (0 to 1) of the length of the pieces `segs`, measured along them from
/// the first one's start. Lines and arcs are measured exactly; other pieces over
/// [`ALONG_SAMPLES`] chords each. The point is evaluated on its piece, so it lies on the curve.
/// `None` without pieces or for a share that is not a number.
pub fn point_along(segs: &[solidcraft_kernel::api::record::Seg2], at: f64) -> Option<Vec2> {
    use solidcraft_kernel::api::record::Seg2;
    let first = segs.first()?;
    if !at.is_finite() {
        return None;
    }
    // Per piece: its cumulative lengths at t = i / n.
    let tables: Vec<Vec<f64>> = segs
        .iter()
        .map(|s| match *s {
            Seg2::Line { a, b } => vec![0.0, a.dist(b)],
            Seg2::Arc { radius, sweep, .. } => vec![0.0, (radius * sweep).abs()],
            _ => {
                let mut acc = 0.0;
                let mut prev = s.point_at(0.0);
                let mut t = Vec::with_capacity(ALONG_SAMPLES + 1);
                t.push(0.0);
                for i in 1..=ALONG_SAMPLES {
                    let q = s.point_at(i as f64 / ALONG_SAMPLES as f64);
                    acc += prev.dist(q);
                    prev = q;
                    t.push(acc);
                }
                t
            }
        })
        .collect();
    let total: f64 = tables.iter().filter_map(|t| t.last()).sum();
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
    c + u * t.cos() + v * t.sin()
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
        return bspline_at(p, degree.clamp(1, solidcraft_kernel::api::record::MAX_BEZIER_DEGREE as u8) as usize, t);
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
    a * (1.0 - t).powi(3) + b * (3.0 * t * (1.0 - t).powi(2)) + c * (3.0 * t * t * (1.0 - t)) + d * t.powi(3)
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
            out.push(a * (1.0 - t).powi(3) + b * (3.0 * t * (1.0 - t).powi(2)) + c * (3.0 * t * t * (1.0 - t)) + d * t.powi(3));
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
/// (Boehm knot insertion until every interior knot has multiplicity `degree`).
pub fn bspline_beziers(ctrl: &[Vec2], degree: usize) -> Vec<Vec<Vec2>> {
    let n = ctrl.len();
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
        return bspline_polyline(p, degree.clamp(1, solidcraft_kernel::api::record::MAX_BEZIER_DEGREE as u8) as usize);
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
    let mut best = (f64::INFINITY, 1.0);
    for w in poly.windows(2) {
        let (a, b) = (w[0], w[1]);
        let d = b - a;
        let l2 = d.len2();
        let t = if l2 > 0.0 { ((q - a).dot(d) / l2).clamp(0.0, 1.0) } else { 0.0 };
        let dist = q.dist(a + d * t);
        if dist < best.0 {
            best = (dist, if d.cross(q - a) >= 0.0 { 1.0 } else { -1.0 });
        }
    }
    best.0 * best.1
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(e.iter().all(|q| ((q.x / 5.0).powi(2) + (q.y / 2.0).powi(2) - 1.0).abs() < 1e-9));
    }

    #[test]
    fn bspline_closest_matches_bezier_decomposition_and_finite_difference_gradient() {
        let ctrl: Vec<Vec2> = (0..14).map(|i| Vec2::new(i as f64 * 10.0, 15.0 * (i as f64 * 0.7).sin())).collect();
        for degree in [1u8, 2, 3, 5, 7, 9] {
            let k = usize::from(degree);
            let segs: Vec<Seg2> = bspline_beziers(&ctrl, k).iter().filter_map(|span| solidcraft_geom::bezier(span)).collect();
            for probe in [Vec2::new(35.0, 8.0), Vec2::new(72.5, -18.0), Vec2::new(112.0, 12.0), Vec2::new(5.0, 2.0)] {
                let hit = bspline_closest(&ctrl, degree, false, None, probe).expect("bspline_closest");
                let want = segs
                    .iter()
                    .map(|seg| {
                        let t = seg.closest_param(probe);
                        let delta = probe - seg.point_at(t);
                        let d = delta.len();
                        (d, if seg.derivative(t).cross(delta) >= 0.0 { d } else { -d })
                    })
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .unwrap()
                    .1;
                assert!((hit.signed_dist - want).abs() < 1e-9, "deg {degree} probe {probe:?}: got {} want {want}", hit.signed_dist);
                if hit.analytic_grad_ok {
                    let h = 1e-7;
                    let gx = (bspline_closest(&ctrl, degree, false, None, probe + Vec2::new(h, 0.0)).unwrap().signed_dist
                        - bspline_closest(&ctrl, degree, false, None, probe - Vec2::new(h, 0.0)).unwrap().signed_dist)
                        / (2.0 * h);
                    let gy = (bspline_closest(&ctrl, degree, false, None, probe + Vec2::new(0.0, h)).unwrap().signed_dist
                        - bspline_closest(&ctrl, degree, false, None, probe - Vec2::new(0.0, h)).unwrap().signed_dist)
                        / (2.0 * h);
                    assert!((hit.normal.x - gx).abs() < 1e-6 && (hit.normal.y - gy).abs() < 1e-6, "deg {degree} q grad");
                    for cp in 0..ctrl.len() {
                        let mut plus = ctrl.clone();
                        plus[cp].x += h;
                        let mut minus = ctrl.clone();
                        minus[cp].x -= h;
                        let fd_x = (bspline_closest(&plus, degree, false, None, probe).unwrap().signed_dist
                            - bspline_closest(&minus, degree, false, None, probe).unwrap().signed_dist)
                            / (2.0 * h);
                        let mut analytic_x = 0.0;
                        for r in 0..=hit.degree {
                            if hit.cp_indices[r] == cp {
                                analytic_x -= hit.basis[r] * hit.normal.x;
                            }
                        }
                        assert!((analytic_x - fd_x).abs() < 1e-6, "deg {degree} cp {cp} x: {analytic_x} vs {fd_x}");
                    }
                }
            }
        }
        // Closed periodic quintic control spline.
        let ring: Vec<Vec2> = (0..10)
            .map(|i| {
                let a = TAU * i as f64 / 10.0;
                Vec2::new(20.0 * a.cos(), 14.0 * a.sin())
            })
            .collect();
        let pieces = crate::nurbs::closed_control_beziers(&ring, 5).unwrap();
        let segs: Vec<Seg2> = pieces.iter().filter_map(|span| solidcraft_geom::bezier(span)).collect();
        let probe = Vec2::new(18.0, 9.0);
        let hit = bspline_closest(&ring, 5, true, None, probe).unwrap();
        let want = segs
            .iter()
            .map(|seg| {
                let t = seg.closest_param(probe);
                let delta = probe - seg.point_at(t);
                let d = delta.len();
                (d, if seg.derivative(t).cross(delta) >= 0.0 { d } else { -d })
            })
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .unwrap()
            .1;
        assert!((hit.signed_dist - want).abs() < 1e-9, "periodic got {} want {want}", hit.signed_dist);
        assert!(hit.analytic_grad_ok);
    }
}
