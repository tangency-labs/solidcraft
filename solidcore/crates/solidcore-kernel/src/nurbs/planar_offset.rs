//! The offset of a planar polynomial B-spline curve as one compact quintic B-spline, with a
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
//! | [`nearest_on_pieces`]   | none     |
//!
//! Deviations: none (no upstream counterpart). The bound's subdivision recursion is capped at
//! `MAX_BOUND_SPLITS` (6) levels, the spans at [`MAX_OFFSET_SPANS`].
//!
//! The offset of `B(t)` by `d` is `O(t) = B(t) + d n(t)`, `n` the unit normal to the right
//! of `B'` in the plane. It is not a polynomial curve, so it is fitted: one quintic Hermite
//! piece per span through `O`, `O'` and `O''` at the span's ends, a span halved only where
//! its piece is not proved within the tolerance (its error falls with the sixth power of the
//! span, a cubic's with the fourth: about three times fewer spans at part tolerances). The
//! pieces join with one derivative (a knot four times), so the fit is one clamped quintic
//! B-spline; it is then refitted on fewer knots ([`fit_planar_offset`]). Its breakpoints
//! include every knot of `B` (where `O` is only once differentiable for a cubic `B`: `O''`
//! takes `B'''`), and nothing else is forced.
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

/// The least `|O'| / |B'|` an offset is certified with ([`certify_offset_piece`]): a round that
/// ends just short of a fold is fitted down to it ([`fit_planar_offset_down_to`]).
pub const LEAST_PROVED_SPEED: f64 = 1.0e-3;

/// The most spans a fit may have before it gives up (`None`).
pub const MAX_OFFSET_SPANS: usize = 1024;

/// How many times a span's bound is split at most (the proof of a finished fit).
const MAX_BOUND_SPLITS: u32 = 6;

/// How many times a candidate Hermite span's bound is split before the span itself is halved
/// (halving the span is the cheaper way down while its true error is over).
const SEARCH_SPLITS: u32 = 2;

/// The relative rounding allowance on every bound formed from coefficients.
const ROUNDING: f64 = 1.0e-12;

/// The degree of a fitted offset.
pub const FIT_DEGREE: usize = 5;

/// A polynomial B-spline in the plane: `knots` the full knot vector.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanarSpline {
    /// The degree.
    pub degree: usize,
    /// The full knot vector.
    pub knots: Vec<f64>,
    /// The control points.
    pub points: Vec<Point2>,
}

/// A fitted offset: the curve, and the bound proved on its distance from the exact offset
/// at the same parameter.
#[derive(Debug, Clone, PartialEq)]
pub struct OffsetFit {
    /// The offset, a clamped B-spline of [`FIT_DEGREE`].
    pub curve: PlanarSpline,
    /// The breakpoints (the curve's distinct knots), the ends included.
    pub breaks: Vec<f64>,
    /// Proved: `|F(t) - O(t)| <= bound` for every t of the domain.
    pub bound: f64,
}

/// One Bezier piece of a planar B-spline on `[a, b]` (of the profile, or of a fit).
#[derive(Debug, Clone, PartialEq)]
pub struct ProfilePiece {
    /// The span's start.
    pub a: f64,
    /// The span's end.
    pub b: f64,
    /// Its Bezier control points (degree + 1 of them).
    pub cps: Vec<Point2>,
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
        let mut next = Vec::new();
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
    let mut left = Vec::new();
    let mut right = Vec::new();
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

/// A Bezier (points) raised to `degree` (exact: the same polynomial); as it is when it is
/// already of that degree or higher.
#[must_use]
pub fn elevate_points(c: &[Point2], degree: usize) -> Vec<Point2> {
    let mut cur = c.to_vec();
    while !cur.is_empty() && cur.len() < degree + 1 {
        let n = cur.len(); // the new degree
        let mut next = Vec::new();
        for i in 0..=n {
            #[allow(clippy::cast_precision_loss)]
            let w = i as f64 / n as f64;
            let a = if i == 0 {
                None
            } else {
                cur.get(i - 1).copied()
            };
            let b = cur.get(i).copied();
            next.push(match (a, b) {
                (Some(a), Some(b)) => {
                    Point2::new(w * a.x + (1.0 - w) * b.x, w * a.y + (1.0 - w) * b.y)
                }
                (Some(a), None) => a,
                (None, Some(b)) => b,
                (None, None) => Point2::new(f64::NAN, f64::NAN),
            });
        }
        cur = next;
    }
    cur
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
/// offset's side or the offset not regular (its speed under `least` of the profile's) within the splits.
fn piece_bound(
    bz: &[Point2],
    fz: &[Point2],
    d: f64,
    least: f64,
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
        let l = piece_bound(&bl, &fl, d, least, tol, depth + 1, max_depth)?;
        let r = piece_bound(&br, &fr, d, least, tol, depth + 1, max_depth)?;
        Some(l.max(r))
    };
    // (the two on one degree: the profile's piece raised to the fit's, or the other way)
    let degree = bz.len().max(fz.len()).saturating_sub(1);
    let (bz_e, fz_e) = (elevate_points(bz, degree), elevate_points(fz, degree));
    let (bz, fz) = (bz_e.as_slice(), fz_e.as_slice());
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
    // the offset regular: 1 + d c / |B'|^3 >= least, c = B' x B''. Where d c >= 0
    // it is at least 1; elsewhere (1 - m)^2 s^3 - d^2 c^2 > 0 proves it
    let c = cross_poly(&b1, &b2);
    let dc = scale(&c, d);
    let regular = coeff_min(&dc) >= 0.0 || {
        let s3 = product(&product(&s, &s), &s);
        let c2 = product(&c, &c);
        let m = (1.0 - least) * (1.0 - least);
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

/// The proved bound of `|F - O|` (module notes) for the profile's Bezier piece `bz` and a
/// Bezier `fz` on the same span (their own `[0, 1]`), offset `d`: split while
/// over `tol`, as a fit's pieces are proved. `None` where `F` is not proved on the offset's
/// side or the offset regular ([`LEAST_PROVED_SPEED`]) within the splits.
#[must_use]
pub fn certify_offset_piece(bz: &[Point2], fz: &[Point2], d: f64, tol: f64) -> Option<f64> {
    if bz.len() < 2 || fz.len() < 2 || !d.is_finite() || d == 0.0 || tol.is_nan() {
        return None;
    }
    piece_bound(bz, fz, d, LEAST_PROVED_SPEED, tol, 0, MAX_BOUND_SPLITS)
}

/// The exact offset's point and its first two derivatives (in t) at the start (`end = false`)
/// or end of the profile piece `bz` on `[a, b]`: `O' = B' k`, `k = 1 + d kappa`, and
/// `O'' = B'' k + B' d kappa'`, with `kappa = c / |B'|^3`, `c = B' x B''`,
/// `kappa' = (B' x B''') / |B'|^3 - 3 c (B' . B'') / |B'|^5`.
fn offset_jet(bz: &[Point2], a: f64, b: f64, end: bool, d: f64, least: f64) -> Option<[Point2; 3]> {
    let h = b - a;
    let b1 = hodograph(bz);
    let b2 = hodograph(&b1);
    let b3 = hodograph(&b2);
    let pick = |c: &[Point2]| {
        if end {
            c.last().copied()
        } else {
            c.first().copied()
        }
    };
    let p = pick(bz)?;
    // in the piece's own parameter, / h per derivative for t (a line or a parabola has no
    // third derivative: zero)
    let v = pick(&b1)?;
    let w = pick(&b2)?;
    let z = pick(&b3).unwrap_or(Point2::new(0.0, 0.0));
    let (v, w, z) = (
        Point2::new(v.x / h, v.y / h),
        Point2::new(w.x / (h * h), w.y / (h * h)),
        Point2::new(z.x / (h * h * h), z.y / (h * h * h)),
    );
    let s = v.x * v.x + v.y * v.y;
    if s <= 0.0 || !s.is_finite() {
        return None;
    }
    let len = s.sqrt();
    let n = Point2::new(v.y / len, -v.x / len);
    let c = v.x * w.y - v.y * w.x;
    let kappa = c / (s * len);
    let k = 1.0 + d * kappa;
    // the offset folds (or nearly) here: no fit
    if k < least || k.is_nan() {
        return None;
    }
    let c1 = v.x * z.y - v.y * z.x;
    let vw = v.x * w.x + v.y * w.y;
    let kappa1 = c1 / (s * len) - 3.0 * c * vw / (s * s * len);
    Some([
        Point2::new(p.x + d * n.x, p.y + d * n.y),
        Point2::new(v.x * k, v.y * k),
        Point2::new(w.x * k + v.x * d * kappa1, w.y * k + v.y * d * kappa1),
    ])
}

/// The quintic Hermite piece through the offset's jets at the ends of `[a, b]` (the profile
/// piece `bz` there, in its own `[0, 1]`): `P1 = P0 + h/5 O'`, `P2 = P0 + 2h/5 O' + h^2/20 O''`,
/// mirrored at the end.
fn hermite(bz: &[Point2], a: f64, b: f64, d: f64, least: f64) -> Option<Vec<Point2>> {
    let [p0, v0, a0] = offset_jet(bz, a, b, false, d, least)?;
    let [p1, v1, a1] = offset_jet(bz, a, b, true, d, least)?;
    let h = b - a;
    let (f, g) = (h / 5.0, h * h / 20.0);
    Some(vec![
        p0,
        Point2::new(p0.x + f * v0.x, p0.y + f * v0.y),
        Point2::new(
            p0.x + 2.0 * f * v0.x + g * a0.x,
            p0.y + 2.0 * f * v0.y + g * a0.y,
        ),
        Point2::new(
            p1.x - 2.0 * f * v1.x + g * a1.x,
            p1.y - 2.0 * f * v1.y + g * a1.y,
        ),
        Point2::new(p1.x - f * v1.x, p1.y - f * v1.y),
        p1,
    ])
}

/// The offset by `d` of the profile given as its Bezier pieces (consecutive, each on its own
/// span, the profile's knots at their joins), fitted within `tol` of the exact offset at the
/// same parameter: one clamped B-spline of [`FIT_DEGREE`]. The Hermite pieces through the
/// offset's jets (a knot four times at each breakpoint) are refitted on as few of their knots
/// as hold it, each knot of the profile held four times (the offset is once differentiable
/// there), and kept when the refit is proved within `tol` of the exact
/// offset itself. `None` where it cannot be proved (the offset folds, a piece's speed vanishes) or needs more than
/// [`MAX_OFFSET_SPANS`] spans.
#[must_use]
pub fn fit_planar_offset(pieces: &[ProfilePiece], d: f64, tol: f64) -> Option<OffsetFit> {
    fit_planar_offset_down_to(pieces, d, MIN_SPEED_RATIO, tol)
}

/// [`fit_planar_offset`], the offset allowed to slow to `least` of the profile's speed (above
/// zero) in place of [`MIN_SPEED_RATIO`]: for an offset that ends just short of a fold.
#[must_use]
pub fn fit_planar_offset_down_to(
    pieces: &[ProfilePiece],
    d: f64,
    least: f64,
    tol: f64,
) -> Option<OffsetFit> {
    if least <= 0.0 || least.is_nan() {
        return None;
    }
    if pieces.is_empty() || tol <= 0.0 || tol.is_nan() || !d.is_finite() || d == 0.0 {
        return None;
    }
    let dense = hermite_offset(pieces, d, least, DENSE_SHARE * tol)?;
    Some(coarsened(pieces, d, least, tol, &dense).unwrap_or(dense))
}

/// The share of the tolerance the Hermite pieces take; the coarser refit gets the rest
/// (its bound is proved against the exact offset again, whole).
const DENSE_SHARE: f64 = 0.4;

/// [`fit_planar_offset`]'s first step: one quintic Hermite piece per span through the offset's
/// jets, a span halved where its piece is not proved within `tol`, joined with one derivative.
fn hermite_offset(pieces: &[ProfilePiece], d: f64, least: f64, tol: f64) -> Option<OffsetFit> {
    // each fitted piece: (a, b, its Bezier); a piece over tol is halved
    let mut out: Vec<(f64, f64, Vec<Point2>)> = Vec::new();
    for pc in pieces {
        if pc.b <= pc.a || pc.a.is_nan() || pc.b.is_nan() {
            return None;
        }
        // a stack of sub-spans of this piece, in its own [0, 1]
        let mut todo: Vec<(f64, f64)> = vec![(0.0, 1.0)];
        let mut done: Vec<(f64, f64, Vec<Point2>, f64)> = Vec::new();
        while let Some((u0, u1)) = todo.pop() {
            if out.len() + done.len() + todo.len() > MAX_OFFSET_SPANS {
                return None;
            }
            let bz = restrict(&pc.cps, u0, u1);
            let a = pc.a + u0 * (pc.b - pc.a);
            let b = pc.a + u1 * (pc.b - pc.a);
            let fz = hermite(&bz, a, b, d, least)?;
            match piece_bound(&bz, &fz, d, least, tol, 0, SEARCH_SPLITS) {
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
    // the B-spline: each inner breakpoint a knot FIT_DEGREE - 1 times (the joint point
    // dropped: the pieces meet with one derivative there, both Hermite pieces taking O' at
    // the joint)
    let first = out.first()?;
    let t0 = first.0;
    let mut knots = vec![t0; FIT_DEGREE + 1];
    let mut points = vec![*first.2.first()?];
    let mut breaks = vec![t0];
    for (i, (_, b, fz)) in out.iter().enumerate() {
        points.extend(fz.iter().skip(1).take(FIT_DEGREE - 1));
        if i + 1 == out.len() {
            points.push(*fz.last()?);
            knots.extend(core::iter::repeat_n(*b, FIT_DEGREE + 1));
        } else {
            knots.extend(core::iter::repeat_n(*b, FIT_DEGREE - 1));
        }
        breaks.push(*b);
    }
    let curve = PlanarSpline {
        degree: FIT_DEGREE,
        knots,
        points,
    };
    // the stored curve proved again, from its own control points (the dropped joints and
    // the knots as stored)
    let stored = bezier_pieces(&curve)?;
    let mut stored_bound = 0.0_f64;
    for (sp, pc) in stored.iter().zip(split_profile_at(pieces, &breaks)?.iter()) {
        let e = piece_bound(&pc.cps, &sp.cps, d, least, tol, 0, MAX_BOUND_SPLITS)?;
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
/// and their derivatives held, every knot of the profile held four times), kept only when it has
/// fewer control points and is proved within `tol` of the exact offset ([`piece_bound`] on
/// every span of the refit cut at the profile's knots).
fn coarsened(
    pieces: &[ProfilePiece],
    d: f64,
    least: f64,
    tol: f64,
    dense: &OffsetFit,
) -> Option<OffsetFit> {
    // the refit's budget against the dense fit is what the dense fit leaves; where the proof
    // against the exact offset then fails (the certificate's slack), once more on a smaller one
    COARSE_SHARES.iter().find_map(|&share| {
        coarsened_at(
            pieces,
            d,
            least,
            tol,
            dense,
            share * (1.0 - DENSE_SHARE) * tol,
        )
    })
}

/// The shares of what the dense fit leaves that [`coarsened`] tries as the refit's budget.
const COARSE_SHARES: [f64; 2] = [1.0, 0.5];

/// [`coarsened`] with the refit's budget against the dense fit.
fn coarsened_at(
    pieces: &[ProfilePiece],
    d: f64,
    least: f64,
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
    let source = Curve::new(pw, dense.curve.degree, dense.curve.knots.clone()).ok()?;
    let profile_knots: Vec<f64> = pieces.iter().skip(1).map(|p| p.a).collect();
    let held: Vec<HeldKnot> = profile_knots
        .iter()
        .map(|&at| HeldKnot {
            at,
            // (the offset is once differentiable there: O'' takes the profile's B''')
            multiplicity: dense.curve.degree.saturating_sub(1).max(1),
        })
        .collect();
    let fit = fit_shared_knots(&[source], &[budget], &held, true).ok()?;
    let c = fit.curves.first()?;
    if c.cpts().len() >= dense.curve.points.len() {
        return None;
    }
    let curve = PlanarSpline {
        degree: dense.curve.degree,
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
        bound = bound.max(piece_bound(
            &pc.cps,
            &sp.cps,
            d,
            least,
            tol,
            0,
            MAX_BOUND_SPLITS,
        )?);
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

/// The parameter of the point of the pieces nearest to `x`, and its distance: Newton on
/// `(B(u) - x) . B'(u) = 0` from a few starts on each piece, kept on the piece. `None` for no
/// piece or no finite answer.
#[must_use]
pub fn nearest_on_pieces(pieces: &[ProfilePiece], x: Point2) -> Option<(f64, f64)> {
    let eval = |c: &[Point2], u: f64| split_points(c, u).0.last().copied();
    let mut best: Option<(f64, f64)> = None;
    for pc in pieces {
        let b1 = hodograph(&pc.cps);
        let b2 = hodograph(&b1);
        for k in 0..=NEAREST_STARTS {
            #[allow(clippy::cast_precision_loss)]
            let mut u = k as f64 / NEAREST_STARTS as f64;
            for _ in 0..NEAREST_STEPS {
                let (Some(q), Some(v)) = (eval(&pc.cps, u), eval(&b1, u)) else {
                    break;
                };
                let w = eval(&b2, u).unwrap_or(Point2::new(0.0, 0.0));
                let (dx, dy) = (q.x - x.x, q.y - x.y);
                let f = dx * v.x + dy * v.y;
                let df = v.x * v.x + v.y * v.y + dx * w.x + dy * w.y;
                if df.abs().partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
                    break;
                }
                let next = (u - f / df).clamp(0.0, 1.0);
                let done = next == u;
                u = next;
                if done {
                    break;
                }
            }
            let Some(q) = eval(&pc.cps, u) else {
                continue;
            };
            let dist = ((q.x - x.x) * (q.x - x.x) + (q.y - x.y) * (q.y - x.y)).sqrt();
            let t = pc.a + u * (pc.b - pc.a);
            if dist.is_finite() && best.is_none_or(|(_, d)| dist < d) {
                best = Some((t, dist));
            }
        }
    }
    best
}

/// Starts per piece of [`nearest_on_pieces`] (one more than this), and its Newton steps at most.
const NEAREST_STARTS: usize = 8;
const NEAREST_STEPS: usize = 40;

/// The blossom of the Bezier `c` on `[a, b]` at `u` (as many arguments as its degree).
fn bezier_blossom(c: &[Point2], a: f64, b: f64, u: &[f64]) -> Option<Point2> {
    let mut cur: Vec<Point2> = c.to_vec();
    for &uk in u {
        let s = (uk - a) / (b - a);
        cur = cur
            .iter()
            .zip(cur.iter().skip(1))
            .map(|(&p, &q)| Point2::new(p.x + s * (q.x - p.x), p.y + s * (q.y - p.y)))
            .collect();
    }
    cur.first().copied()
}

/// The profile on the full knot vector `knots` of `degree` (clamped on the profile's domain,
/// its breakpoints among them, each of the profile's knots as often as its smoothness needs):
/// its control points the blossoms of its polynomial pieces, raised to `degree`, at `degree`
/// consecutive knots (exact, up to rounding: the profile lies in the spline space of
/// `knots`). `None` for knots that do not hold it.
#[must_use]
pub fn profile_on_knots(
    pieces: &[ProfilePiece],
    degree: usize,
    knots: &[f64],
) -> Option<PlanarSpline> {
    let n = knots.len().checked_sub(degree + 1)?;
    let mut points = Vec::new();
    for i in 0..n {
        let u = knots.get(i + 1..=i + degree)?;
        // a span [K_l, K_l+1] of some length with i <= l <= i + degree: the profile's piece there
        let (a, b) = (i..=i + degree)
            .filter_map(|l| Some((*knots.get(l)?, *knots.get(l + 1)?)))
            .find(|(a, b)| b > a)?;
        let mid = 0.5 * (a + b);
        let pc = pieces.iter().find(|p| p.a <= mid && mid <= p.b)?;
        points.push(bezier_blossom(
            &elevate_points(&pc.cps, degree),
            pc.a,
            pc.b,
            u,
        )?);
    }
    Some(PlanarSpline {
        degree,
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
        let cps = restrict(&pc.cps, u0, u1);
        out.push(ProfilePiece { a: *a, b: *b, cps });
    }
    Some(out)
}

/// The blossom of a B-spline of degree `p` (`knots` full, `points`) on the span starting at
/// knot index `l` (`knots[l] <= x < knots[l + 1]`) at the `p` arguments `u`.
pub(crate) fn blossom(
    knots: &[f64],
    points: &[Point2],
    p: usize,
    l: usize,
    u: &[f64],
) -> Option<Point2> {
    let mut d: Vec<Point2> = (0..=p)
        .map(|j| points.get((l + j).checked_sub(p)?).copied())
        .collect::<Option<_>>()?;
    for (k, &uk) in (1..=p).zip(u.iter()) {
        // d_j (j = p down to k), knots t_{l - p + j} .. t_{l + j - k + 1}
        for j in (k..=p).rev() {
            let ti = *knots.get((l + j).checked_sub(p)?)?;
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

/// A B-spline (any knot vector of its degree, clamped or not) as its Bezier pieces over its
/// domain `[knots[p], knots[n]]`.
///
/// `None` for a knot vector that does not fit the points.
#[must_use]
pub fn bezier_pieces(c: &PlanarSpline) -> Option<Vec<ProfilePiece>> {
    let p = c.degree;
    let n = c.points.len();
    if p == 0 || n < p + 1 || c.knots.len() != n + p + 1 {
        return None;
    }
    let mut out = Vec::new();
    for l in p..n {
        let a = *c.knots.get(l)?;
        let b = *c.knots.get(l + 1)?;
        if b <= a {
            continue;
        }
        let cps = (0..=p)
            .map(|i| {
                let u: Vec<f64> = (0..p).map(|j| if j < p - i { a } else { b }).collect();
                blossom(&c.knots, &c.points, p, l, &u)
            })
            .collect::<Option<Vec<_>>>()?;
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
            cps: vec![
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
        let on = profile_on_knots(&pieces, fit.curve.degree, &fit.curve.knots).expect("profile");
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
