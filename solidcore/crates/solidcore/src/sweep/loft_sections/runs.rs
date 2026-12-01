//! A loft section's runs of one drawn curve, each joined into one B-spline, and every column of
//! runs brought to one parameter and one knot vector for the skin.
//!
//! Upstream: none (not in SMLib). Replaces SolidCraft's `joined` (`crates/kernel/src/
//! smlib_sweeps.rs`), the forced first-section knots of its `loft_section_curves`, and the knot
//! union of `unified` (`crates/kernel/src/loft_rails.rs`).
//!
//! | Rust              | Upstream |
//! |-------------------|----------|
//! | [`SectionCurve`]  | (none)   |
//! | [`RunSection`]    | (none)   |
//! | [`SectionRun`]    | (none)   |
//! | [`loft_runs`]     | (none)   |
//! | [`unify_curves`]  | (none)   |
//!
//! **Runs.** A loft's result depends on the curves as they were drawn, not on how a curve is
//! stored: the pieces of one sketch curve (the spans of a fit point spline, the knot spans of a
//! control point spline, the quarters of an ellipse) are one curve for the loft. The caller says
//! which neighbouring pieces of a section come from one drawn curve ([`RunSection::joins`]); a
//! section is cut into runs where they do not, and at corners (the tangent turns by more than the
//! kernel's angular zero, [`EFF_ZERO_RAD`]). Runs pair in order across the sections. Open
//! sections with fewer runs have their longest run cut in half until the counts match (the rule
//! the pieces had before, now on runs).
//!
//! **One curve per run.** A run's pieces are joined into one B-spline whose span widths keep the
//! speed through each joint: `h[k+1] = h[k] |C'[k+1](0)| / |C'[k](1)|`. That is chord length for a
//! fit point spline and the original knots for a control point spline. The curve is exact: its
//! Bézier spans are the pieces' own, joined first on knots of full multiplicity, and each joint
//! knot is then removed as often as the removal is certified to move the curve by no more than
//! rounding ([`REMOVAL`]), so a fit point spline's joints become simple knots again.
//!
//! **One parameter per column.** The runs of a column are brought to `[0, 1]` and onto one knot
//! vector. Where sections nearly agree (their joint knots fall within [`super::ONE_DERIVATIVE`]
//! of each other, or so close that the control points between them would be nearer than the
//! kernel holds points apart, [`MIN_CONTROL_GAP`]), the sections share one knot, at the mean of
//! theirs: each moves its knot there by giving its two spans new widths. That leaves every curve
//! exactly as it was (its spans are Béziers of their own between knots of full multiplicity) and
//! turns the joint from C1 into G1 by the knots' tiny difference, where two knots a breath apart
//! would put control points a breath apart. Sections whose ratios agree (one outline at several
//! sizes) are the case where all knots are shared.
//!
//! Deviations: none. Sizes are bounded by [`MAX_DEGREE`] and [`MAX_SPANS`].

use crate::error::{Result, SolidError};
use crate::math::{EFF_ZERO_RAD, Vec3};
use crate::nurbs::crv_basic::Curve as NCurve;
use crate::nurbs::math::{CPoint, NOW};

use super::{GAUSS_8, ONE_DERIVATIVE};

const OP: &str = "sweep::loft_sections::runs";

/// The highest degree a section curve may have.
pub const MAX_DEGREE: usize = 25;
/// The most Bézier spans the curves of one section may have in all.
pub const MAX_SPANS: usize = 100_000;
/// The kernel's least distance between two control points it holds apart (its check of a
/// surface's control net refuses closer ones): knots of two sections closer than would put their
/// control points this near share one knot.
pub const MIN_CONTROL_GAP: f64 = 1e-6;
/// How far, in units of the last place of the curve's largest coordinate, a joint knot's removal
/// may move the curve: rounding, as the compact fit spline's certificate allows
/// (`curve::fit_projection`).
pub const REMOVAL: f64 = 128.0;

/// An exact curve of a loft section: its degree, its clamped knots and its homogeneous control
/// points `[w x, w y, w z, w]` (`w` positive, 1 for a polynomial curve).
#[derive(Clone, Debug, PartialEq)]
pub struct SectionCurve {
    /// The degree (1 to [`MAX_DEGREE`]).
    pub degree: usize,
    /// The knots, clamped: `points.len() + degree + 1` of them.
    pub knots: Vec<f64>,
    /// The homogeneous control points.
    pub points: Vec<[f64; 4]>,
}

/// A loft section as its pieces, end to end, and which of them come from one drawn curve.
#[derive(Clone, Debug)]
pub struct RunSection {
    /// The pieces in the order the loft takes them.
    pub pieces: Vec<SectionCurve>,
    /// `joins[i]`: piece `i` comes from the same drawn curve as piece `i - 1` (for a closed
    /// section, piece 0 as the last). A missing entry is `false`; `joins[0]` of an open section is
    /// not read.
    pub joins: Vec<bool>,
}

/// A run of a section as the skin takes it.
#[derive(Clone, Debug, PartialEq)]
pub struct SectionRun {
    /// The run as one curve, on `[0, 1]`; in a column with a joined run, every section's on the
    /// same degree and knots.
    pub curve: SectionCurve,
    /// The section's pieces the run covers, in order.
    pub pieces: Vec<usize>,
    /// The piece the run is, unchanged, where it is one piece left as given (not cut in half and
    /// in a column of single pieces): the caller may keep its own form of that piece.
    pub given: Option<usize>,
}

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

fn failed(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

type H = [f64; 4];

fn lerp(a: H, b: H, t: f64) -> H {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
        a[3] + (b[3] - a[3]) * t,
    ]
}

fn scaled(a: H, s: f64) -> H {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

fn point(h: H) -> Vec3 {
    Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3])
}

fn finite3(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

/// A chain of Bézier spans of one degree, end to end, each over its width of the chain's
/// parameter: what a run is joined from.
#[derive(Clone, Debug)]
struct Chain {
    degree: usize,
    /// Each span's homogeneous control points (`degree + 1`), each starting with the last of the
    /// span before.
    spans: Vec<Vec<H>>,
    widths: Vec<f64>,
    pieces: Vec<usize>,
    given: Option<usize>,
    /// Joined from more than one piece (or a half of such a run).
    joined: bool,
}

/// Checks a section curve: degree, counts, clamped non-decreasing finite knots with a span,
/// finite points and positive finite weights.
fn check(c: &SectionCurve) -> Result<()> {
    let p = c.degree;
    let n = c.points.len();
    if !(1..=MAX_DEGREE).contains(&p) || n <= p || n > MAX_SPANS || c.knots.len() != n + p + 1 {
        return Err(invalid("a loft section curve's degree, points and knots do not agree"));
    }
    if c.knots.iter().any(|u| !u.is_finite()) || c.knots.windows(2).any(|w| w[1] < w[0]) {
        return Err(invalid("a loft section curve's knots are not finite and increasing"));
    }
    let (Some(&a), Some(&b)) = (c.knots.get(p), c.knots.get(n)) else {
        return Err(invalid("a loft section curve's knots do not span"));
    };
    let clamped = c.knots.iter().take(p + 1).all(|u| *u == a) && c.knots.iter().skip(n).all(|u| *u == b);
    if !(b > a) || !clamped {
        return Err(invalid("a loft section curve's knots are not clamped round a span"));
    }
    if c.points.iter().any(|h| !h.iter().all(|x| x.is_finite()) || !(h[3] > 0.0)) {
        return Err(invalid("a loft section curve's points are not finite or its weights not positive"));
    }
    Ok(())
}

/// The knots and points of `(knots, points)` of degree `p` with `u` inserted once (Boehm), for
/// `u` strictly inside the curve's range.
fn insert(p: usize, knots: &[f64], points: &[H], u: f64) -> Result<(Vec<f64>, Vec<H>)> {
    let bad = || failed("a knot cannot be inserted");
    // The span: the last k with knots[k] <= u, below the end's knots.
    let k = knots.iter().rposition(|x| *x <= u).ok_or_else(bad)?;
    if k < p || k + 1 >= knots.len() || k >= points.len() {
        return Err(bad());
    }
    let mut out: Vec<H> = Vec::new();
    for i in 0..=points.len() {
        let q = if i + p <= k {
            *points.get(i).ok_or_else(bad)?
        } else if i > k {
            *points.get(i - 1).ok_or_else(bad)?
        } else {
            let (Some(&ui), Some(&uip)) = (knots.get(i), knots.get(i + p)) else {
                return Err(bad());
            };
            let alpha = (u - ui) / (uip - ui);
            let (Some(&a), Some(&b)) = (points.get(i - 1), points.get(i)) else {
                return Err(bad());
            };
            if !alpha.is_finite() {
                return Err(bad());
            }
            lerp(a, b, alpha)
        };
        out.push(q);
    }
    let mut kn = knots.to_vec();
    kn.splice(k + 1..k + 1, [u]);
    Ok((kn, out))
}

/// The distinct interior knots of a clamped knot vector of degree `p` with their multiplicities.
fn interior(p: usize, knots: &[f64]) -> Vec<(f64, usize)> {
    let n = knots.len().saturating_sub(p + 1);
    let mut out: Vec<(f64, usize)> = Vec::new();
    for &u in knots.iter().take(n).skip(p + 1) {
        match out.last_mut() {
            Some(last) if last.0 == u => last.1 += 1,
            _ => out.push((u, 1)),
        }
    }
    out
}

/// A checked section curve's Bézier spans and their widths (its knot spans).
fn beziers(c: &SectionCurve) -> Result<(Vec<Vec<H>>, Vec<f64>)> {
    check(c)?;
    let p = c.degree;
    let (mut knots, mut points) = (c.knots.clone(), c.points.clone());
    for (u, m) in interior(p, &c.knots) {
        for _ in m..p {
            (knots, points) = insert(p, &knots, &points, u)?;
        }
    }
    let mut breaks: Vec<f64> = Vec::new();
    for &u in knots.iter().skip(p).take(knots.len().saturating_sub(2 * p)) {
        if breaks.last() != Some(&u) {
            breaks.push(u);
        }
    }
    let widths: Vec<f64> = breaks.windows(2).map(|w| w[1] - w[0]).collect();
    let spans: Vec<Vec<H>> = (0..widths.len())
        .map(|j| points.iter().skip(j * p).take(p + 1).copied().collect::<Vec<H>>())
        .collect();
    if spans.iter().any(|s| s.len() != p + 1) || spans.len() > MAX_SPANS {
        return Err(failed("a loft section curve's spans do not decompose"));
    }
    Ok((spans, widths))
}

/// A Bézier span's control points one degree higher, the same curve.
fn elevated(span: &[H]) -> Vec<H> {
    let p = span.len().saturating_sub(1);
    let at = |i: usize| span.get(i).copied().unwrap_or([0.0; 4]);
    (0..=p + 1)
        .map(|i| {
            let a = i as f64 / (p + 1) as f64;
            let before = if i == 0 { [0.0; 4] } else { scaled(at(i - 1), a) };
            let here = if i > p { [0.0; 4] } else { scaled(at(i), 1.0 - a) };
            [before[0] + here[0], before[1] + here[1], before[2] + here[2], before[3] + here[3]]
        })
        .collect()
}

/// A rational Bézier span's derivative (in space) at its start or end, on a span of width 1.
fn end_derivative(span: &[H], at_end: bool) -> Option<Vec3> {
    let p = span.len().checked_sub(1)?;
    let (a, b) = if at_end { (*span.get(p - 1)?, *span.get(p)?) } else { (*span.get(0)?, *span.get(1)?) };
    // d (w1 / w0) (P1 - P0) at the start, d (w[d-1] / w[d]) (P[d] - P[d-1]) at the end.
    let d = if at_end {
        (point(b) - point(a)) * (a[3] / b[3])
    } else {
        (point(b) - point(a)) * (b[3] / a[3])
    };
    let d = d * p as f64;
    finite3(d).then_some(d)
}

/// Whether two derivatives meet without a corner: both of some length, turning by no more than
/// the kernel's angular zero.
pub(crate) fn smooth(arrives: Vec3, leaves: Vec3) -> bool {
    let (la, ll) = (arrives.length(), leaves.length());
    if !(la > 0.0 && ll > 0.0) {
        return false;
    }
    let cos = arrives.dot(leaves) / (la * ll);
    let sin = arrives.cross(leaves).length() / (la * ll);
    cos > 0.0 && sin <= EFF_ZERO_RAD
}

/// Whether the section curve `next` carries on `prev` without a corner, `prev`'s end where
/// `next` starts.
pub fn carries_on(prev: &SectionCurve, next: &SectionCurve) -> bool {
    let (Ok((a, _)), Ok((b, _))) = (beziers(prev), beziers(next)) else {
        return false;
    };
    match (a.last().and_then(|s| end_derivative(s, true)), b.first().and_then(|s| end_derivative(s, false))) {
        (Some(x), Some(y)) => smooth(x, y),
        _ => false,
    }
}

/// The pieces `run` of `section` joined into one chain: each piece's spans at its own knot
/// widths, scaled so the speed through each joint is the same on both sides, and the next
/// piece's weights scaled (the same curve) to meet the weight the one before ends with.
fn chain(section: &RunSection, run: &[usize]) -> Result<Chain> {
    let mut parts: Vec<(Vec<Vec<H>>, Vec<f64>)> = Vec::new();
    for &i in run {
        parts.push(beziers(section.pieces.get(i).ok_or_else(|| invalid("a run's piece is missing"))?)?);
    }
    let degree = parts.iter().flat_map(|(s, _)| s.iter().map(|x| x.len().saturating_sub(1))).max().unwrap_or(1);
    let mut spans: Vec<Vec<H>> = Vec::new();
    let mut widths: Vec<f64> = Vec::new();
    for (k, (part, own)) in parts.into_iter().enumerate() {
        let mut part: Vec<Vec<H>> = part
            .into_iter()
            .map(|mut s| {
                while s.len() < degree + 1 {
                    s = elevated(&s);
                }
                s
            })
            .collect();
        let total: f64 = own.iter().sum();
        let mut scale = 1.0 / total;
        if k > 0 {
            let (Some(last), Some(&width)) = (spans.last().and_then(|s: &Vec<H>| s.last().copied()), widths.last()) else {
                return Err(failed("a run's joint"));
            };
            let prev = spans.last().and_then(|s| end_derivative(s, true)).map(|d| d * (1.0 / width));
            let first_width = own.first().copied().unwrap_or(1.0);
            let next = part.first().and_then(|s| end_derivative(s, false)).map(|d| d * (1.0 / first_width));
            // On widths `scale` times its own, the next piece leaves at `next / scale`: as the one
            // before arrives, `|prev|`.
            let speed = match (prev, next) {
                (Some(a), Some(b)) if a.length() > 0.0 && b.length() > 0.0 => b.length() / a.length(),
                _ => return Err(failed("a run's joint has no speed")),
            };
            scale = speed;
            let w = part.first().and_then(|s| s.first()).map_or(1.0, |h| h[3]);
            let ratio = last[3] / w;
            if !(ratio.is_finite() && ratio > 0.0) {
                return Err(failed("a run's joint weights"));
            }
            for s in &mut part {
                for h in s.iter_mut() {
                    *h = scaled(*h, ratio);
                }
                // The joint point once: the one the run ends with.
            }
            if let Some(h) = part.first_mut().and_then(|s| s.first_mut()) {
                *h = last;
            }
        }
        if !(scale.is_finite() && scale > 0.0) {
            return Err(failed("a run's widths"));
        }
        widths.extend(own.iter().map(|w| w * scale));
        spans.extend(part);
    }
    if spans.len() > MAX_SPANS || widths.iter().any(|w| !(w.is_finite() && *w > 0.0)) {
        return Err(failed("a run's spans"));
    }
    Ok(Chain { degree, spans, widths, pieces: run.to_vec(), given: None, joined: run.len() > 1 })
}

/// A chain's length (8-point Gauss-Legendre on each span).
fn length(c: &Chain) -> f64 {
    let mut total = 0.0;
    for s in &c.spans {
        for (x, wt) in GAUSS_8 {
            total += wt * 0.5 * speed(s, 0.5 * (x + 1.0));
        }
    }
    total
}

/// A Bézier span's speed at `t` (on its own width 1), from the legs of de Casteljau's
/// construction on the homogeneous points: the sub-span after `t` leaves its start with
/// `p (w1 / w0) (P1 - P0) / (1 - t)`, the one before arrives with `p (w[p-1] / w[p]) (P[p] -
/// P[p-1]) / t`.
fn speed(s: &[H], t: f64) -> f64 {
    let (left, right) = split(s, t);
    let p = s.len().saturating_sub(1) as f64;
    let Some(m) = right.first().copied() else { return 0.0 };
    let d = if t < 0.5 {
        let Some(b) = right.get(1).copied() else { return 0.0 };
        (point(b) - point(m)) * (b[3] / m[3] * p / (1.0 - t))
    } else {
        let Some(a) = left.iter().rev().nth(1).copied() else { return 0.0 };
        (point(m) - point(a)) * (a[3] / m[3] * p / t)
    };
    let v = d.length();
    if v.is_finite() { v } else { 0.0 }
}

/// A Bézier span split at `t` by de Casteljau's construction on its homogeneous points.
fn split(s: &[H], t: f64) -> (Vec<H>, Vec<H>) {
    let mut row: Vec<H> = s.to_vec();
    let (mut left, mut right) = (Vec::new(), Vec::new());
    while let (Some(first), Some(last)) = (row.first().copied(), row.last().copied()) {
        left.push(first);
        right.push(last);
        row = row.windows(2).map(|w| lerp(w[0], w[1], t)).collect();
    }
    right.reverse();
    (left, right)
}

/// A chain cut in half at the middle of its parameter.
fn halves(c: &Chain) -> Result<(Chain, Chain)> {
    let total: f64 = c.widths.iter().sum();
    let mid = 0.5 * total;
    let mut before = 0.0;
    let mut a = Chain { spans: Vec::new(), widths: Vec::new(), given: None, ..c.clone() };
    let mut b = a.clone();
    for (s, &w) in c.spans.iter().zip(&c.widths) {
        let after = before + w;
        if after <= mid {
            a.spans.push(s.clone());
            a.widths.push(w);
        } else if before >= mid {
            b.spans.push(s.clone());
            b.widths.push(w);
        } else {
            let t = (mid - before) / w;
            let (l, r) = split(s, t);
            a.spans.push(l);
            a.widths.push(mid - before);
            b.spans.push(r);
            b.widths.push(after - mid);
        }
        before = after;
    }
    if a.spans.is_empty() || b.spans.is_empty() {
        return Err(failed("a run cannot be cut in half"));
    }
    Ok((a, b))
}

/// The chain of a section curve on its own knots.
fn chain_of(c: &SectionCurve) -> Result<Chain> {
    let (spans, widths) = beziers(c)?;
    Ok(Chain { degree: c.degree, spans, widths, pieces: Vec::new(), given: None, joined: true })
}

/// A chain's B-spline at the breaks `breaks` (its interior knots, one per joint, increasing in
/// (0, 1)): knots of full multiplicity, then each joint knot removed as often as is certified to
/// move the curve by rounding at most ([`REMOVAL`]).
fn bspline(c: &Chain, breaks: &[f64]) -> Result<SectionCurve> {
    simplified(&full(c, breaks, 1.0)?, breaks)
}

/// A chain's B-spline on knots of full multiplicity at the breaks `breaks` (increasing in
/// (0, `end`)), from 0 to `end`: its spans' own control points.
fn full(c: &Chain, breaks: &[f64], end: f64) -> Result<SectionCurve> {
    let p = c.degree;
    if breaks.len() + 1 != c.spans.len() {
        return Err(failed("a run's breaks"));
    }
    let mut points: Vec<H> = Vec::new();
    for (j, s) in c.spans.iter().enumerate() {
        points.extend(s.iter().skip(usize::from(j > 0)).copied());
    }
    let mut knots = vec![0.0; p + 1];
    for &u in breaks {
        knots.extend(std::iter::repeat_n(u, p));
    }
    knots.extend(std::iter::repeat_n(end, p + 1));
    let out = SectionCurve { degree: p, knots, points };
    check(&out)?;
    Ok(out)
}

/// Pieces end to end (each starting where the one before ends) joined into the one B-spline they
/// are, exactly, each joint knot of full multiplicity, so the control polygon stays the pieces'
/// own: the first piece on its own width of 1, each next one on the width that keeps the speed
/// through the joint, its weights scaled (the same curve) to meet those the one before ends with.
/// The pieces of one curve meeting tangentially join with a continuous first derivative.
///
/// # Errors
/// [`SolidError::InvalidInput`] for no pieces, a curve that is not a valid clamped NURBS curve,
/// or a joint with no speed on one side.
pub fn joined_pieces(pieces: &[SectionCurve]) -> Result<SectionCurve> {
    if pieces.is_empty() {
        return Err(invalid("no pieces to join"));
    }
    let section = RunSection { pieces: pieces.to_vec(), joins: vec![true; pieces.len()] };
    let c = chain(&section, &(0..pieces.len()).collect::<Vec<usize>>())?;
    let mut at = 0.0;
    let breaks: Vec<f64> = c
        .widths
        .iter()
        .take(c.widths.len().saturating_sub(1))
        .map(|w| {
            at += w;
            at
        })
        .collect();
    full(&c, &breaks, c.widths.iter().sum())
}

/// `c` with each knot of `breaks` removed as often as [`REMOVAL`] certifies.
fn simplified(c: &SectionCurve, breaks: &[f64]) -> Result<SectionCurve> {
    if breaks.is_empty() {
        return Ok(c.clone());
    }
    let polynomial = c.points.iter().all(|h| h[3] == 1.0);
    let size = c.points.iter().map(|h| point(*h)).fold(1.0_f64, |m, q| m.max(q.x.abs()).max(q.y.abs()).max(q.z.abs()));
    let tol = REMOVAL * f64::EPSILON * size;
    let cpts: Vec<CPoint> = c
        .points
        .iter()
        .map(|h| if polynomial { CPoint { x: h[0], y: h[1], z: h[2], w: NOW } } else { CPoint { x: h[0], y: h[1], z: h[2], w: h[3] } })
        .collect();
    let mut curve = NCurve::new(cpts, c.degree, c.knots.clone())?;
    for &u in breaks {
        let removal = curve.remove_knot(u, c.degree, tol)?;
        if removal.removed > 0 {
            let mut done = removal.curve;
            done.compress();
            curve = done;
        }
    }
    let (n, m) = (curve.n(), curve.m());
    let points: Vec<H> = curve
        .cpts()
        .iter()
        .take(n + 1)
        .map(|q| if polynomial { [q.x, q.y, q.z, 1.0] } else { [q.x, q.y, q.z, q.w] })
        .collect();
    let knots: Vec<f64> = curve.knots().iter().take(m + 1).copied().collect();
    let out = SectionCurve { degree: c.degree, knots, points };
    check(&out)?;
    Ok(out)
}

/// The curves of one column of chains on one degree and one knot vector over `[0, 1]`, sharing
/// a knot where the sections nearly agree (see the module notes).
fn unify_column(chains: &[Chain]) -> Result<Vec<SectionCurve>> {
    let p = chains.iter().map(|c| c.degree).max().unwrap_or(1);
    let mut chains: Vec<Chain> = chains.to_vec();
    for c in &mut chains {
        for s in &mut c.spans {
            while s.len() < p + 1 {
                *s = elevated(s);
            }
        }
        c.degree = p;
    }
    // Each chain's breaks on [0, 1].
    let breaks: Vec<Vec<f64>> = chains
        .iter()
        .map(|c| {
            let total: f64 = c.widths.iter().sum();
            let mut at = 0.0;
            c.widths
                .iter()
                .take(c.widths.len().saturating_sub(1))
                .map(|w| {
                    at += w;
                    at / total
                })
                .collect()
        })
        .collect();
    let shortest = chains.iter().map(length).fold(f64::INFINITY, f64::min);
    let near = if shortest.is_finite() && shortest > 0.0 {
        ONE_DERIVATIVE.max(MIN_CONTROL_GAP * p as f64 / shortest)
    } else {
        ONE_DERIVATIVE
    };
    // Every break with its chain and index, in order; runs of breaks of different sections within
    // `near` of the first of them share their mean.
    let mut all: Vec<(f64, usize, usize)> =
        breaks.iter().enumerate().flat_map(|(s, b)| b.iter().enumerate().map(move |(i, u)| (*u, s, i))).collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut moved = breaks.clone();
    let mut k = 0;
    while k < all.len() {
        let Some(&(first, s0, _)) = all.get(k) else { break };
        let mut members: Vec<(usize, usize, f64)> = vec![(s0, all.get(k).map_or(0, |x| x.2), first)];
        let mut j = k + 1;
        while let Some(&(u, s, i)) = all.get(j) {
            if u - first > near || members.iter().any(|m| m.0 == s) {
                break;
            }
            members.push((s, i, u));
            j += 1;
        }
        if members.len() > 1 {
            let mean = members.iter().map(|m| m.2).sum::<f64>() / members.len() as f64;
            for (s, i, _) in &members {
                if let Some(x) = moved.get_mut(*s).and_then(|b| b.get_mut(*i)) {
                    *x = mean;
                }
            }
        }
        k = j;
    }
    let mut curves: Vec<SectionCurve> = Vec::new();
    for (c, b) in chains.iter().zip(&moved) {
        if b.iter().any(|u| !(*u > 0.0 && *u < 1.0)) || b.windows(2).any(|w| !(w[1] > w[0])) {
            return Err(failed("a column's shared knots do not keep their order"));
        }
        curves.push(bspline(c, b)?);
    }
    // The union of the knots (the shared ones are the same numbers), each as often as the most
    // any curve has it, inserted into every curve.
    let mut union: Vec<(f64, usize)> = Vec::new();
    for c in &curves {
        for (u, m) in interior(p, &c.knots) {
            match union.iter_mut().find(|e| e.0 == u) {
                Some(e) => e.1 = e.1.max(m),
                None => union.push((u, m)),
            }
        }
    }
    union.sort_by(|a, b| a.0.total_cmp(&b.0));
    for c in &mut curves {
        let have = interior(p, &c.knots);
        let (mut knots, mut points) = (c.knots.clone(), c.points.clone());
        for (u, m) in &union {
            let had = have.iter().find(|e| e.0 == *u).map_or(0, |e| e.1);
            for _ in had..*m {
                (knots, points) = insert(p, &knots, &points, *u)?;
            }
        }
        *c = SectionCurve { degree: p, knots, points };
        check(c)?;
    }
    if curves.windows(2).any(|w| w[0].knots != w[1].knots) {
        return Err(failed("a column's curves do not share their knots"));
    }
    Ok(curves)
}

/// A section's runs as chains: cut where a piece does not come from the curve of the piece
/// before it and, for an open section, where it turns a corner; a closed section's first piece
/// always starts a run (its caller starts every section at a joint the others share).
fn section_chains(section: &RunSection, closed: bool) -> Result<Vec<Chain>> {
    let n = section.pieces.len();
    if n == 0 {
        return Err(invalid("a loft section has no pieces"));
    }
    let mut runs: Vec<Vec<usize>> = Vec::new();
    for i in 0..n {
        let joins = i > 0
            && section.joins.get(i).copied().unwrap_or(false)
            && (closed
                || matches!((section.pieces.get(i - 1), section.pieces.get(i)), (Some(a), Some(b)) if carries_on(a, b)));
        match runs.last_mut() {
            Some(run) if joins => run.push(i),
            _ => runs.push(vec![i]),
        }
    }
    runs.iter()
        .map(|run| {
            let mut c = chain(section, run)?;
            if let [one] = run.as_slice() {
                c.given = Some(*one);
            }
            Ok(c)
        })
        .collect()
}

/// The loft's sections as runs (see the module notes), every section with the same number, in
/// order: the runs of each column on one degree and one knot vector where any of them is joined
/// from several pieces, else each run as its piece was given (or its half). Open sections with
/// fewer runs have their longest run cut in half at the middle of its parameter until the counts
/// match; closed sections must have the same number already (their joints matched).
///
/// # Errors
/// [`SolidError::InvalidInput`] for an empty section, a curve that is not a valid clamped NURBS
/// curve within [`MAX_DEGREE`] and [`MAX_SPANS`], a joint of a run with no speed on one side, or
/// closed sections with different numbers of runs.
pub fn loft_runs(sections: &[RunSection], closed: bool) -> Result<Vec<Vec<SectionRun>>> {
    let mut all: Vec<Vec<Chain>> = sections.iter().map(|s| section_chains(s, closed)).collect::<Result<_>>()?;
    let most = all.iter().map(Vec::len).max().unwrap_or(0);
    if closed && all.iter().any(|s| s.len() != most) {
        return Err(invalid("closed loft sections with different numbers of runs"));
    }
    for runs in &mut all {
        while runs.len() < most {
            let Some(i) = runs.iter().enumerate().max_by(|a, b| length(a.1).total_cmp(&length(b.1))).map(|(i, _)| i) else {
                break;
            };
            let Some(c) = runs.get(i) else { break };
            let (a, b) = halves(c)?;
            runs.splice(i..=i, [a, b]);
        }
    }
    let mut out: Vec<Vec<SectionRun>> = sections.iter().map(|_| Vec::new()).collect();
    for k in 0..most {
        let column: Vec<Chain> = all.iter().filter_map(|s| s.get(k).cloned()).collect();
        if column.len() != sections.len() {
            return Err(failed("a column of runs is missing a section"));
        }
        let curves: Vec<SectionCurve> = if column.iter().any(|c| c.joined) {
            unify_column(&column)?
        } else {
            column
                .iter()
                .zip(sections)
                .map(|(c, s)| match c.given.and_then(|i| s.pieces.get(i)) {
                    Some(piece) => Ok(normalized(piece)),
                    None => {
                        let mut at = 0.0;
                        let total: f64 = c.widths.iter().sum();
                        let b: Vec<f64> = c
                            .widths
                            .iter()
                            .take(c.widths.len().saturating_sub(1))
                            .map(|w| {
                                at += w;
                                at / total
                            })
                            .collect();
                        bspline(c, &b)
                    }
                })
                .collect::<Result<_>>()?
        };
        let unified = column.iter().any(|c| c.joined);
        for ((runs, c), curve) in out.iter_mut().zip(&column).zip(curves) {
            let given = if unified { None } else { c.given };
            runs.push(SectionRun { curve, pieces: c.pieces.clone(), given });
        }
    }
    Ok(out)
}

/// A checked curve with its knots mapped onto `[0, 1]` (the same curve).
fn normalized(c: &SectionCurve) -> SectionCurve {
    let p = c.degree;
    let (a, b) = (c.knots.get(p).copied().unwrap_or(0.0), c.knots.get(c.points.len()).copied().unwrap_or(1.0));
    let knots = c.knots.iter().map(|u| if *u <= a { 0.0 } else if *u >= b { 1.0 } else { (u - a) / (b - a) }).collect();
    SectionCurve { degree: p, knots, points: c.points.clone() }
}

/// Every column of curves (`columns[k][s]`: section `s`'s curve `k`) on one degree and one knot
/// vector over `[0, 1]`, the curves unchanged (the shared-knot rule of the module notes applies
/// to knots that nearly agree). A column whose curves already share their degree and knots is
/// given back as it is.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a curve that is not a valid clamped NURBS curve within
/// [`MAX_DEGREE`] and [`MAX_SPANS`].
pub fn unify_curves(columns: &[Vec<SectionCurve>]) -> Result<Vec<Vec<SectionCurve>>> {
    columns
        .iter()
        .map(|col| {
            for c in col {
                check(c)?;
            }
            let normal: Vec<SectionCurve> = col.iter().map(normalized).collect();
            if normal.windows(2).all(|w| w[0].degree == w[1].degree && w[0].knots == w[1].knots) {
                return Ok(normal);
            }
            let chains: Vec<Chain> = col.iter().map(chain_of).collect::<Result<_>>()?;
            unify_column(&chains)
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    fn cubic(p: [[f64; 3]; 4]) -> SectionCurve {
        SectionCurve {
            degree: 3,
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            points: p.iter().map(|q| [q[0], q[1], q[2], 1.0]).collect(),
        }
    }

    /// The point of a section curve at `u` (de Boor through knot insertion to full multiplicity).
    fn at(c: &SectionCurve, u: f64) -> Vec3 {
        let (spans, widths) = beziers(c).unwrap();
        let a = c.knots[c.degree];
        let mut start = a;
        for (s, w) in spans.iter().zip(&widths) {
            if u <= start + w || std::ptr::eq(s, spans.last().unwrap()) {
                let (l, _) = split(s, ((u - start) / w).clamp(0.0, 1.0));
                return point(*l.last().unwrap());
            }
            start += w;
        }
        unreachable!()
    }

    /// The natural chord-length cubic through `pts` as Bézier spans (the sketch's fit spline).
    fn fit(pts: &[[f64; 3]]) -> Vec<SectionCurve> {
        let spans = crate::curve::fit_projection::fit_beziers(
            &pts.iter().map(|p| crate::math::Vec2::new(p[0], p[1])).collect::<Vec<_>>(),
            false,
        )
        .unwrap();
        spans.iter().map(|s| cubic(s.map(|q| [q.x, q.y, pts[0][2]]))).collect()
    }

    /// A fit point spline's spans join into one curve that passes through the same points, C2:
    /// every joint knot is simple, on chord-length knots.
    #[test]
    fn a_fit_splines_spans_join_into_one_c2_curve_on_chord_knots() {
        let pts = [[0.0, -598.27, 0.0], [677.78, -566.21, 0.0], [1217.13, -396.47, 0.0], [1650.0, 1200.0, 0.0]];
        let pieces = fit(&pts);
        let section = RunSection { pieces: pieces.clone(), joins: vec![true; 3] };
        let runs = loft_runs(std::slice::from_ref(&section), false).unwrap();
        let [run] = runs[0].as_slice() else { panic!("one run: {runs:?}") };
        let c = &run.curve;
        assert_eq!(run.pieces, vec![0, 1, 2]);
        assert_eq!(c.knots.len(), c.points.len() + 4);
        assert_eq!(interior(3, &c.knots).iter().map(|e| e.1).collect::<Vec<_>>(), vec![1, 1], "{:?}", c.knots);
        let chords: Vec<f64> = pts
            .windows(2)
            .map(|w| {
                let (dx, dy) = (w[1][0] - w[0][0], w[1][1] - w[0][1]);
                (dx * dx + dy * dy).sqrt()
            })
            .collect();
        let total: f64 = chords.iter().sum();
        let knots: Vec<f64> = interior(3, &c.knots).iter().map(|e| e.0).collect();
        assert!((knots[0] - chords[0] / total).abs() < 1e-9 && (knots[1] - (chords[0] + chords[1]) / total).abs() < 1e-9, "{knots:?}");
        for (k, piece) in pieces.iter().enumerate() {
            for j in 0..=10 {
                let t = j as f64 / 10.0;
                let u = (chords.iter().take(k).sum::<f64>() + t * chords[k]) / total;
                assert!(at(c, u).distance(at(piece, t)) < 1e-9);
            }
        }
    }

    /// A joint that turns a corner ends a run even within one drawn curve (an edge of the loft
    /// there, and none at the other section's inner fit point), and an open section with fewer
    /// runs has its longest run cut in half: the rule the pieces had, now on runs.
    #[test]
    fn corners_cut_runs_and_fewer_runs_are_halved() {
        let l1 = cubic([[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0], [3.0, 0.0, 0.0]]);
        let l2 = cubic([[3.0, 0.0, 0.0], [3.0, 1.0, 0.0], [3.0, 2.0, 0.0], [3.0, 3.0, 0.0]]);
        let corner = RunSection { pieces: vec![l1, l2], joins: vec![false, true] };
        let smooth = RunSection { pieces: fit(&[[0.0, 0.0, 4.0], [2.0, 1.0, 4.0], [3.0, 3.0, 4.0]]), joins: vec![false, true] };
        let runs = loft_runs(&[corner, smooth], false).unwrap();
        assert_eq!(runs[0].len(), 2);
        assert_eq!(runs[1].len(), 2);
        // The first column holds a joined run, so every run of it is on the column's knots.
        assert_eq!((runs[0][0].pieces.clone(), runs[0][0].given), (vec![0], None));
        assert_eq!(runs[0][0].curve.knots, runs[1][0].curve.knots);
        assert_eq!(runs[1][0].pieces, vec![0, 1]);
        assert_eq!(runs[1][1].pieces, vec![0, 1]);
    }
}
