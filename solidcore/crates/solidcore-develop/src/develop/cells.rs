//! The parts of a pcurve piece, each on one knot cell of the surface or a sliver about a crossing.
//!
//! A pcurve piece is cut at the knot lines of the surface it is drawn on, so that each part lies
//! on one closed knot cell `[ku, kv]` (the closed cell contains its boundary, so a curve that
//! runs along a knot line is in the lower cell). A crossing of a knot line leaves a sliver: a
//! part with no cell, of width below rounding, about the crossing.
//!
//! The cut is decided per coordinate with interval enclosures of the curve's value and its
//! derivative (Moore's interval arithmetic, `blend::fillet_section`): a coordinate is monotone on
//! an interval when its derivative's enclosure keeps one sign, and the monotone cut is refined to
//! that level until it is. Each crossing is then located by bisection of the enclosures, to the
//! last parameter certainly before the line and the first certainly past it. The curve's control
//! hull (Piegl and Tiller, *The NURBS Book* (1997), the convex hull property) decides the common
//! case with no derivative at all.
//!
//! Upstream: none (not in SMLib).
//!
//! Refusals ([`DevelopFailure`]): `NotFinite` and `NotSpline` are `InvalidInput`; `OffSurface` (the
//! curve leaves the knot range) is `OutsideDomain`; `KnotLine` (a touch of a knot line, or a part
//! not proved on one piece) is `Unsupported`.
//!
//! References: R. E. Moore, *Interval Analysis* (1966), for the enclosures of values and
//! derivatives; L. Piegl, W. Tiller, *The NURBS Book* (1997), the convex hull property of a
//! B-spline curve's control points.
//!
//! | Rust          | Upstream |
//! |---------------|----------|
//! | [`Part`]      | (none)   |
//! | [`parts_in`]  | (none)   |
//!
//! Deviations: no upstream counterpart. No recursion. The loops are bounded: the monotone cut
//! stops at `SPAN_MAX_LEVEL` levels, each bisection halves its interval until no double lies
//! strictly inside it (at most one halving per bit of the parameter), and the sweep visits each
//! candidate line once.

#![allow(clippy::neg_cmp_op_on_partial_ord)]

use crate::blend::fillet_section::certificate::{curve_derivs_over, NurbsCurve, SPAN_MAX_LEVEL};
use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::series::V3;
use crate::blend::fillet_section::station::Nurbs;
use crate::develop::DevelopFailure;
use crate::kernel::Kernel;
use crate::{Result, SolidError};

const OP: &str = "develop::cells";

/// The homogeneous coordinates stored per control point of a pcurve: `(x w, y w, z w, w)`.
const COORDS_PER_CONTROL: usize = 4;

/// The weight's index within a control point's homogeneous coordinates.
const WEIGHT: usize = 3;

/// A part of a pcurve's parameter: on one closed knot cell of the surface, or a sliver (`cell: None`)
/// about a crossing of a knot line, where the curve is on one cell or the other within rounding.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Part {
    /// The parameter range `[start, end]` of the part.
    pub t: [f64; 2],
    /// The closed knot cell `[ku, kv]` holding the part, or `None` for a sliver.
    pub cell: Option<[usize; 2]>,
    /// For u and for v, the lowest and highest knot span the part may lie on: its own cell's span
    /// for a part on one cell, both sides of every line a sliver crosses.
    pub reach: [[usize; 2]; 2],
}

/// One coordinate's part: `(start, end, span, reach)`, with `span` `None` for a sliver and `reach` the
/// lowest and highest span the part may lie on.
type Piece = (f64, f64, Option<usize>, [usize; 2]);

/// A piece on the one span `s`.
fn on_span(a: f64, b: f64, s: usize) -> Piece {
    (a, b, Some(s), [s, s])
}

/// The parts of `[t0, t1]`, in order, end to end. `piece` is the pcurve's knot span holding `[t0, t1]`.
/// `range` are the knots along u and v the curve is placed by (`Flat::range`), and
/// `certified` the surface's certified cells: a curve on a shared knot takes a span some
/// certified cell has, the lower one when both have.
///
/// # Errors
///
/// `NotFinite` when `t0` or `t1` is not finite; `NotSpline` when `piece` is not a span of the
/// pcurve; `OffSurface` where the curve leaves the surface's knot range; `KnotLine` where the curve touches a knot line or is not proved on one piece there;
/// `Cancelled` when the kernel is cancelled.
#[allow(clippy::too_many_arguments)]
pub(crate) fn parts_in(
    k: &Kernel,
    pc: &NurbsCurve,
    piece: usize,
    t0: f64,
    t1: f64,
    cn: &Nurbs,
    range: [&[f64]; 2],
    certified: &[[usize; 2]],
) -> Result<Vec<Part>> {
    let [u, v] = range;
    if !(t0.is_finite() && t1.is_finite()) {
        return Err(SolidError::develop(OP, DevelopFailure::NotFinite));
    }
    let pu = coordinate_parts(k, pc, piece, t0, t1, u, cn.p, cn.nu, 0, certified)?;
    let pv = coordinate_parts(k, pc, piece, t0, t1, v, cn.q, cn.nv, 1, certified)?;
    merge(&pu, &pv, t0, t1)
}

/// [`parts_in`] by the surface's own knots.
#[cfg(test)]
pub(crate) fn parts(
    k: &Kernel,
    pc: &NurbsCurve,
    piece: usize,
    t0: f64,
    t1: f64,
    cn: &Nurbs,
    certified: &[[usize; 2]],
) -> Result<Vec<Part>> {
    parts_in(k, pc, piece, t0, t1, cn, [&cn.u, &cn.v], certified)
}

/// The distinct knots strictly inside the knot range `[knots[p], knots[n]]`, ascending.
fn lines(knots: &[f64], p: usize, n: usize) -> Vec<f64> {
    let (Some(&lo), Some(&hi)) = (knots.get(p), knots.get(n)) else {
        return Vec::new();
    };
    let mut out: Vec<f64> = Vec::new();
    for &x in knots {
        if lo < x && x < hi && out.last() != Some(&x) {
            out.push(x);
        }
    }
    out
}

/// The first span `k` in `p..n` (`knots[k] < knots[k + 1]`) whose ends satisfy `pred`.
fn span_where(knots: &[f64], p: usize, n: usize, pred: impl Fn(f64, f64) -> bool) -> Option<usize> {
    (p..n).find(|&k| match (knots.get(k), knots.get(k + 1)) {
        (Some(&a), Some(&b)) => a < b && pred(a, b),
        _ => false,
    })
}

/// The span ending at the knot `x`.
fn span_ending_at(knots: &[f64], p: usize, n: usize, x: f64) -> Option<usize> {
    span_where(knots, p, n, |_, b| b == x)
}

/// The span starting at the knot `x`.
fn span_starting_at(knots: &[f64], p: usize, n: usize, x: f64) -> Option<usize> {
    span_where(knots, p, n, |a, _| a == x)
}

/// The lowest span whose closed range holds `[lo, hi]`, which is first clamped to the knot range
/// (the caller has proved the curve inside it ([`inside`]), so an enclosure past an end is
/// rounding); among those, the lowest `certified` one, else the lowest.
fn closed_span(
    knots: &[f64],
    p: usize,
    n: usize,
    lo: f64,
    hi: f64,
    certified: impl Fn(usize) -> bool,
) -> Option<usize> {
    let first = *knots.get(p)?;
    let last = *knots.get(n)?;
    let (lo, hi) = (lo.max(first), hi.min(last));
    let holding: Vec<usize> = (p..n)
        .filter(|&k| match (knots.get(k), knots.get(k + 1)) {
            (Some(&a), Some(&b)) => a < b && a <= lo && hi <= b,
            _ => false,
        })
        .collect();
    holding
        .iter()
        .copied()
        .find(|&k| certified(k))
        .or_else(|| holding.first().copied())
}

/// Whether the control coordinate `c` of weight `w` is exactly within `[first, last] * w`, by the
/// error-free product `x w = prod + err`.
fn inside(c: f64, w: f64, first: f64, last: f64) -> bool {
    let (pf, pl) = (first * w, last * w);
    let (ef, el) = (first.mul_add(w, -pf), last.mul_add(w, -pl));
    (c > pf || (c == pf && ef <= 0.0)) && (c < pl || (c == pl && el >= 0.0))
}

/// The span on the near side of the knot `x`, going up or down the coordinate.
fn near_side(knots: &[f64], p: usize, n: usize, x: f64, up: bool) -> Option<usize> {
    if up {
        span_ending_at(knots, p, n, x)
    } else {
        span_starting_at(knots, p, n, x)
    }
}

/// The span on the far side of the knot `x`, going up or down the coordinate.
fn far_side(knots: &[f64], p: usize, n: usize, x: f64, up: bool) -> Option<usize> {
    near_side(knots, p, n, x, !up)
}

/// The span on the near side of `x`, or the refusal when the knots have none there.
fn span_or_refuse(span: Option<usize>, t: [f64; 2]) -> Result<usize> {
    span.ok_or_else(|| SolidError::develop(OP, DevelopFailure::KnotLine { t }))
}

/// The coordinate `d` (0 for u, 1 for v) of a derivative enclosure.
fn coord(v: &V3<Ivl>, d: usize) -> Ivl {
    if d == 0 {
        v.x
    } else {
        v.y
    }
}

/// The enclosure of coordinate `d` of the pcurve's `order`-th derivative at `t`, over the piece.
fn coordinate_at(pc: &NurbsCurve, piece: usize, d: usize, order: usize, t: Ivl) -> Result<Ivl> {
    let derivs = curve_derivs_over(pc, t, order, Some(piece))?;
    derivs
        .get(order)
        .map(|v| coord(v, d))
        .ok_or_else(|| SolidError::develop(OP, DevelopFailure::NotSpline))
}

/// The last `t` in `[lo, hi]` where `pred` holds, given it holds at `lo` and fails at `hi`.
fn last_true(mut pred: impl FnMut(f64) -> Result<bool>, mut lo: f64, mut hi: f64) -> Result<f64> {
    loop {
        let m = lo + 0.5 * (hi - lo);
        if !(m > lo && m < hi) {
            return Ok(lo);
        }
        if pred(m)? {
            lo = m;
        } else {
            hi = m;
        }
    }
}

/// The first `t` in `[lo, hi]` where `pred` holds, given it fails at `lo` and holds at `hi`.
fn first_true(mut pred: impl FnMut(f64) -> Result<bool>, mut lo: f64, mut hi: f64) -> Result<f64> {
    loop {
        let m = lo + 0.5 * (hi - lo);
        if !(m > lo && m < hi) {
            return Ok(hi);
        }
        if pred(m)? {
            hi = m;
        } else {
            lo = m;
        }
    }
}

/// One coordinate of the pcurve's piece over `[t0, t1]`: its parts, in order, end to end.
#[allow(clippy::too_many_arguments)]
fn coordinate_parts(
    k: &Kernel,
    pc: &NurbsCurve,
    piece: usize,
    t0: f64,
    t1: f64,
    knots: &[f64],
    p: usize,
    n: usize,
    d: usize,
    cells: &[[usize; 2]],
) -> Result<Vec<Piece>> {
    let certified = |s: usize| cells.iter().any(|c| c.get(d) == Some(&s));
    let refuse_np = || SolidError::develop(OP, DevelopFailure::NotSpline);

    // 1. The control hull decides a curve inside one span with no derivative.
    let first = piece.checked_sub(pc.p).ok_or_else(refuse_np)?;
    let mut controls: Vec<(f64, f64)> = Vec::new();
    for i in first..=piece {
        let base = i * COORDS_PER_CONTROL;
        let (Some(&c), Some(&w)) = (pc.pw.get(base + d), pc.pw.get(base + WEIGHT)) else {
            return Err(refuse_np());
        };
        controls.push((c, w));
    }
    let (Some(&first_knot), Some(&last_knot)) = (knots.get(p), knots.get(n)) else {
        return Err(refuse_np());
    };
    // A control past an end decides nothing: the curve's own enclosures decide below.
    let ends_open = !controls
        .iter()
        .all(|&(c, w)| inside(c, w, first_knot, last_knot));
    let all_unit = controls.iter().all(|&(_, w)| w == 1.0);
    let hull = if all_unit {
        controls
            .iter()
            .map(|&(c, _)| Ivl::from(c))
            .reduce(Ivl::hull)
    } else {
        controls
            .iter()
            .map(|&(c, w)| Ivl::from(c) / Ivl::from(w))
            .reduce(Ivl::hull)
    };
    if let Some(h) = hull.filter(|_| !ends_open) {
        if let Some(s) = closed_span(knots, p, n, h.lo, h.hi, certified) {
            return Ok(vec![on_span(t0, t1, s)]);
        }
    }

    // 2. The monotone cut: the first level where each interval with a knot line in its
    // enclosure keeps its sign of derivative.
    let lines = lines(knots, p, n);
    let mut cut_lines = lines.clone();
    if ends_open {
        cut_lines.extend([first_knot, last_knot]);
    }
    let mut level: u32 = 0;
    let intervals: Vec<(f64, f64, Ivl, Ivl)> = loop {
        k.check_cancelled(OP)?;
        let cuts = 1u64 << level;
        let mut found: Vec<(f64, f64, Ivl, Ivl)> = Vec::new();
        let mut failing: Option<[f64; 2]> = None;
        for i in 0..cuts {
            let a = t0 + (t1 - t0) * (i as f64) / (cuts as f64);
            let b = if i + 1 == cuts {
                t1
            } else {
                t0 + (t1 - t0) * ((i + 1) as f64) / (cuts as f64)
            };
            let derivs = curve_derivs_over(pc, Ivl::new(a, b), 1, Some(piece))?;
            let x = derivs.first().map(|v| coord(v, d));
            let x1 = derivs.get(1).map(|v| coord(v, d));
            let (Some(x), Some(x1)) = (x, x1) else {
                return Err(refuse_np());
            };
            let has_line = cut_lines.iter().any(|&l| x.lo <= l && l <= x.hi);
            if has_line && !(x1.lo > 0.0 || x1.hi < 0.0) && failing.is_none() {
                failing = Some([a, b]);
            }
            found.push((a, b, x, x1));
        }
        match failing {
            None => break found,
            Some(t) if level == SPAN_MAX_LEVEL => {
                return Err(SolidError::develop(OP, DevelopFailure::KnotLine { t }));
            }
            Some(_) => level += 1,
        }
    };

    // 3. Each interval in order: the crossings of its candidate lines, bisected.
    let mut out: Vec<Piece> = Vec::new();
    for (a, b, x, x1) in intervals {
        if ends_open {
            let value = |t: f64| coordinate_at(pc, piece, d, 0, Ivl::from(t));
            // On a monotone interval the least value is at `a` going up and at `b` going down.
            let (at_min, at_max) = if x1.lo > 0.0 { (a, b) } else { (b, a) };
            let beyond = x.hi < first_knot
                || x.lo > last_knot
                || (x.lo < first_knot && value(at_min)?.hi < first_knot)
                || (x.hi > last_knot && value(at_max)?.lo > last_knot);
            if beyond {
                return Err(SolidError::develop(
                    OP,
                    DevelopFailure::OffSurface { t: [t0, t1] },
                ));
            }
        }
        let mut cands: Vec<f64> = lines
            .iter()
            .copied()
            .filter(|&l| x.lo <= l && l <= x.hi)
            .collect();
        if cands.is_empty() {
            let span = closed_span(knots, p, n, x.lo, x.hi, certified);
            out.push(on_span(a, b, span_or_refuse(span, [a, b])?));
            continue;
        }
        let up = x1.lo > 0.0;
        cands.sort_by(f64::total_cmp);
        if !up {
            cands.reverse();
        }
        // The coordinate's value at `t`, certainly before or after `line`, in the direction of travel.
        let before = |t: f64, line: f64| -> Result<bool> {
            let v = coordinate_at(pc, piece, d, 0, Ivl::from(t))?;
            Ok(if up { v.hi < line } else { v.lo > line })
        };
        let after = |t: f64, line: f64| -> Result<bool> {
            let v = coordinate_at(pc, piece, d, 0, Ivl::from(t))?;
            Ok(if up { v.lo > line } else { v.hi < line })
        };
        let mut cursor = a;
        let mut passed: Option<f64> = None;
        let mut ahead: Option<f64> = None;
        for &line in &cands {
            if before(b, line)? {
                ahead = Some(line);
                break;
            }
            if after(cursor, line)? {
                passed = Some(line);
                continue;
            }
            let lo = if before(cursor, line)? {
                last_true(|t| before(t, line), cursor, b)?
            } else {
                cursor
            };
            let hi = if after(b, line)? {
                first_true(|t| after(t, line), lo, b)?
            } else {
                b
            };
            if lo > cursor {
                let near = near_side(knots, p, n, line, up);
                out.push(on_span(cursor, lo, span_or_refuse(near, [cursor, lo])?));
            }
            let near = span_or_refuse(near_side(knots, p, n, line, up), [lo, hi])?;
            let far = span_or_refuse(far_side(knots, p, n, line, up), [lo, hi])?;
            out.push((lo, hi, None, [near.min(far), near.max(far)]));
            cursor = hi;
            passed = Some(line);
        }
        if b > cursor {
            let span = match (passed, ahead) {
                (Some(line), _) => far_side(knots, p, n, line, up),
                (None, Some(line)) => near_side(knots, p, n, line, up),
                (None, None) => closed_span(knots, p, n, x.lo, x.hi, certified),
            };
            out.push(on_span(cursor, b, span_or_refuse(span, [cursor, b])?));
        }
    }
    Ok(out)
}

/// The parts of the two coordinates' pieces, merged at their break points; slivers join, and so do
/// neighbours on one cell (a cut of the monotone search is not a part).
fn merge(pu: &[Piece], pv: &[Piece], t0: f64, t1: f64) -> Result<Vec<Part>> {
    let mut breaks: Vec<f64> = pu
        .iter()
        .chain(pv.iter())
        .flat_map(|&(a, b, ..)| [a, b])
        .collect();
    breaks.push(t0);
    breaks.push(t1);
    breaks.sort_by(f64::total_cmp);
    breaks.dedup();

    let span_at = |pieces: &[Piece], m: f64| -> Option<(Option<usize>, [usize; 2])> {
        pieces
            .iter()
            .find(|&&(a, b, ..)| a <= m && m <= b)
            .map(|&(_, _, s, r)| (s, r))
    };
    let mut out: Vec<Part> = Vec::new();
    for pair in breaks.windows(2) {
        let (Some(&a), Some(&b)) = (pair.first(), pair.get(1)) else {
            continue;
        };
        if !(a < b) {
            continue;
        }
        let m = 0.5 * (a + b);
        let (Some((su, ru)), Some((sv, rv))) = (span_at(pu, m), span_at(pv, m)) else {
            return Err(SolidError::develop(
                OP,
                DevelopFailure::KnotLine { t: [a, b] },
            ));
        };
        let cell = match (su, sv) {
            (Some(ku), Some(kv)) => Some([ku, kv]),
            _ => None,
        };
        let reach = [ru, rv];
        match (out.last_mut(), cell) {
            (Some(last), None) if last.cell.is_none() => {
                last.t[1] = b;
                for (l, r) in last.reach.iter_mut().zip(reach) {
                    *l = [l[0].min(r[0]), l[1].max(r[1])];
                }
            }
            (Some(last), Some(_)) if last.cell == cell => last.t[1] = b,
            _ => out.push(Part {
                t: [a, b],
                cell,
                reach,
            }),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blend::fillet_section::certificate::NurbsCurve;
    use crate::blend::fillet_section::station::Nurbs;
    use crate::develop::DevelopFailure;
    use crate::kernel::Kernel;

    /// The knots of `half_cone()`'s surface (p = 2, q = 1, nu = 5, nv = 2). `parts` reads only the
    /// knots of the surface, so the control points are placeholders with weight 1.
    fn cn() -> Nurbs {
        let (nu, nv) = (5, 2);
        Nurbs {
            p: 2,
            q: 1,
            nu,
            nv,
            u: vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0],
            v: vec![0.0, 0.0, 1.0, 1.0],
            pw: (0..nu * nv).flat_map(|_| [0.0, 0.0, 0.0, 1.0]).collect(),
        }
    }

    /// A straight pcurve from `a` to `b` in the surface's parameters, over the span `[0, 1]`.
    fn line(a: (f64, f64), b: (f64, f64)) -> NurbsCurve {
        NurbsCurve {
            p: 1,
            n: 2,
            u: vec![0.0, 0.0, 1.0, 1.0],
            pw: vec![a.0, a.1, 0.0, 1.0, b.0, b.1, 0.0, 1.0],
        }
    }

    fn run(pc: &NurbsCurve, piece: usize, t0: f64, t1: f64) -> Result<Vec<Part>> {
        let surface = cn();
        parts(
            &Kernel::default(),
            pc,
            piece,
            t0,
            t1,
            &surface,
            &every_cell(&surface),
        )
    }

    /// Every knot cell index pair of the surface, all taken as certified.
    fn every_cell(cn: &Nurbs) -> Vec<[usize; 2]> {
        (0..cn.nu)
            .flat_map(|ku| (0..cn.nv).map(move |kv| [ku, kv]))
            .collect()
    }

    /// A part on one cell: it reaches that cell's spans only.
    fn part(t0: f64, t1: f64, cell: Option<[usize; 2]>) -> Part {
        let reach = cell.map_or([[0, 0], [0, 0]], |[ku, kv]| [[ku, ku], [kv, kv]]);
        Part {
            t: [t0, t1],
            cell,
            reach,
        }
    }

    /// The knots of `half_cone_cut_in_v()`'s surface: v cut at 1/2 as well (q = 1, nv = 3).
    fn cn_cut() -> Nurbs {
        let (nu, nv) = (5, 3);
        Nurbs {
            p: 2,
            q: 1,
            nu,
            nv,
            u: vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0],
            v: vec![0.0, 0.0, 0.5, 1.0, 1.0],
            pw: (0..nu * nv).flat_map(|_| [0.0, 0.0, 0.0, 1.0]).collect(),
        }
    }

    #[test]
    fn a_curve_inside_one_cell_is_one_part() {
        let got = run(&line((0.1, 0.2), (0.9, 0.8)), 1, 0.0, 1.0).unwrap();
        assert_eq!(got, vec![part(0.0, 1.0, Some([2, 1]))]);
    }

    /// A curve along a shared knot takes the span of the one certified cell, not the lower one.
    #[test]
    fn a_curve_on_a_shared_knot_takes_the_certified_cell() {
        let surface = cn();
        let got = parts(
            &Kernel::default(),
            &line((1.0, 0.2), (1.0, 0.8)),
            1,
            0.0,
            1.0,
            &surface,
            &[[4, 1]],
        )
        .unwrap();
        assert_eq!(got, vec![part(0.0, 1.0, Some([4, 1]))]);
    }

    #[test]
    fn a_curve_ending_on_a_knot_line_is_in_the_closed_cell() {
        let left = run(&line((0.0, 0.5), (1.0, 0.5)), 1, 0.0, 1.0).unwrap();
        assert_eq!(left, vec![part(0.0, 1.0, Some([2, 1]))]);
        let right = run(&line((1.0, 0.5), (2.0, 0.5)), 1, 0.0, 1.0).unwrap();
        assert_eq!(right, vec![part(0.0, 1.0, Some([4, 1]))]);
    }

    #[test]
    fn a_curve_along_a_knot_line_is_in_the_lower_cell() {
        let got = run(&line((1.0, 0.0), (1.0, 1.0)), 1, 0.0, 1.0).unwrap();
        assert_eq!(got, vec![part(0.0, 1.0, Some([2, 1]))]);
    }

    #[test]
    fn a_crossing_leaves_a_sliver_between_its_cells() {
        let got = run(&line((0.5, 0.5), (1.5, 0.5)), 1, 0.0, 1.0).unwrap();
        assert_eq!(got.len(), 3, "{got:?}");
        assert_eq!(got.first().map(|p| p.cell), Some(Some([2, 1])));
        assert_eq!(got.get(1).map(|p| p.cell), Some(None));
        assert_eq!(
            got.get(1).map(|p| p.reach),
            Some([[2, 4], [1, 1]]),
            "the sliver reaches both u spans"
        );
        assert_eq!(got.get(2).map(|p| p.cell), Some(Some([4, 1])));
        let [lo, hi] = got.get(1).map_or([f64::NAN, f64::NAN], |p| p.t);
        assert!(
            lo < 0.5 && 0.5 < hi && hi - lo <= 1e-12,
            "sliver [{lo}, {hi}]"
        );
        // The parts join end to end from 0 to 1.
        assert_eq!(got.first().map(|p| p.t[0]), Some(0.0));
        assert_eq!(got.last().map(|p| p.t[1]), Some(1.0));
        for pair in got.windows(2) {
            assert_eq!(pair[0].t[1], pair[1].t[0]);
        }
    }

    #[test]
    fn a_crossing_at_a_knot_corner_reaches_every_cell_about_it() {
        // The line crosses u = 1 and v = 1/2 at once, at t = 1/2: its sliver lies on any of the
        // four cells about the corner within rounding, so it reaches all four.
        let surface = cn_cut();
        let got = parts(
            &Kernel::default(),
            &line((0.5, 0.25), (1.5, 0.75)),
            1,
            0.0,
            1.0,
            &surface,
            &every_cell(&surface),
        )
        .unwrap();
        let sliver = got.iter().find(|p| p.cell.is_none()).expect("a sliver");
        assert!(sliver.t[0] < 0.5 && 0.5 < sliver.t[1], "{got:?}");
        assert_eq!(sliver.reach, [[2, 4], [1, 2]], "{got:?}");
        assert_eq!(got.first().and_then(|p| p.cell), Some([2, 1]));
        assert_eq!(got.last().and_then(|p| p.cell), Some([4, 2]));
    }

    #[test]
    fn a_curve_ending_on_the_last_knot_is_on_the_end_cell() {
        // Both end exactly on u = 2, the surface's last knot: on the surface, never refused for
        // the rounding of an enclosure that reaches past it.
        let straight = run(&line((1.5, 0.25), (2.0, 0.75)), 1, 0.0, 1.0).unwrap();
        assert_eq!(straight, vec![part(0.0, 1.0, Some([4, 1]))]);
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let arc = NurbsCurve {
            p: 2,
            n: 3,
            u: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            pw: vec![
                1.5,
                0.5,
                0.0,
                1.0,
                1.75 * w,
                0.75 * w,
                0.0,
                w,
                2.0,
                0.5,
                0.0,
                1.0,
            ],
        };
        let got = run(&arc, 2, 0.0, 1.0).unwrap();
        assert_eq!(got, vec![part(0.0, 1.0, Some([4, 1]))]);
    }

    #[test]
    fn an_arc_inside_the_knots_with_its_middle_control_past_them_is_accepted() {
        // A quarter arc about (1.6, 0.5) of radius 0.35, bulging toward u = 2: it reaches u = 1.95,
        // inside the last knot 2, while its middle control lies at 1.6 + 0.35 sqrt 2 = 2.095, past
        // it. The curve is on the surface; its control hull is not.
        let (c, r) = (1.6, 0.35);
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let d = r * w;
        let pc = NurbsCurve {
            p: 2,
            n: 3,
            u: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            pw: vec![
                c + d,
                0.5 - d,
                0.0,
                1.0,
                (c + r / w) * w,
                0.5 * w,
                0.0,
                w,
                c + d,
                0.5 + d,
                0.0,
                1.0,
            ],
        };
        assert!(
            c + r / w > 2.0 && c + r < 2.0,
            "the fixture's middle control is past the end"
        );
        let got = run(&pc, 2, 0.0, 1.0).unwrap();
        assert_eq!(got, vec![part(0.0, 1.0, Some([4, 1]))]);
    }

    #[test]
    fn a_curve_past_the_knots_is_refused_not_extended() {
        // u runs from 2.5 to 3, past the surface's last knot 2: no cell holds it.
        let got = run(&line((2.5, 0.25), (3.0, 0.75)), 1, 0.0, 1.0);
        assert!(
            matches!(
                got.as_ref().map_err(|e| e.develop_failure().copied()),
                Err(Some(DevelopFailure::OffSurface { .. }))
            ),
            "{got:?}"
        );
    }

    #[test]
    fn a_curve_touching_a_knot_line_is_refused() {
        // u(t) = 0.5 + 2 t (1 - t) reaches the knot line u = 1 at t = 1/2 and turns back.
        let pc = NurbsCurve {
            p: 2,
            n: 3,
            u: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            pw: vec![0.5, 0.2, 0.0, 1.0, 1.5, 0.5, 0.0, 1.0, 0.5, 0.8, 0.0, 1.0],
        };
        match run(&pc, 2, 0.0, 1.0) {
            Err(e) => assert!(
                matches!(e.develop_failure(), Some(DevelopFailure::KnotLine { .. })),
                "{e:?}"
            ),
            Ok(got) => panic!("a tangent to a knot line gave {got:?}"),
        }
    }

    #[test]
    fn a_rational_arc_inside_a_cell_is_one_part() {
        // A rational arc with weights 1, W, 1 (W = 2): its points stay within [0.2, 0.8]^2.
        let w = 2.0;
        let pc = NurbsCurve {
            p: 2,
            n: 3,
            u: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            pw: vec![
                0.2,
                0.2,
                0.0,
                1.0,
                0.8 * w,
                0.2 * w,
                0.0,
                w,
                0.8,
                0.8,
                0.0,
                1.0,
            ],
        };
        let got = run(&pc, 2, 0.0, 1.0).unwrap();
        assert_eq!(got, vec![part(0.0, 1.0, Some([2, 1]))]);
    }
}
