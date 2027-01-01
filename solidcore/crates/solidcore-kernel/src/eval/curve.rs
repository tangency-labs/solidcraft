//! Points of curves in their own parameters, their tangents and curvature vectors. A
//! `surface_intersection` is the point of both surfaces in the plane through its leader's
//! point normal to the leader there, found by Newton's method on the three planes.

#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing tests

use super::geometry::Curve;
use super::normal_section::normal_section;
use super::spline::{EvalCurve, MAX_SPLINE_DEGREE};
use super::vec::{v3, VecExt};
use super::{Axes, EvalError, SurfaceEval};
use crate::math::det;
use crate::math::Vec3;
use std::f64::consts::{PI, TAU};

/// Newton steps of one intersection point.
const MAX_NEWTON: usize = 64;

fn unsupported(what: impl std::fmt::Display) -> EvalError {
    EvalError::Unsupported(what.to_string())
}

/// A curve ready to evaluate.
#[derive(Clone, Debug, PartialEq)]
pub enum CurveEval {
    /// `start + t (end - start)`.
    Line {
        /// The point at t = 0.
        start: Vec3,
        /// The point at t = 1.
        end: Vec3,
    },
    /// A circle or an ellipse.
    Conic {
        /// The frame.
        axes: Axes,
        /// The radii along x and y.
        radii: [f64; 2],
    },
    /// Straight segments, segment i over t in [i, i + 1].
    Polyline(Vec<Vec3>),
    /// A B-spline or NURBS.
    Spline(EvalCurve),
    /// The intersection of two surfaces.
    Intersection(Box<Intersection>),
}

/// A curve's differential geometry at one parameter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CurveJet {
    /// The point.
    pub point: Vec3,
    /// The unit tangent, along the curve's parameter.
    pub tangent: Vec3,
    /// The curvature vector `κ N`, 1/mm: towards the centre of curvature, its length the
    /// curvature; zero where the curve is straight.
    pub curvature: Vec3,
}

impl CurveJet {
    fn is_finite(&self) -> bool {
        self.point.is_finite() && self.tangent.is_finite() && self.curvature.is_finite()
    }
}

/// A `surface_intersection` ready to evaluate.
#[derive(Clone, Debug, PartialEq)]
pub struct Intersection {
    surfaces: [SurfaceEval; 2],
    leader: CurveEval,
}

impl CurveEval {
    /// The evaluator of `c`.
    pub fn new(c: &Curve) -> Result<Self, EvalError> {
        Ok(match c {
            Curve::Line { start, end } => CurveEval::Line {
                start: v3(*start),
                end: v3(*end),
            },
            Curve::Circle { frame, radius } => CurveEval::Conic {
                axes: Axes::new(frame),
                radii: [*radius; 2],
            },
            Curve::Ellipse { frame, radii } => CurveEval::Conic {
                axes: Axes::new(frame),
                radii: *radii,
            },
            Curve::Polyline { points } => {
                CurveEval::Polyline(points.iter().copied().map(v3).collect())
            }
            Curve::Spline { knots, points } => spline(
                knots,
                points.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect(),
            )?,
            Curve::RationalSpline { knots, homogeneous } => spline(knots, homogeneous.clone())?,
            Curve::SurfaceIntersection {
                surfaces, leader, ..
            } => {
                // The leader's kind is decided on the record, before descending into it: an
                // intersection nested in a leader is refused here, however deep the nest.
                if !matches!(
                    **leader,
                    Curve::Polyline { .. } | Curve::Spline { .. } | Curve::RationalSpline { .. }
                ) {
                    return Err(EvalError::Invalid("intersection leader".into()));
                }
                let leader = CurveEval::new(leader)?;
                CurveEval::Intersection(Box::new(Intersection {
                    surfaces: [
                        SurfaceEval::new(&surfaces[0])?,
                        SurfaceEval::new(&surfaces[1])?,
                    ],
                    leader,
                }))
            }
        })
    }

    /// The point at `t`.
    pub fn point(&self, t: f64) -> Option<Vec3> {
        if !t.is_finite() {
            return None;
        }
        match self {
            CurveEval::Line { start, end } => Some(*start + (*end - *start) * t),
            CurveEval::Conic { axes: a, radii } => {
                let (s, c) = det::sin_cos(t);
                Some(a.o + a.x * (radii[0] * c) + a.y * (radii[1] * s))
            }
            CurveEval::Polyline(_) | CurveEval::Spline(_) => self.leader(t).map(|d| d.0),
            CurveEval::Intersection(x) => x.point(t),
        }
    }

    /// Point and derivative of a polyline (truck's: the segment from ⌊t⌋, the last one at the
    /// end) or a spline.
    /// The point and first derivative at `t`; `None` for a traced intersection (its tangent
    /// is not held).
    pub fn derivs(&self, t: f64) -> Option<(Vec3, Vec3)> {
        if !t.is_finite() {
            return None;
        }
        match self {
            CurveEval::Line { start, end } => Some((*start + (*end - *start) * t, *end - *start)),
            CurveEval::Conic { axes: a, radii } => {
                let (s, c) = det::sin_cos(t);
                Some((
                    a.o + a.x * (radii[0] * c) + a.y * (radii[1] * s),
                    a.y * (radii[1] * c) - a.x * (radii[0] * s),
                ))
            }
            CurveEval::Polyline(_) | CurveEval::Spline(_) => self.leader(t),
            CurveEval::Intersection(_) => None,
        }
    }

    /// Position and derivative in the original record parameter, including a
    /// traced intersection whose parameter is set by its leader's normal plane.
    pub fn parameter_derivs(&self, t: f64) -> Option<(Vec3, Vec3)> {
        if let Self::Intersection(intersection) = self {
            return intersection.parameter_derivs(t);
        }
        self.derivs(t)
    }

    /// Position and derivative at a fraction of an oriented record interval.
    pub fn interval_derivs(&self, [a, b]: [f64; 2], fraction: f64) -> Option<(Vec3, Vec3)> {
        let span = b - a;
        if !a.is_finite() || !b.is_finite() || span == 0.0 || !(0.0..=1.0).contains(&fraction) {
            return None;
        }
        let (point, derivative) = self.parameter_derivs(a * (1.0 - fraction) + b * fraction)?;
        let tangent = derivative * span;
        (point.is_finite() && tangent.is_finite()).then_some((point, tangent))
    }

    /// The point, unit tangent and curvature vector at `t` ([`CurveJet`]), exactly: from the
    /// record's first two derivatives on a line, conic or spline (in closed form, or the basis
    /// functions' own, weights divided out), straight on each segment of a polyline; on a traced
    /// intersection from both surfaces' normal curvatures along its tangent
    /// ([`Intersection::jet`]). `None` where the tangent vanishes, the two surfaces are tangent,
    /// or a value is not finite.
    pub fn jet(&self, t: f64) -> Option<CurveJet> {
        self.jet_from(t, false)
    }

    /// [`CurveEval::jet`] from the side of `t` named where `t` is a spline's knot: with `below`,
    /// that of the span that ends there (the curve arriving at `t`, for a piece of it that ends
    /// there), else of the span that starts there. A spline need not bend alike on the two.
    pub fn jet_from(&self, t: f64, below: bool) -> Option<CurveJet> {
        if !t.is_finite() {
            return None;
        }
        let (point, d1, d2) = match self {
            CurveEval::Line { start, end } => {
                (*start + (*end - *start) * t, *end - *start, Vec3::ZERO)
            }
            CurveEval::Conic { axes: a, radii } => {
                let (s, c) = det::sin_cos(t);
                let (x, y) = (a.x * (radii[0] * c), a.y * (radii[1] * s));
                (
                    a.o + x + y,
                    a.y * (radii[1] * c) - a.x * (radii[0] * s),
                    -(x + y),
                )
            }
            CurveEval::Polyline(_) => {
                let (p, d) = self.leader(t)?;
                (p, d, Vec3::ZERO)
            }
            CurveEval::Spline(c) => match c.derivatives_from(t, 2, below)?.as_slice() {
                [p, d1, d2] => (*p, *d1, *d2),
                _ => return None,
            },
            CurveEval::Intersection(x) => return x.jet(t),
        };
        let speed2 = d1.len2();
        if !(speed2 > 0.0) {
            return None;
        }
        let tangent = d1 * (1.0 / speed2.sqrt());
        // κ N = (r'' − (r''·T) T) / |r'|²: the part of the acceleration across the curve.
        let curvature = (d2 - tangent * d2.dot(tangent)) * (1.0 / speed2);
        let jet = CurveJet {
            point,
            tangent,
            curvature,
        };
        jet.is_finite().then_some(jet)
    }

    /// The point and the derivatives up to `order` at `t` (element `k` the `k`-th), in the
    /// curve's own parameter, exactly: a line's `end − start` then zeros; a conic's
    /// `x rₓ cos⁽ᵏ⁾t + y r_y sin⁽ᵏ⁾t`, each derivative turning `(cos, sin)` into `(−sin, cos)`; a
    /// spline's from its basis functions ([`EvalCurve::derivatives`], weights divided out); a
    /// polyline's segment, straight (zeros past the first). A traced intersection gives its
    /// first derivative only, so `None` past order 1. `None` too above
    /// [`super::spline::MAX_PARTIAL_ORDER`] or where a value is not finite. Where `t` is a
    /// spline's knot, `below` takes the span that ends there (the curve arriving at `t`, for a
    /// piece of it that ends there), else the one that starts there.
    #[must_use]
    pub fn derivatives(&self, t: f64, order: usize, below: bool) -> Option<Vec<Vec3>> {
        if !t.is_finite() || order > super::spline::MAX_PARTIAL_ORDER {
            return None;
        }
        let padded = |head: [Vec3; 2]| -> Vec<Vec3> {
            head.into_iter()
                .chain(std::iter::repeat(Vec3::ZERO))
                .take(order + 1)
                .collect()
        };
        let d = match self {
            CurveEval::Line { start, end } => padded([*start + (*end - *start) * t, *end - *start]),
            CurveEval::Conic { axes: a, radii } => {
                let (s, c) = det::sin_cos(t);
                let mut out = Vec::new();
                let mut wave = (c, s);
                for k in 0..=order {
                    let base = if k == 0 { a.o } else { Vec3::ZERO };
                    out.push(base + a.x * (radii[0] * wave.0) + a.y * (radii[1] * wave.1));
                    wave = (-wave.1, wave.0);
                }
                out
            }
            CurveEval::Polyline(_) => {
                let (p, d) = self.leader(t)?;
                padded([p, d])
            }
            CurveEval::Spline(c) => c.derivatives_from(t, order, below)?,
            CurveEval::Intersection(x) => {
                // The point alone is the traced point, which needs no tangent.
                match order {
                    0 => vec![self.point(t)?],
                    1 => {
                        let (p, d) = x.parameter_derivs(t)?;
                        padded([p, d])
                    }
                    _ => return None,
                }
            }
        };
        (d.len() == order + 1 && d.iter().all(|x| x.is_finite())).then_some(d)
    }

    /// The nearest point of the curve over `[t0, t1]` to `q` and its 3D distance: exact closed
    /// form for lines, circles, and polylines; multi-local-minimum sampling with golden-section
    /// refinement for ellipses, splines, and traced intersections. `None` for non-finite inputs or
    /// when no point on the interval evaluates.
    pub fn closest_point(&self, [t0, t1]: [f64; 2], q: Vec3) -> Option<(f64, Vec3)> {
        if !(t0.is_finite() && t1.is_finite() && q.is_finite()) {
            return None;
        }
        let (lo, hi) = if t0 <= t1 { (t0, t1) } else { (t1, t0) };
        if lo == hi {
            let p = self.point(lo)?;
            let d = p.dist(q);
            return (d.is_finite() && p.is_finite()).then_some((d, p));
        }
        match self {
            CurveEval::Line { start, end } => {
                let a = *start + (*end - *start) * lo;
                let b = *start + (*end - *start) * hi;
                segment_closest(a, b, q)
            }
            CurveEval::Conic { axes, radii }
                if (radii[0] - radii[1]).abs() <= 1e-12 * radii[0].abs().max(1.0)
                    && (axes.x.len2() - 1.0).abs() <= 1e-12
                    && (axes.y.len2() - 1.0).abs() <= 1e-12
                    && axes.x.dot(axes.y).abs() <= 1e-12 =>
            {
                let mut best: Option<(f64, Vec3)> = None;
                let mut consider = |t: f64| {
                    if let Some(p) = self.point(t) {
                        let d = p.dist(q);
                        if d.is_finite() && p.is_finite() && best.is_none_or(|(bd, _)| d < bd) {
                            best = Some((d, p));
                        }
                    }
                };
                consider(lo);
                consider(hi);
                let delta = q - axes.o;
                let (px, py) = (delta.dot(axes.x), delta.dot(axes.y));
                if px != 0.0 || py != 0.0 {
                    let mut theta = det::atan2(py, px);
                    if radii[0] < 0.0 {
                        theta += PI;
                    }
                    let candidate = lo + (theta - lo).rem_euclid(TAU);
                    if candidate <= hi {
                        consider(candidate);
                    }
                }
                best
            }
            CurveEval::Polyline(pts) => {
                let Some(n_seg) = pts.len().checked_sub(1).filter(|&n| n > 0) else {
                    let p = self.point(lo)?;
                    let d = p.dist(q);
                    return (d.is_finite() && p.is_finite()).then_some((d, p));
                };
                let mut best: Option<(f64, Vec3)> = None;
                let mut consider = |cand: Option<(f64, Vec3)>| {
                    if let Some((d, p)) = cand {
                        if best.is_none_or(|(bd, _)| d < bd) {
                            best = Some((d, p));
                        }
                    }
                };
                for t in [lo, hi] {
                    if let Some(p) = self.point(t) {
                        let d = p.dist(q);
                        if d.is_finite() && p.is_finite() {
                            consider(Some((d, p)));
                        }
                    }
                }
                for i in 0..n_seg {
                    let seg_lo = i as f64;
                    let seg_hi = (i + 1) as f64;
                    if seg_hi < lo || seg_lo > hi {
                        continue;
                    }
                    let (Some(&p0), Some(&p1)) = (pts.get(i), pts.get(i + 1)) else {
                        continue;
                    };
                    let u0 = (lo.max(seg_lo) - seg_lo).clamp(0.0, 1.0);
                    let u1 = (hi.min(seg_hi) - seg_lo).clamp(0.0, 1.0);
                    let a = p0 + (p1 - p0) * u0;
                    let b = p0 + (p1 - p0) * u1;
                    consider(segment_closest(a, b, q));
                }
                best
            }
            _ => self.closest_by_refinement(lo, hi, q),
        }
    }

    fn sample_parameters(&self, lo: f64, hi: f64) -> Vec<f64> {
        let mut breaks: Vec<f64> = Vec::new();
        breaks.push(lo);
        let push_knots = |knots: &[f64], breaks: &mut Vec<f64>| {
            for &k in knots {
                if k.is_finite() && k > lo && k < hi && breaks.last().is_none_or(|&prev| k > prev) {
                    breaks.push(k);
                }
            }
        };
        match self {
            CurveEval::Spline(c) => push_knots(c.knots(), &mut breaks),
            CurveEval::Intersection(x) => match &x.leader {
                CurveEval::Spline(c) => push_knots(c.knots(), &mut breaks),
                CurveEval::Polyline(pts) => {
                    for i in 1..pts.len() {
                        let k = i as f64;
                        if k > lo && k < hi && breaks.last().is_none_or(|&prev| k > prev) {
                            breaks.push(k);
                        }
                    }
                }
                _ => {}
            },
            _ => {}
        }
        breaks.push(hi);
        let spans = breaks.len().saturating_sub(1);
        let per_span: usize = match spans {
            0..=1 => 64,
            2 => 32,
            3 => 22,
            4 => 16,
            5 => 13,
            6 => 11,
            7 => 10,
            _ => 8,
        };
        let mut ts: Vec<f64> = Vec::new();
        for pair in breaks.windows(2) {
            let [a, b] = *pair else { continue };
            let step = (b - a) / per_span as f64;
            for j in 0..per_span {
                ts.push(a + step * j as f64);
            }
        }
        ts.push(hi);
        ts
    }

    fn closest_by_refinement(&self, lo: f64, hi: f64, q: Vec3) -> Option<(f64, Vec3)> {
        const STEPS: usize = 50;
        let ts = self.sample_parameters(lo, hi);
        let at = |t: f64| {
            let p = self.point(t)?;
            let d = p.dist(q);
            (d.is_finite() && p.is_finite()).then_some((d, p))
        };
        let mut samples: Vec<Option<f64>> = Vec::new();
        let mut best: Option<(f64, Vec3)> = None;
        for &t in &ts {
            if let Some((d, p)) = at(t) {
                samples.push(Some(d));
                if best.is_none_or(|(bd, _)| d < bd) {
                    best = Some((d, p));
                }
            } else {
                samples.push(None);
            }
        }
        let ratio = 0.5 * (5.0_f64.sqrt() - 1.0);
        for (k, slot) in samples.iter().enumerate() {
            let Some(dk) = *slot else {
                continue;
            };
            let le_prev = k
                .checked_sub(1)
                .and_then(|j| samples.get(j).copied().flatten())
                .is_none_or(|d| dk <= d);
            let le_next = samples
                .get(k + 1)
                .copied()
                .flatten()
                .is_none_or(|d| dk <= d);
            if !(le_prev && le_next) {
                continue;
            }
            let mut a = k
                .checked_sub(1)
                .and_then(|j| ts.get(j).copied())
                .unwrap_or(lo);
            let mut b = ts.get(k + 1).copied().unwrap_or(hi);
            let mut x = b - ratio * (b - a);
            let mut y = a + ratio * (b - a);
            let mut fx = at(x).map_or(f64::INFINITY, |(d, _)| d);
            let mut fy = at(y).map_or(f64::INFINITY, |(d, _)| d);
            for _ in 0..STEPS {
                if fx <= fy {
                    b = y;
                    y = x;
                    fy = fx;
                    x = b - ratio * (b - a);
                    fx = at(x).map_or(f64::INFINITY, |(d, _)| d);
                } else {
                    a = x;
                    x = y;
                    fx = fy;
                    y = a + ratio * (b - a);
                    fy = at(y).map_or(f64::INFINITY, |(d, _)| d);
                }
            }
            for t in [0.5 * (a + b), a, b] {
                if let Some((d, p)) = at(t) {
                    if best.is_none_or(|(bd, _)| d < bd) {
                        best = Some((d, p));
                    }
                }
            }
        }
        best
    }

    fn leader(&self, t: f64) -> Option<(Vec3, Vec3)> {
        match self {
            CurveEval::Polyline(p) => {
                let n = p.len();
                let last = *p.last()?;
                if t <= 0.0 {
                    return Some((*p.first()?, *p.get(1)? - *p.first()?));
                }
                if t + 1.0 >= n as f64 {
                    return Some((last, last - *p.get(n.checked_sub(2)?)?));
                }
                let i = t as usize;
                let (a, b) = (*p.get(i)?, *p.get(i + 1)?);
                Some((a + (b - a) * (t - i as f64), b - a))
            }
            CurveEval::Spline(c) => c.eval(t),
            _ => None,
        }
    }
}

fn segment_closest(a: Vec3, b: Vec3, q: Vec3) -> Option<(f64, Vec3)> {
    let ab = b - a;
    let ab2 = ab.len2();
    let u = if ab2 > 0.0 {
        ((q - a).dot(ab) / ab2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let foot = a + ab * u;
    let d = foot.dist(q);
    (d.is_finite() && foot.is_finite()).then_some((d, foot))
}

fn spline(knots: &[f64], ctrl: Vec<[f64; 4]>) -> Result<CurveEval, EvalError> {
    let degree = knots
        .len()
        .checked_sub(ctrl.len() + 1)
        .ok_or_else(|| EvalError::Invalid("spline degree".into()))?;
    if !(1..=MAX_SPLINE_DEGREE).contains(&degree) {
        return Err(unsupported(format!("a spline curve of degree {degree}")));
    }
    Ok(CurveEval::Spline(EvalCurve::new(
        degree,
        knots.to_vec(),
        ctrl,
    )))
}

impl Intersection {
    fn parameter_derivs(&self, t: f64) -> Option<(Vec3, Vec3)> {
        if !t.is_finite() {
            return None;
        }
        let (lead, first) = self.leader.leader(t)?;
        let point = self.solve(lead, first)?;
        let second = match &self.leader {
            CurveEval::Spline(c) => *c.derivatives(t, 2)?.get(2)?,
            CurveEval::Polyline(_) => Vec3::ZERO,
            _ => return None,
        };
        let mut normals = [Vec3::ZERO; 2];
        for (normal, surface) in normals.iter_mut().zip(&self.surfaces) {
            let [u, v] = surface.project(point, None, f64::INFINITY)?;
            let (_, du, dv) = surface.derivs(u, v)?;
            *normal = du.cross(dv).normalized()?;
        }
        let along = normals[0].cross(normals[1]);
        let denominator = first.dot(along);
        if denominator.abs() <= 1e-12 * first.len() * along.len() {
            return None;
        }
        // Differentiate the leader's normal plane together with both surface constraints.
        let derivative = along * ((first.len2() - second.dot(point - lead)) / denominator);
        (point.is_finite() && derivative.is_finite()).then_some((point, derivative))
    }

    /// The point in the leader's normal plane at `t`, found from the leader's point: a function
    /// of `t` alone, whatever was evaluated before (and so the same on every thread).
    fn point(&self, t: f64) -> Option<Vec3> {
        let (lead, along) = self.leader.leader(t)?;
        if !(along.len2() > 0.0) {
            return None;
        }
        self.solve(lead, along)
    }

    /// The curve's [`CurveJet`] at `t`. The tangent is square to both surfaces' normals (along the
    /// leader); the curvature vector lies in the plane of those normals, and its component along
    /// each is that surface's normal curvature in the tangent's direction (Meusnier), from the
    /// surface's exact partial derivatives ([`normal_section`]): two equations for its two
    /// components. `None` where the surfaces are tangent (their normals do not span a plane).
    fn jet(&self, t: f64) -> Option<CurveJet> {
        let (lead, along) = self.leader.leader(t)?;
        if !(along.len2() > 0.0) {
            return None;
        }
        let point = self.solve(lead, along)?;
        let mut feet = [(Vec3::ZERO, None); 2];
        for (foot, s) in feet.iter_mut().zip(&self.surfaces) {
            let q = s.project(point, None, f64::INFINITY)?;
            let d = s.partials(q[0], q[1])?;
            *foot = (d[1][0].cross(d[0][1]).normalized()?, Some(d));
        }
        let [(n0, Some(d0)), (n1, Some(d1))] = feet else {
            return None;
        };
        let mut tangent = n0.cross(n1).normalized()?;
        if tangent.dot(along) < 0.0 {
            tangent = -tangent;
        }
        let k0 = normal_section(&d0, n0, tangent)?.curvature;
        let k1 = normal_section(&d1, n1, tangent)?.curvature;
        // κN = a n0 + b n1 with κN·n0 = k0 and κN·n1 = k1.
        let c = n0.dot(n1);
        let det = 1.0 - c * c;
        if !(det > 1e-12) {
            return None;
        }
        let (a, b) = ((k0 - c * k1) / det, (k1 - c * k0) / det);
        let jet = CurveJet {
            point,
            tangent,
            curvature: n0 * a + n1 * b,
        };
        jet.is_finite().then_some(jet)
    }

    /// Newton on the planes: each surface's tangent plane at the foot of the current point, and
    /// the leader's normal plane, until the point stops moving.
    fn solve(&self, lead: Vec3, along: Vec3) -> Option<Vec3> {
        let mut x = lead;
        let mut uv: Option<[[f64; 2]; 2]> = None;
        for _ in 0..MAX_NEWTON {
            let mut planes = [(Vec3::ZERO, 0.0); 2];
            let mut feet = [[0.0; 2]; 2];
            for (i, s) in self.surfaces.iter().enumerate() {
                let q = s.project(x, uv.and_then(|h| h.get(i).copied()), f64::INFINITY)?;
                let (f, su, sv) = s.derivs(q[0], q[1])?;
                let n = su.cross(sv).normalized()?;
                *planes.get_mut(i)? = (n, n.dot(f));
                *feet.get_mut(i)? = q;
            }
            uv = Some(feet);
            let [(n0, d0), (n1, d1)] = planes;
            let y = solve3([n0, n1, along], [d0, d1, along.dot(lead)])?;
            let step = y.dist(x);
            x = y;
            if step <= 1e-12 * (1.0 + x.len()) {
                return Some(x);
            }
        }
        None
    }
}

/// The point on the three planes `rows[i] · x = rhs[i]` (Cramer's rule), `None` when they meet
/// in no single point (tangent surfaces).
fn solve3(rows: [Vec3; 3], rhs: [f64; 3]) -> Option<Vec3> {
    let [a, b, c] = rows;
    let (bc, ca, ab) = (b.cross(c), c.cross(a), a.cross(b));
    let det = a.dot(bc);
    if !(det.abs() > 1e-12 * a.len() * b.len() * c.len()) {
        return None;
    }
    let x = (bc * rhs[0] + ca * rhs[1] + ab * rhs[2]) * (1.0 / det);
    x.is_finite().then_some(x)
}
