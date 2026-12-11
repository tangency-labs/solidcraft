//! The straight parameter segment from the anchor to a hole's start, proved inside the face: no
//! pcurve of a loop crosses it, and the curves leaving its two ends leave on a side it fixes.
//!
//! A pcurve's enclosure over a parameter interval is the Cox-de Boor recursion with interval
//! arguments (the natural interval extension), so each enclosure contains the curve's points and
//! tangents over the interval. An interval is halved until its enclosure is apart from the
//! segment. A pcurve through an end of the segment is excluded from its own end: the piece leaving
//! the end is halved until the sign of its tangent against the segment is proved.
//!
//! Upstream: none (not in SMLib).
//!
//! References: L. Piegl and W. Tiller, *The NURBS Book* (1997), §2.2 (the basis functions and their
//! derivatives); R. E. Moore, *Interval Analysis* (1966), for the enclosures.
//!
//! Refusals ([`DevelopFailure`]): `SegmentCrossesLoop` where a pcurve meets the segment, or leaves
//! an end of it parallel to the segment, and that is not proved apart at the finest level.
//!
//! Deviations: no upstream counterpart. No recursion: the pieces are a stack, and each interval is
//! halved at most `MAX_LEVEL` times.

#![allow(clippy::neg_cmp_op_on_partial_ord)]

use crate::blend::fillet_section::interval::Ivl;
use crate::develop::edge::MAX_LEVEL;
use crate::develop::DevelopFailure;
use crate::eval::Curve2;
use crate::nurbs::math::gamma;
use crate::{Result, SolidError};

const OP: &str = "develop::segment";

/// A pcurve as homogeneous controls over its knots, of degree `p`, on its domain.
struct Pcurve<'a> {
    knots: &'a [f64],
    h: Vec<[f64; 3]>,
    p: usize,
    domain: [f64; 2],
}

fn not_spline() -> SolidError {
    SolidError::develop(OP, DevelopFailure::NotSpline)
}

impl<'a> Pcurve<'a> {
    fn read(c: &'a Curve2) -> Result<Self> {
        let (knots, h): (&[f64], Vec<[f64; 3]>) = match c {
            Curve2::Spline { knots, points } => (
                knots.as_slice(),
                points.iter().map(|&[x, y]| [x, y, 1.0]).collect(),
            ),
            Curve2::RationalSpline { knots, homogeneous } => {
                (knots.as_slice(), homogeneous.clone())
            }
        };
        let n = h.len();
        let p = knots.len().checked_sub(n + 1).ok_or_else(not_spline)?;
        let (Some(&k0), Some(&k1)) = (knots.get(p), knots.get(n)) else {
            return Err(not_spline());
        };
        if p == 0 {
            return Err(not_spline());
        }
        Ok(Self {
            knots,
            h,
            p,
            domain: [k0, k1],
        })
    }

    /// The end point of the pcurve (`first` or last control), in the parameters, `None` when its
    /// weight is zero.
    fn end(&self, first: bool) -> Option<[f64; 2]> {
        let c = if first { self.h.first() } else { self.h.last() }?;
        (c[2] != 0.0).then(|| [c[0] / c[2], c[1] / c[2]])
    }

    /// The point and the tangent of the pcurve enclosed over the parameter interval `t`.
    fn enclose(&self, t: Ivl) -> Result<([Ivl; 2], [Ivl; 2])> {
        let table = basis(self.knots, self.p, t)?;
        let (Some(nb), Some(nd)) = (table.get(self.p), table.get(self.p - 1)) else {
            return Err(not_spline());
        };
        let mut hh = [Ivl::from(0.0); 3];
        for (c, b) in self.h.iter().zip(nb.iter()) {
            for (acc, &ck) in hh.iter_mut().zip(c.iter()) {
                *acc = *acc + *b * Ivl::from(ck);
            }
        }
        let mut dh = [Ivl::from(0.0); 3];
        let p = Ivl::from(self.p as f64);
        for (i, (cur, prev)) in self.h.iter().skip(1).zip(self.h.iter()).enumerate() {
            let (Some(b), Some(&ki), Some(&kip)) = (
                nd.get(i + 1),
                self.knots.get(i + 1),
                self.knots.get(i + 1 + self.p),
            ) else {
                return Err(not_spline());
            };
            if !(ki < kip) {
                continue;
            }
            let w = *b / Ivl::from(kip - ki);
            for (acc, (&cu, &pv)) in dh.iter_mut().zip(cur.iter().zip(prev.iter())) {
                *acc = *acc + (Ivl::from(cu) - Ivl::from(pv)) * w;
            }
        }
        let [hx, hy, w] = hh;
        let [dx, dy, dw] = dh;
        let point = [hx / w, hy / w];
        let tangent = [
            (dx * w - hx * dw) / (w * w) * p,
            (dy * w - hy * dw) / (w * w) * p,
        ];
        Ok((point, tangent))
    }
}

/// The indicator of a knot span `[a, b)` at the interval `t`: one when `t` lies in it, zero when
/// `t` lies at or beyond its ends or the span is empty, else `[0, 1]`. The span is half open, so an
/// interval ending at `a` is zero here: a curve is continuous at a knot of multiplicity below its
/// degree, and the span to its right carries the value. A closed convention would keep a `[0, 1]`
/// on the next span that the recursion never shrinks.
fn indicator(a: f64, b: f64, t: Ivl) -> Ivl {
    if !(a < b) || t.hi <= a || t.lo >= b {
        Ivl::from(0.0)
    } else if t.lo >= a && t.hi <= b {
        Ivl::from(1.0)
    } else {
        Ivl::new(0.0, 1.0)
    }
}

/// The basis functions of every degree up to `p` at the interval `t`: `table[d][i]` encloses
/// `N_{i,d}`. Each level uses the knots of the recursion, a zero denominator (an empty span) giving
/// a zero term.
fn basis(knots: &[f64], p: usize, t: Ivl) -> Result<Vec<Vec<Ivl>>> {
    let level0: Vec<Ivl> = knots
        .windows(2)
        .map(|w| match w {
            &[a, b] => indicator(a, b, t),
            _ => Ivl::from(0.0),
        })
        .collect();
    let mut table = vec![level0];
    for d in 1..=p {
        let Some(prev) = table.last() else {
            return Err(not_spline());
        };
        let mut next = Vec::new();
        for i in 0..prev.len().saturating_sub(1) {
            let (Some(&ki), Some(&kd), Some(&ki1), Some(&kd1)) = (
                knots.get(i),
                knots.get(i + d),
                knots.get(i + 1),
                knots.get(i + d + 1),
            ) else {
                return Err(not_spline());
            };
            let (Some(&pi), Some(&pi1)) = (prev.get(i), prev.get(i + 1)) else {
                return Err(not_spline());
            };
            let w1 = if ki < kd {
                (t - Ivl::from(ki)) / Ivl::from(kd - ki)
            } else {
                Ivl::from(0.0)
            };
            let w2 = if ki1 < kd1 {
                (Ivl::from(kd1) - t) / Ivl::from(kd1 - ki1)
            } else {
                Ivl::from(0.0)
            };
            next.push(w1 * pi + w2 * pi1);
        }
        table.push(next);
    }
    Ok(table)
}

/// Whether a point's enclosure is apart from the segment `a b`, by the separating axes of the box
/// (`x`, `y`) and of the segment's normal.
fn apart(p: [Ivl; 2], a: [f64; 2], b: [f64; 2]) -> bool {
    let (x0, x1) = (a[0].min(b[0]), a[0].max(b[0]));
    let (y0, y1) = (a[1].min(b[1]), a[1].max(b[1]));
    if p[0].lo > x1 || p[0].hi < x0 || p[1].lo > y1 || p[1].hi < y0 {
        return true;
    }
    let n = [-(b[1] - a[1]), b[0] - a[0]];
    let proj = p[0] * Ivl::from(n[0]) + p[1] * Ivl::from(n[1]);
    let off = Ivl::from(a[0]) * Ivl::from(n[0]) + Ivl::from(a[1]) * Ivl::from(n[1]);
    proj.lo > off.hi || proj.hi < off.lo
}

/// Whether a pcurve's end `e` is the segment's end `p`: their distance is within the rounding of
/// both, one `gamma(1)` of each magnitude (a parameter's representation, or a rational end's
/// division).
fn is_end(e: [f64; 2], p: [f64; 2]) -> bool {
    let magnitude = |q: [f64; 2]| q[0].abs() + q[1].abs();
    let gap = (e[0] - p[0]).abs() + (e[1] - p[1]).abs();
    gap <= gamma(1) * (magnitude(e) + magnitude(p))
}

/// The length of the piece at one end of a pcurve that leaves `end` in the direction `dir`: the
/// piece `[t0, t0 + h]` (or `[t1 - h, t1]` at the last end) halved until the sign of the tangent's
/// cross with `dir` is proved. No level proves it: the pcurve runs along the segment there.
fn leave(pc: &Pcurve, dir: [f64; 2], first: bool) -> Result<f64> {
    let [t0, t1] = pc.domain;
    let mut h = t1 - t0;
    for _ in 0..=MAX_LEVEL {
        let piece = if first {
            Ivl::new(t0, t0 + h)
        } else {
            Ivl::new(t1 - h, t1)
        };
        let (_, [tx, ty]) = pc.enclose(piece)?;
        let sign = if first { 1.0 } else { -1.0 };
        let (tx, ty) = (Ivl::from(sign) * tx, Ivl::from(sign) * ty);
        let cross = tx * Ivl::from(dir[1]) - ty * Ivl::from(dir[0]);
        if cross.lo > 0.0 || cross.hi < 0.0 {
            return Ok(h);
        }
        h *= 0.5;
    }
    let at = if first { t0 } else { t1 };
    Err(SolidError::develop(
        OP,
        DevelopFailure::SegmentCrossesLoop { t: [at, at] },
    ))
}

/// Whether the pcurve's pieces over `[lo, hi]` are apart from the segment `a b`: an interval that
/// meets it is halved, and one still meeting it at the finest level is refused.
fn apart_over(pc: &Pcurve, lo: f64, hi: f64, a: [f64; 2], b: [f64; 2]) -> Result<()> {
    let mut stack = vec![([lo, hi], 0u32)];
    while let Some(([t0, t1], level)) = stack.pop() {
        if !(t0 < t1) {
            continue;
        }
        let (point, _) = pc.enclose(Ivl::new(t0, t1))?;
        if apart(point, a, b) {
            continue;
        }
        // An interval holding a knot is split at it, not halved: its basis functions there are
        // enclosed over both spans, and only an interval within one span narrows with halving.
        if let Some(knot) = pc.knots.iter().copied().find(|&k| t0 < k && k < t1) {
            stack.push(([knot, t1], level));
            stack.push(([t0, knot], level));
            continue;
        }
        if level == MAX_LEVEL {
            return Err(SolidError::develop(
                OP,
                DevelopFailure::SegmentCrossesLoop { t: [t0, t1] },
            ));
        }
        let mid = t0 + (t1 - t0) * 0.5;
        stack.push(([mid, t1], level + 1));
        stack.push(([t0, mid], level + 1));
    }
    Ok(())
}

/// The segment from `a` to `b` in the parameters is inside the face of `loops`: for each pcurve,
/// the pieces that leave one of its ends are excluded from that end, and the rest is apart from
/// the segment.
///
/// # Errors
///
/// `NotSpline` for a pcurve that is not a B-spline; `SegmentCrossesLoop` for a piece not proved
/// apart from the segment, or a tangent at an end parallel to it.
pub(crate) fn segment_inside(loops: &[Vec<Curve2>], a: [f64; 2], b: [f64; 2]) -> Result<()> {
    for c in loops.iter().flatten() {
        let pc = Pcurve::read(c)?;
        let [mut lo, mut hi] = pc.domain;
        for (end, other) in [(a, b), (b, a)] {
            let dir = [other[0] - end[0], other[1] - end[1]];
            if pc.end(true).is_some_and(|e| is_end(e, end)) {
                lo = pc.domain[0] + leave(&pc, dir, true)?;
            }
            if pc.end(false).is_some_and(|e| is_end(e, end)) {
                hi = pc.domain[1] - leave(&pc, dir, false)?;
            }
        }
        apart_over(&pc, lo, hi, a, b)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(a: [f64; 2], b: [f64; 2]) -> Curve2 {
        Curve2::Spline {
            knots: vec![0.0, 0.0, 1.0, 1.0],
            points: vec![a, b],
        }
    }

    /// An outer loop whose last pcurve ends an ulp off the anchor is inside the segment from it.
    #[test]
    fn an_outer_loop_ending_an_ulp_off_the_anchor_is_inside() {
        let ulp = f64::from_bits(0.1f64.to_bits() + 1);
        let outer = vec![
            seg([0.1, 0.2], [0.9, 0.2]),
            seg([0.9, 0.2], [0.9, 0.8]),
            seg([0.9, 0.8], [0.1, 0.8]),
            seg([0.1, 0.8], [ulp, 0.2]),
        ];
        segment_inside(&[outer], [0.1, 0.2], [0.5, 0.5]).unwrap();
    }
}
