//! The centripetal Catmull–Rom spline through fit points: the smooth curve a 3D sketch draws
//! through the points picked for it (no overshoot loops, no cusps).
//!
//! Between fit points `P1` and `P2` the curve is the cubic of the Barry–Goldman pyramid over the
//! four points `P0…P3` around them, at the knots `t0 = 0`, `t(i+1) = t(i) + |P(i+1) - P(i)|^½`,
//! run from `t1` to `t2` (Barry and Goldman, "A recursive evaluation algorithm for a class of
//! Catmull–Rom splines", SIGGRAPH 1988; the centripetal exponent ½ after Yuksel, Schaefer and
//! Keyser, "Parameterization and applications of Catmull–Rom curves", CAD 43(7), 2011). Its
//! derivative at `P1`,
//!
//! `m1 = (P1 - P0)/(t1 - t0) - (P2 - P0)/(t2 - t0) + (P2 - P1)/(t2 - t1)`,
//!
//! depends only on `P1`, its two neighbours and the two knot intervals between them, so the spans
//! on either side of a fit point leave it with the same derivative: in the parameter that runs on
//! from span to span by each span's knot interval, the spline is C1, exactly one cubic Bézier per
//! span ([`beziers`]). [`samples`] is the polyline through [`SPAN_SAMPLES`] points per span of the
//! same curve.
//!
//! Ends: an open spline mirrors its end points (`P(-1) = 2 P(0) - P(1)`, and so at the far end),
//! which leaves it leaving each end straight towards the next fit point. A spline of more than
//! three points whose last point is its first (within 1e-9) is closed: its neighbours wrap round,
//! so it is as smooth where it closes as anywhere else.
//!
//! A spline can also carry tangent handles, one per fit point, that turn and stretch its derivative
//! there ([`tangent_handles`], [`handled_beziers`]); its knots stay as above.

use crate::prelude::*;
use cad_values::Vec3;

/// Samples per span of [`samples`].
pub const SPAN_SAMPLES: usize = 24;

/// One span: the four points around it and their knots (`p[1]` to `p[2]` is the span).
struct Span {
    p: [Vec3; 4],
    t: [f64; 4],
}

/// Whether the spline through `fit` closes on itself (see the module notes).
pub fn is_closed(fit: &[Vec3]) -> bool {
    let n = fit.len();
    n > 3 && fit.first().zip(fit.last()).is_some_and(|(a, b)| a.dist(*b) < 1e-9)
}

/// The spans of the spline through `fit` (three or more points), in order.
fn spans(fit: &[Vec3]) -> Vec<Span> {
    let n = fit.len();
    let (Some(&first), Some(&second), Some(&last), Some(&before_last)) = (fit.first(), fit.get(1), fit.last(), fit.get(n.wrapping_sub(2))) else {
        return Vec::new();
    };
    let closed = is_closed(fit);
    let at = |i: isize| -> Vec3 {
        match usize::try_from(i) {
            Ok(i) if i < n => fit.get(i).copied().unwrap_or(last),
            Ok(_) if closed => second,
            Err(_) if closed => before_last,
            // Mirrored end tangents.
            Ok(_) => last * 2.0 - before_last,
            Err(_) => first * 2.0 - second,
        }
    };
    let tj = |a: Vec3, b: Vec3| a.dist(b).sqrt().max(1e-9);
    (0..n.saturating_sub(1))
        .map(|k| {
            let k = k as isize;
            let (p0, p1, p2, p3) = (at(k - 1), at(k), at(k + 1), at(k + 2));
            let t0 = 0.0;
            let t1 = t0 + tj(p0, p1);
            let t2 = t1 + tj(p1, p2);
            let t3 = t2 + tj(p2, p3);
            Span { p: [p0, p1, p2, p3], t: [t0, t1, t2, t3] }
        })
        .collect()
}

/// The polyline of the spline through `fit`: the point itself (one point), the line (two), or
/// [`SPAN_SAMPLES`] points per span after the first point, the last at the last fit point.
pub fn samples(fit: &[Vec3]) -> Vec<Vec3> {
    if fit.len() <= 2 {
        return fit.to_vec();
    }
    let mut out = fit.first().copied().into_iter().collect::<Vec<_>>();
    for Span { p: [p0, p1, p2, p3], t: [t0, t1, t2, t3] } in spans(fit) {
        for s in 1..=SPAN_SAMPLES {
            let t = t1 + (t2 - t1) * s as f64 / SPAN_SAMPLES as f64;
            let a1 = p0 * ((t1 - t) / (t1 - t0)) + p1 * ((t - t0) / (t1 - t0));
            let a2 = p1 * ((t2 - t) / (t2 - t1)) + p2 * ((t - t1) / (t2 - t1));
            let a3 = p2 * ((t3 - t) / (t3 - t2)) + p3 * ((t - t2) / (t3 - t2));
            let b1 = a1 * ((t2 - t) / (t2 - t0)) + a2 * ((t - t0) / (t2 - t0));
            let b2 = a2 * ((t3 - t) / (t3 - t1)) + a3 * ((t - t1) / (t3 - t1));
            out.push(b1 * ((t2 - t) / (t2 - t1)) + b2 * ((t - t1) / (t2 - t1)));
        }
    }
    out
}

/// The spline through `fit` (three or more points) exactly, as one cubic Bézier per span (from
/// fit point to fit point): `P1`, `P1 + m1 h/3`, `P2 - m2 h/3`, `P2` (`h = t2 - t1`, `m` the
/// derivatives in the module notes), its parameter `(t - t1) / h`. Neighbouring spans meet with
/// the same derivative in `t`, so the spans make a C1 cubic B-spline with double interior knots.
/// Empty for fewer than three points (a point or a line); `None` for a spline that does not come
/// out finite.
pub fn beziers(fit: &[Vec3]) -> Option<Vec<[Vec3; 4]>> {
    if fit.len() < 3 {
        return Some(Vec::new());
    }
    let out: Vec<[Vec3; 4]> = spans(fit)
        .into_iter()
        .map(|Span { p: [p0, p1, p2, p3], t: [t0, t1, t2, t3] }| {
            let h = t2 - t1;
            let m1 = (p1 - p0) * (1.0 / (t1 - t0)) - (p2 - p0) * (1.0 / (t2 - t0)) + (p2 - p1) * (1.0 / h);
            let m2 = (p2 - p1) * (1.0 / h) - (p3 - p1) * (1.0 / (t3 - t1)) + (p3 - p2) * (1.0 / (t3 - t2));
            [p1, p1 + m1 * (h / 3.0), p2 - m2 * (h / 3.0), p2]
        })
        .collect();
    out.iter().flatten().all(|p| p.is_finite()).then_some(out)
}

/// How far each fit point's tangent handle reaches per unit of the curve's derivative there: a
/// third of the mean of the knot intervals on either side of it (of the one interval at an open
/// spline's end), so a handle is as long as its span's own control offset where the intervals are
/// equal, and scaling points and handles alike scales the curve alike.
fn handle_units(knots: &[f64], closing: bool) -> Vec<f64> {
    let n = knots.len();
    let count = if closing { n } else { n + 1 };
    (0..count)
        .map(|i| {
            let after = knots.get(i).copied();
            let before = if i > 0 {
                knots.get(i - 1).copied()
            } else if closing {
                knots.last().copied()
            } else {
                None
            };
            match (before, after) {
                (Some(a), Some(b)) => (a + b) / 6.0,
                (Some(a), None) | (None, Some(a)) => a / 3.0,
                (None, None) => 1.0,
            }
        })
        .collect()
}

/// The end of the tangent handle at each fit point of the spline through `fit` (three or more
/// points), where [`handled_beziers`] gives the spline back as it is. A handle runs from its point
/// on along the curve; the one at the last point of an open spline runs back into it. A closed
/// spline has no handle for its last point, which is its first. Where the curve stands still at a
/// point its handle is a hair long, towards the next point. `None` for fewer points and for a
/// spline that is not finite.
pub fn tangent_handles(fit: &[Vec3]) -> Option<Vec<Vec3>> {
    let pieces = beziers(fit).filter(|p| !p.is_empty())?;
    let knots: Vec<f64> = spans(fit).iter().map(|s| s.t[2] - s.t[1]).collect();
    let units = handle_units(&knots, is_closed(fit));
    let mut out = Vec::with_capacity(units.len());
    for (i, unit) in units.iter().enumerate() {
        let (at, arm) = match (pieces.get(i), knots.get(i)) {
            (Some(p), Some(h)) => (p[0], (p[1] - p[0]) * (unit / h * 3.0)),
            _ => {
                let (p, h) = (pieces.last()?, knots.last()?);
                (p[3], (p[2] - p[3]) * (unit / h * 3.0))
            }
        };
        let end = at + arm;
        let end = if end.dist(at) > 1e-9 {
            end
        } else {
            let next = if i + 1 < fit.len() { *fit.get(i + 1)? } else { *fit.get(i.checked_sub(1)?)? };
            at + (next - at) * (1e-6 / next.dist(at).max(1e-9))
        };
        out.push(end);
    }
    out.iter().all(|p| p.is_finite()).then_some(out)
}

/// The spline through `fit` (three or more points) that leaves each of them along its tangent
/// handle, whose end `handles` gives ([`tangent_handles`]), as one cubic Bézier per span with the
/// knot intervals of [`beziers`]: the spans on either side of a fit point share its derivative, so
/// the spline is C1 however the handles are turned. One handle fewer than points closes the
/// spline smoothly: its last point takes the first one's. `None` for another count, and for a
/// spline that does not come out finite.
pub fn handled_beziers(fit: &[Vec3], handles: &[Vec3]) -> Option<Vec<[Vec3; 4]>> {
    let closing = handles.len() + 1 == fit.len();
    if fit.len() < 3 || !(closing || handles.len() == fit.len()) {
        return None;
    }
    let knots: Vec<f64> = spans(fit).iter().map(|s| s.t[2] - s.t[1]).collect();
    let units = handle_units(&knots, closing);
    let last = fit.len() - 1;
    // The derivative at each fit point, over three.
    let thirds: Vec<Vec3> = handles
        .iter()
        .zip(fit)
        .zip(&units)
        .enumerate()
        .map(|(i, ((handle, at), unit))| if i == last { (*at - *handle) * (1.0 / (3.0 * unit)) } else { (*handle - *at) * (1.0 / (3.0 * unit)) })
        .collect();
    let mut out = Vec::with_capacity(last);
    for (i, h) in knots.iter().enumerate() {
        let (a, b) = (*fit.get(i)?, *fit.get(i + 1)?);
        let (leaves, arrives) = (*thirds.get(i)?, *thirds.get(i + 1).or(thirds.first())?);
        out.push([a, a + leaves * *h, b - arrives * *h, b]);
    }
    out.iter().flatten().all(|p| p.is_finite()).then_some(out)
}

/// The polyline of the spline's cubic `pieces` ([`handled_beziers`]): the first point, then
/// [`SPAN_SAMPLES`] points per span, the last of each on its fit point.
pub fn piece_samples(pieces: &[[Vec3; 4]]) -> Vec<Vec3> {
    let mut out: Vec<Vec3> = pieces.first().map(|p| p[0]).into_iter().collect();
    for [a, b, c, d] in pieces {
        for s in 1..SPAN_SAMPLES {
            let t = s as f64 / SPAN_SAMPLES as f64;
            let u = 1.0 - t;
            out.push(*a * (u * u * u) + *b * (3.0 * u * u * t) + *c * (3.0 * u * t * t) + *d * (t * t * t));
        }
        out.push(*d);
    }
    out
}

/// The spline's cubic pieces ([`beziers`], [`handled_beziers`]) through `fit` as the control
/// points and knots of the one cubic B-spline they make: three knots at each joint, and each
/// span's knot interval between them. `None` for no pieces.
pub fn joined(pieces: &[[Vec3; 4]]) -> Option<(Vec<Vec3>, Vec<f64>)> {
    let mut points = vec![pieces.first()?[0]];
    let mut u = 0.0;
    let mut knots = vec![u; 4];
    for (i, piece) in pieces.iter().enumerate() {
        points.extend(&piece[1..]);
        u += piece[0].dist(piece[3]).sqrt().max(1e-9);
        knots.extend(std::iter::repeat_n(u, if i + 1 == pieces.len() { 4 } else { 3 }));
    }
    Some((points, knots))
}
