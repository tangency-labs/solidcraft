//! The offset of a planar polynomial B-spline curve as one compact cubic B-spline, with a
//! certified bound on its distance from the exact offset.
//!
//! Upstream: none (not upstream; solidcore-native).
//!
//! | Rust                    | Upstream |
//! |-------------------------|----------|
//! | [`fit_planar_offset`]   | none     |
//! | [`profile_on_knots`]    | none     |
//! | [`bezier_pieces`]       | none     |
//! | [`split_profile_at`]    | none     |
//! | [`certify_offset_piece`] | none    |
//!
//! Deviations: none (no upstream counterpart). The bound's subdivision recursion is capped at
//! `MAX_BOUND_SPLITS` (6) levels, the spans at [`MAX_OFFSET_SPANS`].
//!
//! The offset of `B(t)` by `d` is `O(t) = B(t) + d n(t)`, `n` the unit normal to the right
//! of `B'` in the plane. It is not a polynomial curve, so it is fitted: one cubic Hermite
//! piece per span through `O` and `O'` at the span's ends, a span halved only where its
//! piece is not proved within the tolerance. The pieces join with one derivative (a double
//! knot), so the fit is one clamped cubic B-spline. Its breakpoints include every knot of
//! `B` (where `O` is only as smooth as `B'`), and nothing else is forced.
//!
//! # The certificate
//!
//! For a piece `F` and the profile `B` on the same span, write `D = F - B`,
//! `p = D x B'`, `q = D . B'` and `s = |B'|^2`: polynomials. Then
//! `D = (p n + q tau) / sqrt(s)` (`tau` the unit tangent), so the distance from the exact
//! offset point at the same parameter is
//! `|F - O| = sqrt((p / sqrt(s) - d)^2 + q^2 / s)`.
//! Where `p d >= 0` (`F` on the offset's side), `|p / sqrt(s) - d| = |p^2 - d^2 s| /
//! (s (|p| / sqrt(s) + |d|)) <= max|p^2 - d^2 s| / (min s |d|)`, and
//! `|q| / sqrt(s) <= max|q| / sqrt(min s)`. Every max and min is taken over the Bernstein
//! coefficients of the polynomial on the span (the convex hull property: the values lie
//! between the least and the largest coefficient), and a span whose bound is too coarse is
//! split in two (de Casteljau) and bounded again. The coefficients are formed in floating
//! point; each bound is grown by a relative rounding allowance far above their error.
//!
//! The same polynomials prove the offset regular where it is used: `O' = B' (1 + d c /
//! |B'|^3)` with `c = B' x B''`, so `O` runs the way `B` does wherever `1 + d c / |B'|^3`
//! stays positive. A fit is refused (`None`) unless that factor is proved at least
//! [`MIN_SPEED_RATIO`] everywhere: there the offset folds (the distance passes a radius of
//! curvature on the concave side) and is not one curve.

use crate::math::Point2;

/// The least `|O'| / |B'|` a fitted offset may have anywhere (see the module notes).
pub const MIN_SPEED_RATIO: f64 = 0.1;

/// The most spans a fit may have before it gives up (`None`).
pub const MAX_OFFSET_SPANS: usize = 1024;

/// How many times a span's bound is split at most (the proof of a finished fit).
const MAX_BOUND_SPLITS: u32 = 6;

/// How many times a candidate Hermite span's bound is split before the span itself is halved
/// (halving the span is the cheaper way down while its true error is over).
const SEARCH_SPLITS: u32 = 2;

/// The relative rounding allowance on every bound formed from coefficients.
const ROUNDING: f64 = 1.0e-12;

/// A cubic B-spline in the plane: clamped, `knots` the full knot vector.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanarSpline {
    /// The full knot vector (degree 3, clamped).
    pub knots: Vec<f64>,
    /// The control points.
    pub points: Vec<Point2>,
}

/// A fitted offset: the curve, and the bound proved on its distance from the exact offset
/// at the same parameter.
#[derive(Debug, Clone, PartialEq)]
pub struct OffsetFit {
    /// The offset, a clamped cubic B-spline with a double knot at every breakpoint.
    pub curve: PlanarSpline,
    /// The breakpoints (the curve's distinct knots), the ends included.
    pub breaks: Vec<f64>,
    /// Proved: `|F(t) - O(t)| <= bound` for every t of the domain.
    pub bound: f64,
}

/// One cubic Bezier piece of the profile on `[a, b]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ProfilePiece {
    /// The span's start.
    pub a: f64,
    /// The span's end.
    pub b: f64,
    /// Its Bezier control points.
    pub cps: [Point2; 4],
}

// ----- small Bernstein helpers (degree-generic on slices, no indexing) -----

fn coeff_min(c: &[f64]) -> f64 {
    c.iter().copied().fold(f64::INFINITY, f64::min)
}

fn coeff_max_abs(c: &[f64]) -> f64 {
    c.iter().copied().fold(0.0, |m, x| m.max(x.abs()))
}

fn binom(n: usize, k: usize) -> f64 {
    if k > n {
        return 0.0;
    }
    let k = k.min(n - k);
    let mut r = 1.0;
    for i in 0..k {
        r = r * (n - i) as f64 / (i + 1) as f64;
    }
    r
}

/// The Bernstein coefficients of the product of two polynomials in Bernstein form on the
/// same interval.
fn product(f: &[f64], g: &[f64]) -> Vec<f64> {
    let m = f.len().saturating_sub(1);
    let n = g.len().saturating_sub(1);
    let mut out = vec![0.0; m + n + 1];
    for (i, &fi) in f.iter().enumerate() {
        for (j, &gj) in g.iter().enumerate() {
            if let Some(o) = out.get_mut(i + j) {
                *o += binom(m, i) * binom(n, j) / binom(m + n, i + j) * fi * gj;
            }
        }
    }
    out
}

/// Degree elevation of a Bernstein polynomial by `by`.
fn elevate(f: &[f64], by: usize) -> Vec<f64> {
    let mut cur = f.to_vec();
    for _ in 0..by {
        let n = cur.len(); // new degree n
        let mut next = Vec::with_capacity(n + 1);
        for i in 0..=n {
            let a = if i == 0 {
                0.0
            } else {
                cur.get(i - 1).copied().unwrap_or(0.0)
            };
            let b = cur.get(i).copied().unwrap_or(0.0);
            let w = i as f64 / n as f64;
            next.push(w * a + (1.0 - w) * b);
        }
        cur = next;
    }
    cur
}

fn sub(f: &[f64], g: &[f64]) -> Vec<f64> {
    f.iter().zip(g).map(|(a, b)| a - b).collect()
}

fn scale(f: &[f64], s: f64) -> Vec<f64> {
    f.iter().map(|a| a * s).collect()
}

/// De Casteljau split of a Bezier (points) at `t` in `[0, 1]`.
fn split_points(c: &[Point2], t: f64) -> (Vec<Point2>, Vec<Point2>) {
    let mut left = Vec::with_capacity(c.len());
    let mut right = Vec::with_capacity(c.len());
    let mut cur = c.to_vec();
    while let Some(&first) = cur.first() {
        left.push(first);
        if let Some(&last) = cur.last() {
            right.push(last);
        }
        let next: Vec<Point2> = cur
            .iter()
            .zip(cur.iter().skip(1))
            .map(|(&p, &q)| Point2::new(p.x + t * (q.x - p.x), p.y + t * (q.y - p.y)))
            .collect();
        cur = next;
    }
    right.reverse();
    (left, right)
}

/// The Bezier restricted to `[t0, t1]` of its own `[0, 1]`.
pub(crate) fn restrict(c: &[Point2], t0: f64, t1: f64) -> Vec<Point2> {
    let (_, right) = split_points(c, t0);
    if t0 >= 1.0 {
        return right;
    }
    let u = (t1 - t0) / (1.0 - t0);
    let (left, _) = split_points(&right, u.clamp(0.0, 1.0));
    left
}

/// The hodograph (derivative in the Bezier's own `[0, 1]`).
fn hodograph(c: &[Point2]) -> Vec<Point2> {
    let n = c.len().saturating_sub(1) as f64;
    c.iter()
        .zip(c.iter().skip(1))
        .map(|(&p, &q)| Point2::new(n * (q.x - p.x), n * (q.y - p.y)))
        .collect()
}

fn xs(c: &[Point2]) -> Vec<f64> {
    c.iter().map(|p| p.x).collect()
}

fn ys(c: &[Point2]) -> Vec<f64> {
    c.iter().map(|p| p.y).collect()
}

fn cross_poly(a: &[Point2], b: &[Point2]) -> Vec<f64> {
    sub(&product(&xs(a), &ys(b)), &product(&ys(a), &xs(b)))
}

fn dot_poly(a: &[Point2], b: &[Point2]) -> Vec<f64> {
    let x = product(&xs(a), &xs(b));
    let y = product(&ys(a), &ys(b));
    x.iter().zip(&y).map(|(p, q)| p + q).collect()
}

/// The proved bound of `|F - O|` for the profile piece `bz` and the fitted piece `fz`, both
/// on the same span (their own `[0, 1]`), offset `d`, split while it is over `tol`; `None` where `F` is not proved on the
/// offset's side or the offset not regular ([`MIN_SPEED_RATIO`]) within the splits.
fn piece_bound(
    bz: &[Point2],
    fz: &[Point2],
    d: f64,
    tol: f64,
    depth: u32,
    max_depth: u32,
) -> Option<f64> {
    let try_split = |bz: &[Point2], fz: &[Point2]| -> Option<f64> {
        if depth >= max_depth.min(MAX_BOUND_SPLITS) {
            return None;
        }
        let (bl, br) = split_points(bz, 0.5);
        let (fl, fr) = split_points(fz, 0.5);
        let l = piece_bound(&bl, &fl, d, tol, depth + 1, max_depth)?;
        let r = piece_bound(&br, &fr, d, tol, depth + 1, max_depth)?;
        Some(l.max(r))
    };
    let db: Vec<Point2> = fz
        .iter()
        .zip(bz)
        .map(|(f, b)| Point2::new(f.x - b.x, f.y - b.y))
        .collect();
    let b1 = hodograph(bz);
    let b2 = hodograph(&b1);
    let p = cross_poly(&db, &b1);
    let q = dot_poly(&db, &b1);
    let s = dot_poly(&b1, &b1);
    let s_min = coeff_min(&s);
    let s_mag = coeff_max_abs(&s);
    // the offset regular: 1 + d c / |B'|^3 >= MIN_SPEED_RATIO, c = B' x B''. Where d c >= 0
    // it is at least 1; elsewhere (1 - m)^2 s^3 - d^2 c^2 > 0 proves it
    let c = cross_poly(&b1, &b2);
    let dc = scale(&c, d);
    let regular = coeff_min(&dc) >= 0.0 || {
        let s3 = product(&product(&s, &s), &s);
        let c2 = product(&c, &c);
        let m = (1.0 - MIN_SPEED_RATIO) * (1.0 - MIN_SPEED_RATIO);
        let lhs = scale(&s3, m);
        let rhs = scale(&elevate(&c2, s3.len().saturating_sub(c2.len())), d * d);
        let h = sub(&lhs, &rhs);
        coeff_min(&h) > ROUNDING * coeff_max_abs(&lhs).max(coeff_max_abs(&rhs))
    };
    // F on the offset's side: p d >= 0
    let pd = scale(&p, d);
    let side = coeff_min(&pd) >= 0.0;
    if !(regular && side && s_min > ROUNDING * s_mag && s_min > 0.0) {
        return try_split(bz, fz);
    }
    let p2 = product(&p, &p);
    let ds = scale(&elevate(&s, p2.len().saturating_sub(s.len())), d * d);
    let g = sub(&p2, &ds);
    let g_err = ROUNDING * (coeff_max_abs(&p2) + coeff_max_abs(&ds));
    let normal = (coeff_max_abs(&g) + g_err) / (s_min * d.abs());
    let q_err = ROUNDING * coeff_max_abs(&q).max(f64::MIN_POSITIVE);
    let tangential = (coeff_max_abs(&q) + q_err) / s_min.sqrt();
    let bound = (normal * normal + tangential * tangential).sqrt();
    // a bound over the tolerance may only be the convex hull's slack: the halves' bounds
    // close in on the true error (quadratically in the length), so it is split while over
    if bound > tol {
        if let Some(finer) = try_split(bz, fz) {
            return Some(finer.min(bound));
        }
    }
    Some(bound)
}

/// The proved bound of `|F - O|` (module notes) for the profile's cubic Bezier piece `bz`
/// and a cubic Bezier `fz` on the same span (their own `[0, 1]`), offset `d`: split while
/// over `tol`, as a fit's pieces are proved. `None` where `F` is not proved on the offset's
/// side or the offset regular ([`MIN_SPEED_RATIO`]) within the splits.
#[must_use]
pub fn certify_offset_piece(bz: &[Point2], fz: &[Point2], d: f64, tol: f64) -> Option<f64> {
    if bz.len() != 4 || fz.len() != 4 || !d.is_finite() || d == 0.0 || tol.is_nan() {
        return None;
    }
    piece_bound(bz, fz, d, tol, 0, MAX_BOUND_SPLITS)
}

/// The exact offset point and its derivative at the start (`end = false`) or end of the
/// profile piece `bz` on `[a, b]`.
fn offset_jet(bz: &[Point2], a: f64, b: f64, end: bool, d: f64) -> Option<(Point2, Point2)> {
    let h = b - a;
    let b1 = hodograph(bz);
    let b2 = hodograph(&b1);
    let pick = |c: &[Point2]| {
        if end {
            c.last().copied()
        } else {
            c.first().copied()
        }
    };
    let p = pick(bz)?;
    let v = pick(&b1)?; // in the piece's own parameter: / h for t
    let w = pick(&b2)?;
    let (v, w) = (
        Point2::new(v.x / h, v.y / h),
        Point2::new(w.x / (h * h), w.y / (h * h)),
    );
    let s = v.x * v.x + v.y * v.y;
    if s <= 0.0 || !s.is_finite() {
        return None;
    }
    let len = s.sqrt();
    let n = Point2::new(v.y / len, -v.x / len);
    let c = v.x * w.y - v.y * w.x;
    let k = 1.0 + d * c / (s * len);
    // the offset folds (or nearly) here: no fit
    if k < MIN_SPEED_RATIO || k.is_nan() {
        return None;
    }
    Some((
        Point2::new(p.x + d * n.x, p.y + d * n.y),
        Point2::new(v.x * k, v.y * k),
    ))
}

/// The Hermite piece through the offset's jets at the ends of `[a, b]` (the profile piece
/// `bz` there, in its own `[0, 1]`).
fn hermite(bz: &[Point2], a: f64, b: f64, d: f64) -> Option<[Point2; 4]> {
    let (p0, v0) = offset_jet(bz, a, b, false, d)?;
    let (p1, v1) = offset_jet(bz, a, b, true, d)?;
    let h = (b - a) / 3.0;
    Some([
        p0,
        Point2::new(p0.x + h * v0.x, p0.y + h * v0.y),
        Point2::new(p1.x - h * v1.x, p1.y - h * v1.y),
        p1,
    ])
}

/// The offset by `d` of the profile given as its Bezier pieces (consecutive, each on its own
/// span, the profile's knots at their joins), fitted within `tol` of the exact offset at the
/// same parameter: one clamped cubic B-spline. The Hermite pieces through the offset's jets
/// (a double knot at each breakpoint) are refitted on as few of their knots as hold it, each
/// knot of the profile held twice, and kept when the refit is proved within `tol` of the exact
/// offset itself. `None` where it cannot be proved (the offset folds, a piece's speed vanishes) or needs more than
/// [`MAX_OFFSET_SPANS`] spans.
#[must_use]
pub fn fit_planar_offset(pieces: &[ProfilePiece], d: f64, tol: f64) -> Option<OffsetFit> {
    if pieces.is_empty() || tol <= 0.0 || tol.is_nan() || !d.is_finite() || d == 0.0 {
        return None;
    }
    let dense = hermite_offset(pieces, d, DENSE_SHARE * tol)?;
    Some(coarsened(pieces, d, tol, &dense).unwrap_or(dense))
}

/// The share of the tolerance the Hermite pieces take; the coarser refit gets the rest
/// (its bound is proved against the exact offset again, whole).
const DENSE_SHARE: f64 = 0.4;

/// [`fit_planar_offset`]'s first step: one cubic Hermite piece per span through the offset's
/// jets, a span halved where its piece is not proved within `tol`, joined with a double knot.
fn hermite_offset(pieces: &[ProfilePiece], d: f64, tol: f64) -> Option<OffsetFit> {
    // each fitted piece: (a, b, its Bezier); a piece over tol is halved
    let mut out: Vec<(f64, f64, [Point2; 4])> = Vec::new();
    for pc in pieces {
        if pc.b <= pc.a || pc.a.is_nan() || pc.b.is_nan() {
            return None;
        }
        // a stack of sub-spans of this piece, in its own [0, 1]
        let mut todo: Vec<(f64, f64)> = vec![(0.0, 1.0)];
        let mut done: Vec<(f64, f64, [Point2; 4], f64)> = Vec::new();
        while let Some((u0, u1)) = todo.pop() {
            if out.len() + done.len() + todo.len() > MAX_OFFSET_SPANS {
                return None;
            }
            let bz = restrict(&pc.cps, u0, u1);
            let a = pc.a + u0 * (pc.b - pc.a);
            let b = pc.a + u1 * (pc.b - pc.a);
            let fz = hermite(&bz, a, b, d)?;
            match piece_bound(&bz, &fz, d, tol, 0, SEARCH_SPLITS) {
                Some(e) if e <= tol => done.push((a, b, fz, e)),
                _ => {
                    let m = 0.5 * (u0 + u1);
                    if m <= u0 || m >= u1 || m.is_nan() {
                        return None;
                    }
                    // (pushed so the left half pops first)
                    todo.push((m, u1));
                    todo.push((u0, m));
                }
            }
        }
        for (a, b, fz, _) in done {
            out.push((a, b, fz));
        }
    }
    out.sort_by(|x, y| x.0.total_cmp(&y.0));
    // the B-spline: a double knot at each inner breakpoint (the joint point dropped: the
    // pieces meet with one derivative there, both Hermite pieces taking O' at the joint)
    let first = out.first()?;
    let t0 = first.0;
    let mut knots = vec![t0; 4];
    let mut points = vec![first.2[0]];
    let mut breaks = vec![t0];
    for (i, (_, b, fz)) in out.iter().enumerate() {
        points.push(fz[1]);
        points.push(fz[2]);
        if i + 1 == out.len() {
            points.push(fz[3]);
            knots.extend([*b; 4]);
        } else {
            knots.extend([*b; 2]);
        }
        breaks.push(*b);
    }
    let curve = PlanarSpline { knots, points };
    // the stored curve proved again, from its own control points (the dropped joints and
    // the knots as stored)
    let stored = bezier_pieces(&curve)?;
    let mut stored_bound = 0.0_f64;
    for (sp, pc) in stored.iter().zip(split_profile_at(pieces, &breaks)?.iter()) {
        let e = piece_bound(&pc.cps, &sp.cps, d, tol, 0, MAX_BOUND_SPLITS)?;
        stored_bound = stored_bound.max(e);
    }
    if stored_bound > tol {
        return None;
    }
    Some(OffsetFit {
        curve,
        breaks,
        bound: stored_bound,
    })
}

/// The dense fit refitted on fewer of its knots ([`fit_shared_knots`]: least squares, the ends
/// and their derivatives held, every knot of the profile held twice), kept only when it has
/// fewer control points and is proved within `tol` of the exact offset ([`piece_bound`] on
/// every span of the refit cut at the profile's knots).
fn coarsened(pieces: &[ProfilePiece], d: f64, tol: f64, dense: &OffsetFit) -> Option<OffsetFit> {
    // the refit's budget against the dense fit is what the dense fit leaves; where the proof
    // against the exact offset then fails (the certificate's slack), once more on a smaller one
    COARSE_SHARES
        .iter()
        .find_map(|&share| coarsened_at(pieces, d, tol, dense, share * (1.0 - DENSE_SHARE) * tol))
}

/// The shares of what the dense fit leaves that [`coarsened`] tries as the refit's budget.
const COARSE_SHARES: [f64; 2] = [1.0, 0.5];

/// [`coarsened`] with the refit's budget against the dense fit.
fn coarsened_at(
    pieces: &[ProfilePiece],
    d: f64,
    tol: f64,
    dense: &OffsetFit,
    budget: f64,
) -> Option<OffsetFit> {
    use crate::nurbs::crv_basic::Curve;
    use crate::nurbs::crv_fit::shared::{fit_shared_knots, HeldKnot};
    use crate::nurbs::math::{CPoint, NOW, NOZ};
    let pw: Vec<CPoint> = dense
        .curve
        .points
        .iter()
        .map(|p| CPoint::new(p.x, p.y, NOZ, NOW))
        .collect();
    let source = Curve::new(pw, 3, dense.curve.knots.clone()).ok()?;
    let profile_knots: Vec<f64> = pieces.iter().skip(1).map(|p| p.a).collect();
    let held: Vec<HeldKnot> = profile_knots
        .iter()
        .map(|&at| HeldKnot {
            at,
            multiplicity: 2,
        })
        .collect();
    let fit = fit_shared_knots(&[source], &[budget], &held, true).ok()?;
    let c = fit.curves.first()?;
    if c.cpts().len() >= dense.curve.points.len() {
        return None;
    }
    let curve = PlanarSpline {
        knots: c.knots().to_vec(),
        points: c.cpts().iter().map(|q| Point2::new(q.x, q.y)).collect(),
    };
    let mut breaks: Vec<f64> = curve.knots.clone();
    breaks.dedup();
    // every knot of the profile is one of the refit's
    if !profile_knots.iter().all(|u| breaks.contains(u)) {
        return None;
    }
    let stored = bezier_pieces(&curve)?;
    let cut = split_profile_at(pieces, &breaks)?;
    if stored.len() != cut.len() {
        return None;
    }
    let mut bound = 0.0_f64;
    for (sp, pc) in stored.iter().zip(&cut) {
        bound = bound.max(piece_bound(&pc.cps, &sp.cps, d, tol, 0, MAX_BOUND_SPLITS)?);
        if bound > tol {
            return None;
        }
    }
    Some(OffsetFit {
        curve,
        breaks,
        bound,
    })
}

/// The blossom of the cubic Bezier `c` on `[a, b]` at `u`.
fn bezier_blossom(c: &[Point2; 4], a: f64, b: f64, u: [f64; 3]) -> Point2 {
    let mut cur: Vec<Point2> = c.to_vec();
    for uk in u {
        let s = (uk - a) / (b - a);
        cur = cur
            .iter()
            .zip(cur.iter().skip(1))
            .map(|(&p, &q)| Point2::new(p.x + s * (q.x - p.x), p.y + s * (q.y - p.y)))
            .collect();
    }
    cur.first().copied().unwrap_or(c[0])
}

/// The profile on the full cubic knot vector `knots` (clamped on the profile's domain, its
/// breakpoints among them, each of the profile's knots at least once): its control points the
/// blossoms of its polynomial pieces at three consecutive knots (exact, up to rounding: the
/// profile lies in the spline space of `knots`). `None` for knots that do not hold it.
#[must_use]
pub fn profile_on_knots(pieces: &[ProfilePiece], knots: &[f64]) -> Option<PlanarSpline> {
    let n = knots.len().checked_sub(4)?;
    let mut points = Vec::with_capacity(n);
    for i in 0..n {
        let u = [*knots.get(i + 1)?, *knots.get(i + 2)?, *knots.get(i + 3)?];
        // a span [K_l, K_l+1] of some length with i <= l <= i + 3: the piece of the profile there
        let (a, b) = (i..=i + 3)
            .filter_map(|l| Some((*knots.get(l)?, *knots.get(l + 1)?)))
            .find(|(a, b)| b > a)?;
        let mid = 0.5 * (a + b);
        let pc = pieces.iter().find(|p| p.a <= mid && mid <= p.b)?;
        points.push(bezier_blossom(&pc.cps, pc.a, pc.b, u));
    }
    Some(PlanarSpline {
        knots: knots.to_vec(),
        points,
    })
}

/// The profile's pieces cut at `breaks` (each break inside or at the end of a piece).
///
/// `None` where a break is outside the pieces.
#[must_use]
pub fn split_profile_at(pieces: &[ProfilePiece], breaks: &[f64]) -> Option<Vec<ProfilePiece>> {
    let mut out = Vec::new();
    for (a, b) in breaks.iter().zip(breaks.iter().skip(1)) {
        let mid = 0.5 * (a + b);
        let pc = pieces.iter().find(|p| p.a <= mid && mid <= p.b)?;
        let h = pc.b - pc.a;
        let u0 = ((a - pc.a) / h).clamp(0.0, 1.0);
        let u1 = ((b - pc.a) / h).clamp(0.0, 1.0);
        let c = restrict(&pc.cps, u0, u1);
        let cps: [Point2; 4] = [*c.first()?, *c.get(1)?, *c.get(2)?, *c.get(3)?];
        out.push(ProfilePiece { a: *a, b: *b, cps });
    }
    Some(out)
}

/// The blossom of a cubic B-spline (`knots` full, `points`) on the span starting at knot
/// index `l` (`knots[l] <= x < knots[l + 1]`) at the arguments `u`.
fn blossom(knots: &[f64], points: &[Point2], l: usize, u: [f64; 3]) -> Option<Point2> {
    let p = 3;
    let mut d: Vec<Point2> = (0..=p)
        .map(|j| points.get(l + j - p).copied())
        .collect::<Option<_>>()?;
    for (k, &uk) in (1..=p).zip(u.iter()) {
        // d_j (j = p down to k), knots t_{l - p + j} .. t_{l + j - k + 1}
        for j in (k..=p).rev() {
            let ti = *knots.get(l + j - p)?;
            let tk = *knots.get(l + j + 1 - k)?;
            let den = tk - ti;
            let alpha = if den == 0.0 { 0.0 } else { (uk - ti) / den };
            let a = *d.get(j - 1)?;
            let b = *d.get(j)?;
            *d.get_mut(j)? = Point2::new(a.x + alpha * (b.x - a.x), a.y + alpha * (b.y - a.y));
        }
    }
    d.get(p).copied()
}

/// A cubic B-spline (any knot vector of degree 3, clamped or not) as its Bezier pieces over
/// its domain `[knots[3], knots[n]]`.
///
/// `None` for a knot vector that does not fit the points.
#[must_use]
pub fn bezier_pieces(c: &PlanarSpline) -> Option<Vec<ProfilePiece>> {
    let p = 3;
    let n = c.points.len();
    if n < p + 1 || c.knots.len() != n + p + 1 {
        return None;
    }
    let mut out = Vec::new();
    for l in p..n {
        let a = *c.knots.get(l)?;
        let b = *c.knots.get(l + 1)?;
        if b <= a {
            continue;
        }
        let cps = [
            blossom(&c.knots, &c.points, l, [a, a, a])?,
            blossom(&c.knots, &c.points, l, [a, a, b])?,
            blossom(&c.knots, &c.points, l, [a, b, b])?,
            blossom(&c.knots, &c.points, l, [b, b, b])?,
        ];
        out.push(ProfilePiece { a, b, cps });
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn circle_quarter_pieces(r: f64) -> Vec<ProfilePiece> {
        // a polynomial curve that is not a circle: a cubic Bezier
        let _ = r;
        vec![ProfilePiece {
            a: 0.0,
            b: 1.0,
            cps: [
                Point2::new(0.0, 0.0),
                Point2::new(10.0, 0.0),
                Point2::new(20.0, 10.0),
                Point2::new(30.0, 10.0),
            ],
        }]
    }

    fn eval(c: &[Point2], t: f64) -> Point2 {
        let (l, _) = split_points(c, t);
        *l.last().expect("point")
    }

    #[test]
    fn a_bezier_offset_is_one_compact_spline_within_its_bound() {
        let pieces = circle_quarter_pieces(0.0);
        for d in [2.0, -2.0] {
            let fit = fit_planar_offset(&pieces, d, 1.0e-6).expect("fit");
            assert!(fit.bound <= 1.0e-6);
            // sampled against the exact offset at the same parameter (a lower bound of the
            // true error, which the certificate must not undercut)
            let stored = bezier_pieces(&fit.curve).expect("pieces");
            let pc = pieces.first().expect("piece");
            let mut worst = 0.0_f64;
            for sp in &stored {
                for i in 0..=20 {
                    let u = f64::from(i) / 20.0;
                    let t = sp.a + u * (sp.b - sp.a);
                    let f = eval(&sp.cps, u);
                    let tt = (t - pc.a) / (pc.b - pc.a);
                    let b = eval(&pc.cps, tt);
                    let v = eval(&hodograph(&pc.cps), tt);
                    let len = (v.x * v.x + v.y * v.y).sqrt();
                    let o = Point2::new(b.x + d * v.y / len, b.y - d * v.x / len);
                    worst =
                        worst.max(((f.x - o.x) * (f.x - o.x) + (f.y - o.y) * (f.y - o.y)).sqrt());
                }
            }
            assert!(
                worst <= fit.bound,
                "sampled {worst} over the bound {}",
                fit.bound
            );
        }
    }

    #[test]
    fn an_offset_past_a_radius_of_curvature_is_refused() {
        // the Bezier's tightest bend has a radius of a few mm: 50 mm into it folds
        let pieces = circle_quarter_pieces(0.0);
        assert!(fit_planar_offset(&pieces, 50.0, 1.0e-6).is_none());
        assert!(fit_planar_offset(&pieces, -50.0, 1.0e-6).is_none());
    }

    #[test]
    fn the_profile_on_the_fits_knots_is_the_profile() {
        let pieces = circle_quarter_pieces(0.0);
        let fit = fit_planar_offset(&pieces, 2.0, 1.0e-6).expect("fit");
        let on = profile_on_knots(&pieces, &fit.curve.knots).expect("profile");
        assert_eq!(on.knots, fit.curve.knots);
        assert_eq!(on.points.len(), fit.curve.points.len());
        let pc = pieces.first().expect("piece");
        for sp in bezier_pieces(&on).expect("pieces") {
            for i in 0..=8 {
                let u = f64::from(i) / 8.0;
                let t = sp.a + u * (sp.b - sp.a);
                let a = eval(&sp.cps, u);
                let b = eval(&pc.cps, t);
                assert!(((a.x - b.x) * (a.x - b.x) + (a.y - b.y) * (a.y - b.y)).sqrt() < 1.0e-12);
            }
        }
    }
}
