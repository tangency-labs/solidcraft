//! Evaluation of portable B-rep edges: lines, circle and ellipse arcs, polynomial and rational
//! splines (a traced intersection whose leader is a spline is that spline, within its tolerance).
//! Records' curves are unbounded: every curve here is cut to its edge's interval, so `domain` and
//! `breaks` are the edge's.

// Moved from SolidCraft's `crates/geom/src/hlr` as it was, so the move reads line for line against
// it: the pedantic restyling these would ask for waits for a change of its own. A comparison that
// is not true takes the refusing branch, so a NaN is refused too.
#![allow(
    clippy::neg_cmp_op_on_partial_ord,
    clippy::cast_lossless,
    clippy::single_match_else,
    clippy::manual_let_else,
    clippy::semicolon_if_nothing_returned,
    clippy::type_complexity,
    clippy::match_same_arms,
    clippy::items_after_statements,
    clippy::redundant_closure_for_method_calls,
    clippy::nonminimal_bool,
    clippy::option_if_let_else,
    clippy::map_unwrap_or,
    clippy::unnecessary_wraps,
    clippy::doc_markdown
)]

use super::body::Edge;
use super::vec::V3;
use super::CurveAccuracy;
use super::HlrError;
use crate::eval::{Curve, Frame};
use crate::eval::{CurveEval, SurfaceEval};
use crate::math::det;
use crate::math::Vec3;

/// A bounded 3D curve, in a form the hidden-line pass (and Arrange) can walk.
#[derive(Clone, Debug)]
pub enum C3 {
    /// The segment from `a` (t = 0) to `b` (t = 1).
    Line {
        /// The start.
        a: Vec3,
        /// The end.
        b: Vec3,
    },
    /// origin + x*rx*cos(t) + y*ry*sin(t), t in `range`.
    Arc {
        /// The centre.
        o: Vec3,
        /// The unit direction of the first radius.
        x: Vec3,
        /// The unit direction of the second radius.
        y: Vec3,
        /// The two radii (equal for a circle).
        r: [f64; 2],
        /// The angle span, in radians.
        range: [f64; 2],
    },
    /// Homogeneous control points `[x*w, y*w, z*w, w]` (w = 1 for polynomial splines), and the
    /// same curve as Bézier pieces (each piece's parameter span and control points; empty when
    /// it could not be split).
    Spline {
        /// The polynomial degree.
        degree: usize,
        /// The knot vector.
        knots: Vec<f64>,
        /// The homogeneous control points.
        points: Vec<[f64; 4]>,
        /// The Bézier pieces: each one's parameter span and control points.
        pieces: Vec<([f64; 2], Vec<[f64; 4]>)>,
    },
    /// Straight pieces through the points; point `i` is at t = `i`.
    Polyline(Vec<Vec3>),
}

pub(crate) fn v3(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

pub(crate) fn frame_axes(f: &Frame) -> (Vec3, Vec3, Vec3) {
    let (x, y) = (v3(f.x_axis), v3(f.y_axis));
    (v3(f.origin), x, y)
}

/// Whether every sample of `c`, a few to each of its breaks, lies within `tolerance` of both
/// `surfaces`.
fn on_both_surfaces(c: &C3, surfaces: &[Box<crate::eval::Surface>; 2], tolerance: f64) -> bool {
    /// Most samples checked; a longer curve's are spread evenly over it.
    const MAX_SAMPLES: usize = 512;
    let [Ok(a), Ok(b)] = [
        SurfaceEval::new(&surfaces[0]),
        SurfaceEval::new(&surfaces[1]),
    ] else {
        return false;
    };
    let breaks = c.breaks();
    let samples: Vec<f64> = breaks
        .windows(2)
        .filter_map(|w| match *w {
            [a, b] => Some((a, b)),
            _ => None,
        })
        .flat_map(|(a, b)| (0..4).map(move |i| a + (b - a) * f64::from(i) / 4.0))
        .chain(breaks.last().copied())
        .collect();
    let stride = (samples.len() / MAX_SAMPLES).max(1);
    samples.iter().step_by(stride).all(|t| {
        let p = c.at(*t);
        // A plane's `project` answers with the foot of a point however far off, so the distance
        // is measured here.
        let on = |s: &SurfaceEval| {
            s.project(p, None, tolerance)
                .and_then(|uv| s.point(uv))
                .is_some_and(|q| q.dist(p) <= tolerance)
        };
        p.is_finite() && on(&a) && on(&b)
    })
}

impl C3 {
    /// An estimate of the heap the curve owns: a spline's knots, control points and Bézier
    /// pieces, a polyline's points.
    pub(crate) fn heap_bytes(&self) -> usize {
        use std::mem::size_of;
        match self {
            C3::Line { .. } | C3::Arc { .. } => 0,
            C3::Spline {
                knots,
                points,
                pieces,
                ..
            } => {
                knots.capacity() * size_of::<f64>()
                    + points.capacity() * size_of::<[f64; 4]>()
                    + pieces.capacity() * size_of::<([f64; 2], Vec<[f64; 4]>)>()
                    + pieces
                        .iter()
                        .map(|(_, p)| p.capacity() * size_of::<[f64; 4]>())
                        .sum::<usize>()
            }
            C3::Polyline(points) => points.capacity() * size_of::<Vec3>(),
        }
    }
}

impl C3 {
    /// The bounded curve of an edge. A line, circle or ellipse with a NURBS form has its bounds
    /// on the form ([`Edge::parameters`]): a line's ends are evaluated there, a conic's angles come
    /// from [`solidcore_ops::label::edge_curve_interval`].
    pub fn of_edge(e: &Edge) -> Result<(C3, CurveAccuracy), HlrError> {
        let exact = |c: C3| (c, CurveAccuracy::Analytic);
        match (&e.curve, &e.nurbs) {
            (
                Curve::SurfaceIntersection {
                    surfaces,
                    leader,
                    tolerance,
                },
                form,
            ) => {
                // Procedural: traced on demand from its leader. A spline to follow (its form, or
                // the leader itself) is a fitted curve, good to the record's tolerance; a polyline
                // leader carries no such curve.
                let fitted = match (form, leader.as_ref()) {
                    (Some(n @ (Curve::Spline { .. } | Curve::RationalSpline { .. })), _)
                    | (None, n @ Curve::Spline { .. }) => n,
                    _ => return Err(HlrError::Unsupported("surface intersection curve")),
                };
                let c = C3::bounded(fitted, e.interval)?;
                // What is drawn is that spline: it has to lie on both surfaces, or the tolerance
                // the record claims says nothing and the drawing would show a wrong line.
                if !on_both_surfaces(&c, surfaces, *tolerance) {
                    return Err(HlrError::Unsupported("surface intersection curve"));
                }
                Ok((
                    c,
                    CurveAccuracy::Bounded {
                        max_deviation_mm: *tolerance,
                    },
                ))
            }
            (Curve::Line { .. }, Some(form)) => {
                let eval = CurveEval::new(form).map_err(|_| HlrError::Invalid("edge form"))?;
                let end = |t: f64| {
                    eval.point(t)
                        .filter(|p| p.is_finite())
                        .ok_or(HlrError::Invalid("edge form"))
                };
                Ok(exact(C3::Line {
                    a: end(e.interval[0])?,
                    b: end(e.interval[1])?,
                }))
            }
            (Curve::Circle { .. } | Curve::Ellipse { .. }, _) => {
                let angles =
                    crate::eval::label::curve_interval(&e.curve, e.nurbs.as_ref(), e.interval)
                        .ok_or(HlrError::Invalid("edge form"))?;
                Ok(exact(C3::bounded(&e.curve, angles)?))
            }
            (curve, _) => Ok(exact(C3::bounded(curve, e.interval)?)),
        }
    }

    /// `c` between the parameters `t` on its own parameter (a line then runs over [0, 1], a
    /// polyline over [0, its segments]).
    pub fn bounded(c: &Curve, t: [f64; 2]) -> Result<C3, HlrError> {
        if !(t[0].is_finite() && t[1].is_finite() && t[0] < t[1]) {
            return Err(HlrError::Invalid("curve interval"));
        }
        Ok(match c {
            Curve::Line { start, end } => {
                let (a, d) = (v3(*start), v3(*end) - v3(*start));
                let (p, q) = (a + d * t[0], a + d * t[1]);
                if !(p.is_finite() && q.is_finite()) {
                    return Err(HlrError::Invalid("curve interval"));
                }
                C3::Line { a: p, b: q }
            }
            Curve::Circle { frame, radius } => {
                let (o, x, y) = frame_axes(frame);
                C3::Arc {
                    o,
                    x,
                    y,
                    r: [*radius, *radius],
                    range: t,
                }
            }
            Curve::Ellipse { frame, radii } => {
                let (o, x, y) = frame_axes(frame);
                C3::Arc {
                    o,
                    x,
                    y,
                    r: *radii,
                    range: t,
                }
            }
            Curve::Polyline { points } => C3::Polyline(polyline_part(points, t)?),
            Curve::Spline { knots, points } => part(
                knots,
                points.iter().map(|p| [p[0], p[1], p[2], 1.]).collect(),
                t,
            )?,
            Curve::RationalSpline { knots, homogeneous } => part(knots, homogeneous.clone(), t)?,
            Curve::SurfaceIntersection { .. } => {
                return Err(HlrError::Unsupported("surface intersection curve"))
            }
        })
    }

    /// The curve under a placement: `point` maps positions, `direction` directions (a rigid motion,
    /// which keeps the arcs' parameter and a spline's weights).
    pub fn placed(
        &self,
        point: &dyn Fn(Vec3) -> Vec3,
        direction: &dyn Fn(Vec3) -> Vec3,
    ) -> Result<C3, HlrError> {
        Ok(match self {
            C3::Line { a, b } => C3::Line {
                a: point(*a),
                b: point(*b),
            },
            C3::Arc { o, x, y, r, range } => C3::Arc {
                o: point(*o),
                x: direction(*x),
                y: direction(*y),
                r: *r,
                range: *range,
            },
            C3::Polyline(p) => C3::Polyline(p.iter().map(|q| point(*q)).collect()),
            C3::Spline { knots, points, .. } => {
                let moved = points.iter().map(|h| {
                    let q = point(Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]));
                    [q.x * h[3], q.y * h[3], q.z * h[3], h[3]]
                });
                spline(knots, moved.collect())?
            }
        })
    }

    /// The parameter span the curve runs over.
    pub fn domain(&self) -> [f64; 2] {
        match self {
            C3::Line { .. } => [0., 1.],
            C3::Arc { range, .. } => *range,
            C3::Spline {
                degree,
                knots,
                points,
                ..
            } => [
                knots.get(*degree).copied().unwrap_or(0.),
                knots.get(points.len()).copied().unwrap_or(1.),
            ],
            C3::Polyline(p) => [0., p.len().saturating_sub(1) as f64],
        }
    }

    /// The point at parameter `t`.
    pub fn at(&self, t: f64) -> Vec3 {
        match self {
            C3::Line { a, b } => *a + (*b - *a) * t,
            C3::Arc { o, x, y, r, .. } => {
                // One argument reduction for both: the same bits as `cos` and `sin` apart.
                let (sin, cos) = det::sin_cos(t);
                *o + *x * (r[0] * cos) + *y * (r[1] * sin)
            }
            C3::Spline {
                degree,
                knots,
                points,
                ..
            } => de_boor(*degree, knots, points, t),
            C3::Polyline(p) => {
                let n = p.len();
                if n == 0 {
                    return Vec3::ZERO;
                }
                let t = super::vec::clamp_to(t, 0., (n - 1) as f64);
                let i = (t.floor() as usize).min(n.saturating_sub(2));
                match (p.get(i), p.get(i + 1)) {
                    (Some(a), Some(b)) => a.lerp(*b, t - i as f64),
                    (Some(a), None) => *a,
                    _ => Vec3::ZERO,
                }
            }
        }
    }

    /// First derivative by a central difference scaled to the domain.
    pub fn d1(&self, t: f64) -> Vec3 {
        match self {
            C3::Line { a, b } => *b - *a,
            C3::Arc { x, y, r, .. } => {
                let (sin, cos) = det::sin_cos(t);
                *x * (-r[0] * sin) + *y * (r[1] * cos)
            }
            _ => {
                let [t0, t1] = self.domain();
                let h = (t1 - t0) * 1e-6;
                let (a, b) = ((t - h).max(t0), (t + h).min(t1));
                if b - a <= 0. {
                    Vec3::ZERO
                } else {
                    (self.at(b) - self.at(a)) / (b - a)
                }
            }
        }
    }

    /// Parameters that split the curve into pieces each turning at most `max_turn` radians or
    /// spanning at most a quarter of the domain, plus all interior knots.
    pub fn breaks(&self) -> Vec<f64> {
        let [t0, t1] = self.domain();
        let mut out = vec![t0, t1];
        match self {
            C3::Spline { knots, .. } => {
                out.extend(knots.iter().copied().filter(|k| *k > t0 && *k < t1))
            }
            C3::Polyline(p) => out.extend((1..p.len().saturating_sub(1)).map(|i| i as f64)),
            C3::Arc { .. } => {
                let n = ((t1 - t0) / (std::f64::consts::PI / 8.)).ceil().max(1.) as usize;
                out.extend((1..n).map(|i| t0 + (t1 - t0) * i as f64 / n as f64));
            }
            C3::Line { .. } => {}
        }
        out.sort_by(f64::total_cmp);
        // Only equal knots merge: a span narrower than rounding can still carry a whole arc.
        out.dedup();
        out
    }
}

pub(crate) fn spline(knots: &[f64], points: Vec<[f64; 4]>) -> Result<C3, HlrError> {
    let degree = knots
        .len()
        .checked_sub(points.len() + 1)
        .ok_or(HlrError::Unsupported("spline knot count"))?;
    if degree == 0 || degree > crate::eval::MAX_SPLINE_DEGREE || points.is_empty() {
        return Err(HlrError::Unsupported("spline degree"));
    }
    let pieces = bezier_pieces(degree, knots, &points);
    Ok(C3::Spline {
        degree,
        knots: knots.to_vec(),
        points,
        pieces,
    })
}

/// The polyline's points between the parameters `t` (segment i spans [i, i + 1]).
fn polyline_part(points: &[[f64; 3]], t: [f64; 2]) -> Result<Vec<Vec3>, HlrError> {
    let last = points.len().saturating_sub(1) as f64;
    let t = [
        super::vec::clamp_to(t[0], 0., last),
        super::vec::clamp_to(t[1], 0., last),
    ];
    let at = |x: f64| {
        let i = (x.floor().max(0.) as usize).min(points.len().saturating_sub(2));
        match (points.get(i), points.get(i + 1)) {
            (Some(a), Some(b)) => Ok(v3(*a).lerp(v3(*b), x - i as f64)),
            _ => Err(HlrError::Invalid("polyline")),
        }
    };
    let inner = (t[0].floor() as i64 + 1..t[1].ceil() as i64)
        .filter_map(|i| usize::try_from(i).ok())
        .filter_map(|i| points.get(i).copied())
        .map(v3);
    Ok(std::iter::once(at(t[0])?)
        .chain(inner)
        .chain(std::iter::once(at(t[1])?))
        .collect())
}

/// The spline's part between the parameters `t`, itself a clamped spline on them: the whole
/// spline as it stands when `t` is its whole active interval.
fn part(knots: &[f64], points: Vec<[f64; 4]>, t: [f64; 2]) -> Result<C3, HlrError> {
    let refused = HlrError::Unsupported("spline edge interval");
    let p = knots
        .len()
        .checked_sub(points.len() + 1)
        .ok_or(HlrError::Unsupported("spline knot count"))?;
    let (Some(&lo), Some(&hi)) = (knots.get(p), knots.get(points.len())) else {
        return Err(HlrError::Unsupported("spline knot count"));
    };
    if t[0] <= lo && hi <= t[1] {
        return spline(knots, points);
    }
    let t = [t[0].max(lo), t[1].min(hi)];
    if !(t[0] < t[1]) {
        return Err(refused);
    }
    // The kernel's segment extraction: a clamped spline on exactly `t`.
    let Some((cut, net)) = super::spline::segment(p, knots, &points, t[0], t[1]) else {
        return Err(refused);
    };
    spline(&cut, net)
}

/// A spline split into Bézier pieces, each with its span ([`super::spline::pieces`]); empty when
/// it isn't a curve or can't be split.
fn bezier_pieces(_p: usize, knots: &[f64], points: &[[f64; 4]]) -> Vec<([f64; 2], Vec<[f64; 4]>)> {
    super::spline::pieces(knots, points)
}

/// The Bernstein coefficients of the product of two polynomials given by theirs.
fn bernstein_product(a: &[f64], b: &[f64]) -> Vec<f64> {
    use super::spline::binomial;
    let (m, n) = (a.len().saturating_sub(1), b.len().saturating_sub(1));
    (0..=m + n)
        .map(|k| {
            let terms = (k.saturating_sub(n)..=k.min(m)).map(|i| {
                binomial(m, i)
                    * binomial(n, k - i)
                    * a.get(i).copied().unwrap_or(0.)
                    * b.get(k - i).copied().unwrap_or(0.)
            });
            terms.sum::<f64>() / binomial(m + n, k)
        })
        .collect()
}

/// The sign a polynomial in Bernstein form keeps over its interval: +1, -1, 0 when it is zero
/// (to rounding) all along, `None` when that cannot be certified. All coefficients of one sign
/// mean the polynomial has it (their hull holds its graph); otherwise the interval is halved.
fn definite_sign(c: &[f64], depth: u32) -> Option<f64> {
    let scale = c.iter().fold(0f64, |m, x| m.max(x.abs()));
    let eps = 1e-12 * scale;
    if c.iter().all(|x| x.abs() <= eps) {
        return Some(0.);
    }
    if c.iter().all(|x| *x >= -eps) {
        return Some(1.);
    }
    if c.iter().all(|x| *x <= eps) {
        return Some(-1.);
    }
    if depth >= 16 {
        return None;
    }
    // de Casteljau at the middle.
    let (mut left, mut right, mut pts) = (Vec::new(), Vec::new(), c.to_vec());
    while let (Some(&f), Some(&l)) = (pts.first(), pts.last()) {
        left.push(f);
        right.push(l);
        pts = pts
            .windows(2)
            .map(|w| 0.5 * (w.first().copied().unwrap_or(0.) + w.get(1).copied().unwrap_or(0.)))
            .collect();
    }
    right.reverse();
    match (
        definite_sign(&left, depth + 1)?,
        definite_sign(&right, depth + 1)?,
    ) {
        (a, b) if a == b || b == 0. => Some(a),
        (0., b) => Some(b),
        _ => None,
    }
}

impl C3 {
    /// The way a spline's part `r` turns about the centre `o` in the plane of `u` and `v`:
    /// +1 or -1 when its angular speed keeps that sign all along (certified on each Bézier piece
    /// from the Bernstein coefficients of `X Y' - Y X'`, which has the speed's sign as the
    /// weights are positive), 0 when it does not turn, `None` when it turns back or this cannot
    /// be certified: also when no piece holds any of `r` (a spline that couldn't be split has
    /// none), since nothing was checked.
    pub fn turn_sign(&self, r: [f64; 2], o: Vec3, u: Vec3, v: Vec3) -> Option<f64> {
        use super::spline::bezier_segment;
        let C3::Spline { pieces, .. } = self else {
            return None;
        };
        let (mut sign, mut checked) = (0f64, false);
        for (span, ctrl) in pieces {
            let (a, b) = (r[0].max(span[0]), r[1].min(span[1]));
            let len = span[1] - span[0];
            if !(b > a && len > 0.) {
                continue;
            }
            let (fa, fb) = (
                ((a - span[0]) / len).clamp(0., 1.),
                ((b - span[0]) / len).clamp(0., 1.),
            );
            if !(fb > fa) {
                continue;
            }
            let seg = bezier_segment(ctrl, fa, fb)?;
            if seg.iter().any(|q| !(q[3] > 0.)) {
                return None;
            }
            let rel = |q: &[f64; 4]| Vec3::new(q[0], q[1], q[2]) - o * q[3];
            let x: Vec<f64> = seg.iter().map(|q| rel(q).dot(u)).collect();
            let y: Vec<f64> = seg.iter().map(|q| rel(q).dot(v)).collect();
            let p = x.len().saturating_sub(1);
            if p == 0 {
                return None;
            }
            let d = |c: &[f64]| {
                c.windows(2)
                    .map(|w| {
                        p as f64
                            * (w.get(1).copied().unwrap_or(0.) - w.first().copied().unwrap_or(0.))
                    })
                    .collect::<Vec<f64>>()
            };
            let n: Vec<f64> = bernstein_product(&x, &d(&y))
                .iter()
                .zip(bernstein_product(&y, &d(&x)))
                .map(|(a, b)| a - b)
                .collect();
            let s = definite_sign(&n, 0)?;
            checked = true;
            if s != 0. {
                if sign != 0. && s != sign {
                    return None;
                }
                sign = s;
            }
        }
        checked.then_some(sign)
    }

    /// Points whose hull holds the spline's part `r`: the projected control points of its
    /// Bézier pieces cut to `r` (de Casteljau). They close in on the curve as `r` shrinks.
    /// `None` for other curves, or when a weight is not positive.
    pub fn hull(&self, r: [f64; 2]) -> Option<Vec<Vec3>> {
        use super::spline::bezier_segment;
        let C3::Spline { pieces, .. } = self else {
            return None;
        };
        let mut out = Vec::new();
        // The pieces run in parameter order: start at the first one that can reach past r[0]
        // and stop after r[1], so a part costs its own pieces, not the whole curve's.
        let first = pieces.partition_point(|(span, _)| span[1] <= r[0]);
        for (span, ctrl) in pieces.get(first..).unwrap_or_default() {
            if span[0] >= r[1] {
                break;
            }
            let (a, b) = (r[0].max(span[0]), r[1].min(span[1]));
            let len = span[1] - span[0];
            if !(b > a && len > 0.) {
                continue;
            }
            let (fa, fb) = (
                ((a - span[0]) / len).clamp(0., 1.),
                ((b - span[0]) / len).clamp(0., 1.),
            );
            if !(fb > fa) {
                continue;
            }
            for q in bezier_segment(ctrl, fa, fb)? {
                if !(q[3] > 0.) {
                    return None;
                }
                out.push(super::spline::project(&q)?);
            }
        }
        (!out.is_empty()).then_some(out)
    }
}

/// De Boor evaluation of a (rational) B-spline at `t`, clamped to the active domain.
pub(crate) fn de_boor(p: usize, knots: &[f64], ctrl: &[[f64; 4]], t: f64) -> Vec3 {
    let n = ctrl.len();
    let (Some(&lo), Some(&hi)) = (knots.get(p), knots.get(n)) else {
        return Vec3::ZERO;
    };
    let t = super::vec::clamp_to(t, lo, hi);
    // Span k with knots[k] <= t < knots[k+1], last nonempty span at the end: the knots are
    // in order (Brep::validate), so the knots after p that are at most t come first.
    let k = p + knots
        .get(p + 1..n)
        .map_or(0, |after| after.partition_point(|u| *u <= t));
    let mut stack = [[0.; 4]; 32];
    let mut heap = Vec::new();
    let d: &mut [[f64; 4]] = match stack.get_mut(..=p) {
        Some(slice) => {
            for (j, slot) in slice.iter_mut().enumerate() {
                *slot = ctrl.get(j + k - p).copied().unwrap_or([0.; 4]);
            }
            slice
        }
        None => {
            heap.extend((0..=p).map(|j| ctrl.get(j + k - p).copied().unwrap_or([0.; 4])));
            &mut heap
        }
    };
    for r in 1..=p {
        for j in (r..=p).rev() {
            let (a, b) = (
                knots.get(j + k - p).copied().unwrap_or(0.),
                knots.get(j + 1 + k - r).copied().unwrap_or(0.),
            );
            let alpha = if b - a == 0. { 0. } else { (t - a) / (b - a) };
            let (prev, cur) = (
                d.get(j - 1).copied().unwrap_or([0.; 4]),
                d.get(j).copied().unwrap_or([0.; 4]),
            );
            if let Some(slot) = d.get_mut(j) {
                for c in 0..4 {
                    super::vec::set(
                        slot,
                        c,
                        (1. - alpha) * super::vec::at(prev, c) + alpha * super::vec::at(cur, c),
                    );
                }
            }
        }
    }
    let h = d.get(p).copied().unwrap_or([0.; 4]);
    if h[3] == 0. {
        Vec3::ZERO
    } else {
        Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3])
    }
}

/// The circle a curve lies on, if it is one: centre, unit normal, radius. Checked at many
/// parameters against `tol` (relative to the radius), so rational circle splines are recognised.
pub(crate) fn as_circle(c: &C3, tol: f64) -> Option<(Vec3, Vec3, f64)> {
    match c {
        C3::Arc { o, x, y, r, .. } if (r[0] - r[1]).abs() <= tol * r[0] => {
            Some((*o, x.cross(*y).normalized()?, r[0]))
        }
        C3::Spline { degree, points, .. } => {
            let [t0, t1] = c.domain();
            let at = |f: f64| c.at(t0 + (t1 - t0) * f);
            let (a, b, m) = (at(0.), at(1.), at(0.5));
            // Circumcentre of a, m and a third point (b may equal a for a full circle).
            let third = if a.dist(b) < 1e-9 * (1. + a.len()) {
                at(0.25)
            } else {
                b
            };
            let (u, v) = (m - a, third - a);
            let n = u.cross(v);
            let n2 = n.len2();
            if n2 <= 1e-24 {
                return None;
            }
            let centre = a + (v * u.len2() - u * v.len2()).cross(n) * (1. / (2. * n2));
            let normal = n.normalized()?;
            let r = centre.dist(a);
            // On one knot span of a (rational) spline of degree p, f = w^2 (|P - c|^2 - r^2) is
            // a polynomial of degree 2p. At 2p + 3 Chebyshev points of the span it is at most
            // w_max^2 2 r d (d the largest distance from the circle there), so everywhere at most
            // 4 times that (their Lebesgue constant is below 4), and as w >= w_min the distance
            // anywhere is at most 4 (w_max / w_min)^2 d: weights near zero cannot hide a swerve.
            let weights = points.iter().map(|h| h[3]);
            let (w_min, w_max) =
                weights.fold((f64::MAX, f64::MIN), |(lo, hi), w| (lo.min(w), hi.max(w)));
            if !(w_min > 0. && w_max.is_finite()) {
                return None;
            }
            let off = |p: Vec3| {
                (p.dist(centre) - r)
                    .abs()
                    .max((p - centre).dot(normal).abs())
            };
            let n = (2 * degree + 3).max(9);
            let mut d = 0f64;
            for w in c.breaks().windows(2) {
                let (Some(&s0), Some(&s1)) = (w.first(), w.get(1)) else {
                    continue;
                };
                let (mid, half) = (0.5 * (s0 + s1), 0.5 * (s1 - s0));
                d = d.max(off(c.at(s0))).max(off(c.at(s1)));
                for k in 0..n {
                    d = d.max(off(c.at(mid
                        + half
                            * det::cos(
                                std::f64::consts::PI * (2 * k + 1) as f64 / (2 * n) as f64,
                            ))));
                }
            }
            // Relative to the curve's own size when that is smaller than the radius: a nearly
            // straight curve fits a huge circle, whose radius says nothing about the error.
            let pts: Vec<Vec3> = points
                .iter()
                .filter(|h| h[3] != 0.)
                .map(|h| Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]))
                .collect();
            let size = pts
                .iter()
                .skip(1)
                .fold(pts.first().map(|p| (*p, *p)), |acc, p| {
                    acc.map(|(lo, hi)| (lo.min(*p), hi.max(*p)))
                });
            let size = size.map_or(r, |(lo, hi)| (hi - lo).len());
            (4. * det::powi(w_max / w_min, 2) * d <= tol * r.min(size))
                .then_some((centre, normal, r))
        }
        _ => None,
    }
}
