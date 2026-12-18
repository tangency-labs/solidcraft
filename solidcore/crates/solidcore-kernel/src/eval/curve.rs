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

/// Newton steps of one intersection point.
const MAX_NEWTON: usize = 64;

/// How small, against the speed, the part of the derivative across the direction is at a turn
/// of [`CurveEval::folds_along`]; and how small, against the largest, a Bernstein coefficient of
/// one part across is for that part to be taken as none on a piece.
const FOLD_TOL: f64 = 1e-6;
/// The most half turns of a conic's parameter [`CurveEval::folds_along`] looks through.
const FOLD_HALF_TURNS: f64 = 64.0;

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
            CurveEval::Spline(c) => match c.derivatives(t, 2)?.as_slice() {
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

    /// The parameters inside `[a, b]` where the curve, seen along `direction`, turns back on
    /// itself: where the part of its derivative square to `direction` passes through zero and
    /// reverses. A curve projected along `direction` onto a surface does this where it crosses
    /// the surface's outline seen that way (a line across a cylinder, at the cylinder's sides):
    /// between two of them the curve lies on one side of the surface, the near or the far.
    ///
    /// Each of two directions square to `direction` and to each other gives a part of the
    /// derivative across. A turn reverses the whole part across, so one of the two changes sign
    /// there. A conic's part is `A sin t + B cos t`, zero at `atan2(-B, A) + kπ`. A spline's is
    /// found on each knot span's Bézier piece: the numerator `A'W - AW'` of the part's
    /// derivative (`A` the homogeneous part, `W` the weight) in Bernstein form, its sign
    /// changes isolated by subdivision ([`bernstein_roots`]). Neither is sampled, so two turns
    /// as close as rounding allows are both found. A root is a turn when the whole part across
    /// vanishes there (within 1e-6 of the speed), so a bend that does not run along `direction`
    /// is none. A line's derivative is fixed and a polyline's fixed on each segment: no turn.
    /// Ascending; empty for an interval or a direction that is not finite and nonzero, or a
    /// traced intersection (its tangent is not held). `None` when a spline's roots could not
    /// all be isolated (a part across that touches zero without crossing, or roots closer than
    /// the subdivision resolves), when a conic's interval spans more than 64 half turns, or a
    /// piece has no Bézier form: the turns are then not known.
    ///
    /// [`bernstein_roots`]: crate::query::tangent_edge::bernstein_roots
    pub fn folds_along(&self, [a, b]: [f64; 2], direction: Vec3) -> Option<Vec<f64>> {
        let Some(d) = direction.normalized() else {
            return Some(Vec::new());
        };
        if !(a.is_finite() && b.is_finite() && a < b) {
            return Some(Vec::new());
        }
        // Two unit directions square to `d` and to each other: `d` crossed with the world axis
        // it is least along, then `d` crossed with that.
        let least = if d.x.abs() <= d.y.abs() && d.x.abs() <= d.z.abs() {
            Vec3::new(1.0, 0.0, 0.0)
        } else if d.y.abs() <= d.z.abs() {
            Vec3::new(0.0, 1.0, 0.0)
        } else {
            Vec3::new(0.0, 0.0, 1.0)
        };
        let u = d.cross(least).normalized()?;
        let v = d.cross(u);
        let mut roots = Vec::new();
        match self {
            CurveEval::Line { .. } | CurveEval::Polyline(_) | CurveEval::Intersection(_) => {
                return Some(Vec::new());
            }
            CurveEval::Conic { axes, radii } => {
                if (b - a) / std::f64::consts::PI > FOLD_HALF_TURNS {
                    return None;
                }
                for e in [u, v] {
                    // The part along `e`: -rx (x·e) sin t + ry (y·e) cos t.
                    let (sin, cos) = (-radii[0] * axes.x.dot(e), radii[1] * axes.y.dot(e));
                    if sin == 0.0 && cos == 0.0 {
                        continue;
                    }
                    let first = det::atan2(-cos, sin);
                    let pi = std::f64::consts::PI;
                    let mut t = first + pi * ((a - first) / pi).floor();
                    while t < b {
                        roots.push(t);
                        t += pi;
                    }
                }
            }
            CurveEval::Spline(spline) => spline_turn_roots(spline, [a, b], [u, v, d], &mut roots)?,
        }
        // The part of the derivative square to `d`, and the speed.
        let across = |t: f64| -> Option<(Vec3, f64)> {
            let (_, w) = self.derivs(t)?;
            Some((w - d * w.dot(d), w.len()))
        };
        let mut out: Vec<f64> = roots
            .into_iter()
            .filter(|t| *t > a && *t < b)
            .filter(|t| across(*t).is_some_and(|(side, speed)| side.len() <= FOLD_TOL * speed))
            .collect();
        out.sort_by(f64::total_cmp);
        // A turn both parts change sign at, or that ends one piece and starts the next, once.
        out.dedup_by(|x, y| (*x - *y).abs() <= 1e-9 * (b - a));
        Some(out)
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

/// The roots, on each knot span of `spline` inside `[a, b]`, of the part of its derivative
/// along `dirs[0]` and along `dirs[1]` ([`CurveEval::folds_along`]): where each changes sign,
/// isolated on the Bernstein coefficients of the span's Bézier piece. A part whose coefficients
/// all lie within 1e-6 of the largest of the three parts' (`dirs[2]` the third direction) is
/// taken as none on that piece. `None` when a piece has no Bézier form or its roots could not
/// all be isolated.
fn spline_turn_roots(
    spline: &EvalCurve,
    [a, b]: [f64; 2],
    dirs: [Vec3; 3],
    out: &mut Vec<f64>,
) -> Option<()> {
    let knots = spline.knots();
    let (lo, hi) = (
        *knots.get(spline.degree())?,
        *knots.get(spline.ctrl().len())?,
    );
    let (a, b) = (a.max(lo), b.min(hi));
    if !(a < b) {
        return Some(());
    }
    let mut cuts = vec![a];
    cuts.extend(knots.iter().copied().filter(|k| *k > a && *k < b));
    cuts.push(b);
    cuts.dedup();
    let mut work = crate::query::tangent_edge::MAX_SUBDIVISIONS;
    for w in cuts.windows(2) {
        let &[s0, s1] = w else { continue };
        if !(s0 < s1) {
            continue;
        }
        let poles = spline.bezier(s0, s1)?;
        let weights: Vec<f64> = poles.iter().map(|(p, _)| p[3]).collect();
        let parts: Vec<Vec<f64>> = dirs
            .iter()
            .map(|e| {
                let along: Vec<f64> = poles
                    .iter()
                    .map(|(p, _)| p[0] * e.x + p[1] * e.y + p[2] * e.z)
                    .collect();
                turn_numerator(&along, &weights)
            })
            .collect();
        let scale = parts.iter().flatten().fold(0.0_f64, |m, c| m.max(c.abs()));
        if !scale.is_finite() {
            return None;
        }
        for part in parts.iter().take(2) {
            if part.iter().all(|c| c.abs() <= FOLD_TOL * scale) {
                continue;
            }
            if !crate::query::tangent_edge::bernstein_roots(
                part,
                s0,
                s1,
                crate::query::tangent_edge::MAX_DEPTH,
                &mut work,
                out,
            ) {
                return None;
            }
        }
    }
    Some(())
}

/// The Bernstein coefficients of `A'W - AW'` on a Bézier piece, `A` and `W` given by theirs
/// (`along` and `weights`, one degree): the numerator of the derivative of `A / W`, whose sign
/// it has where `W` is positive, of degree `2p - 1` (the derivative's own factor `p` and the
/// piece's width, both positive, left out). A constant piece gives a zero.
fn turn_numerator(along: &[f64], weights: &[f64]) -> Vec<f64> {
    let diff = |c: &[f64]| -> Vec<f64> {
        c.windows(2)
            .map(|w| if let [x, y] = w { y - x } else { 0.0 })
            .collect()
    };
    if along.len() < 2 || along.len() != weights.len() {
        return vec![0.0];
    }
    let (da, dw) = (diff(along), diff(weights));
    let (left, right) = (
        bernstein_product(&da, weights),
        bernstein_product(along, &dw),
    );
    left.iter().zip(&right).map(|(l, r)| l - r).collect()
}

/// The Bernstein coefficients of the product of two polynomials given by theirs, of degrees
/// `m` and `n`: `c_k = Σ_{i+j=k} C(m,i) C(n,j) / C(m+n,k) a_i b_j`.
fn bernstein_product(x: &[f64], y: &[f64]) -> Vec<f64> {
    let (Some(m), Some(n)) = (x.len().checked_sub(1), y.len().checked_sub(1)) else {
        return Vec::new();
    };
    let binomial = |top: usize, k: usize| -> f64 {
        (0..k).fold(1.0, |acc, i| acc * (top - i) as f64 / (i + 1) as f64)
    };
    let mut out = vec![0.0; m + n + 1];
    for (i, xi) in x.iter().enumerate() {
        for (j, yj) in y.iter().enumerate() {
            if let Some(c) = out.get_mut(i + j) {
                *c += binomial(m, i) * binomial(n, j) / binomial(m + n, i + j) * xi * yj;
            }
        }
    }
    out
}
