//! Not upstream: a certified lower bound of the distance from a point to a surface, by the
//! convex hull property of its NURBS form's Bézier patches (Piegl and Tiller, *The NURBS
//! Book*, 2nd ed., §4.4: with positive weights a rational patch lies in the convex hull of
//! its Euclidean control points), tightened by de Casteljau subdivision (Farouki and Rajan
//! 1987) on the Bernstein algebra of [`crate::offset::construction::bernstein`].
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`surface_distance_lower_bound`] | none |
//!
//! The face is bounded by its surface over the face's UV box (its trims lie inside it), so
//! the bound is the distance to a superset of the face: never more than the face's
//! distance. Rounding is carried as a derived absolute error on every homogeneous
//! coefficient (`gamma_k` of Higham, *Accuracy and Stability of Numerical Algorithms*,
//! 2nd ed., §3.1, for the translation to the point and each de Casteljau level), so each
//! patch's box is widened by the error its Euclidean points can carry, and the box's
//! distance is rounded down. No tolerance of its own: the bound is what the arithmetic
//! proves.
//!
//! Deviations: none (no upstream counterpart). No recursion: the patches wait on a heap,
//! at most [`MAX_PATCHES`] of them.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use cad_geom::interval::norm3_upper;

use crate::blend::fillet_section::interval::{round_down, round_up, Ivl};
use crate::blend::fillet_section::station::as_b_spline;
use crate::error::query::QueryFailure;
use crate::geom::certified::above;
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::nurbs::knots::BEZIER_POLL_MASK;
use crate::nurbs::math::{gamma, NOW, NOZ};
use crate::nurbs::srf_tool::p1::decompose_to_bez_with_poll;
use crate::offset::construction::bernstein::Bernstein2;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::surface::surface_cache::p3::definition_bound;
use crate::{Result, SolidError};

const OP: &str = "query::distance_bound::face_distance_lower_bound";

/// The most patches subdivided for one bound.
pub const MAX_PATCHES: usize = 4096;

/// A piece of a face's surface: its homogeneous coordinates about the point, as Bernstein
/// polynomials on the unit square, and the absolute error each coefficient may carry.
#[derive(Debug, Clone)]
pub struct Piece {
    /// `X W - p W`, `Y W - p W`, `Z W - p W`, `W`.
    pub h: [Bernstein2; 4],
    /// The bound on every coefficient's error.
    pub err: f64,
    /// The certified lower bound of the piece's distance from the point.
    pub lower: f64,
    /// Its subdivision depth.
    pub depth: usize,
    /// Its rectangle in the surface's NURB parameters, `[u0, u1, v0, v1]` (to the rounding
    /// of the splits that made it).
    pub uv: [f64; 4],
    /// How far that rounding may have moved a side of it, along `u` and along `v`.
    pub off: [f64; 2],
}

impl PartialEq for Piece {
    fn eq(&self, o: &Self) -> bool {
        self.lower.total_cmp(&o.lower) == Ordering::Equal
    }
}
impl Eq for Piece {}
impl PartialOrd for Piece {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Piece {
    // the heap pops the smallest bound first
    fn cmp(&self, o: &Self) -> Ordering {
        o.lower.total_cmp(&self.lower)
    }
}

impl Piece {
    /// The piece with its bound, the coefficients `h` within `err` each, over `uv`.
    fn new(h: [Bernstein2; 4], err: f64, depth: usize, uv: [f64; 4]) -> Result<Self> {
        let lower = hull_bound(&h, err)?;
        Ok(Self {
            h,
            err,
            lower,
            depth,
            uv,
            off: [0.0; 2],
        })
    }

    /// A rectangle that holds the parameters its coefficients stand for: they are cut at the middle
    /// itself, its own rectangle at the double nearest to it. What decides by a line of the parameters
    /// whether the piece lies on one side of it reads this one (#39522 review).
    pub(crate) fn around(&self) -> [f64; 4] {
        let ([u0, u1, v0, v1], [by_u, by_v]) = (self.uv, self.off);
        [u0 - by_u, u1 + by_u, v0 - by_v, v1 + by_v]
    }

    /// How far a side of its parts may be moved, cut along `u` and along `v` as `cut` says: the mean of
    /// two ends is off by no more than they are, and by its own rounding, half of what is counted: never
    /// less than the smallest number, below which a mean rounds by no share of itself (#40645 review).
    /// Pinned by `a_cut_among_the_smallest_numbers_lies_in_the_rectangles_of_both_parts`.
    #[must_use]
    pub fn off_cut(&self, cut: [bool; 2]) -> [f64; 2] {
        let ([u0, u1, v0, v1], [by_u, by_v]) = (self.uv, self.off);
        let after = |cut: bool, off: f64, from: f64, to: f64| {
            if cut {
                off + (f64::EPSILON * from.abs().max(to.abs())).max(f64::from_bits(1))
            } else {
                off
            }
        };
        let [cut_u, cut_v] = cut;
        [after(cut_u, by_u, u0, u1), after(cut_v, by_v, v0, v1)]
    }

    /// The box of its Euclidean control points about the point, each coordinate widened
    /// by the error a quotient of coefficients within `err` can carry: every point of the
    /// piece lies in it (the hull, with positive weights).
    pub fn widened_box(&self) -> Result<([f64; 3], [f64; 3])> {
        let (lo, hi, widen) = euclid_box(&self.h, self.err)?;
        Ok((lo.map(|l| l - widen), hi.map(|u| u + widen)))
    }

    /// Its centre's Euclidean point about the point, and the centre's parameters.
    pub(crate) fn centre(&self) -> ([f64; 3], [f64; 2]) {
        let [x, y, z, w] = &self.h;
        let wc = w.eval(0.5, 0.5);
        let [u0, u1, v0, v1] = self.uv;
        (
            [
                x.eval(0.5, 0.5) / wc,
                y.eval(0.5, 0.5) / wc,
                z.eval(0.5, 0.5) / wc,
            ],
            [0.5 * (u0 + u1), 0.5 * (v0 + v1)],
        )
    }

    /// The certified range of `x . u` over the piece, for a direction `u`: the least and
    /// largest of its Euclidean control points' (its hull), each moved out by the widening
    /// along `u` and the products' rounding.
    pub(crate) fn extent_along(&self, u: [f64; 3]) -> Result<(f64, f64)> {
        let (lo, hi, widen) = euclid_box(&self.h, self.err)?;
        let size = lo.iter().chain(&hi).fold(0.0_f64, |m, v| m.max(v.abs())) + widen;
        let norm1 = u[0].abs() + u[1].abs() + u[2].abs();
        let (mut least, mut most) = (f64::INFINITY, f64::NEG_INFINITY);
        for e in euclid_points(&self.h) {
            let d = e[0] * u[0] + e[1] * u[1] + e[2] * u[2];
            least = least.min(d);
            most = most.max(d);
        }
        let slack = widen * norm1 + gamma(3) * size * norm1;
        Ok((least - slack, most + slack))
    }

    /// Its halves along `u` (or `v`): one de Casteljau level, its rounding as in [`Self::quarters`].
    pub(crate) fn halves(&self, along_u: bool) -> Result<[Self; 2]> {
        let size = |h: &Bernstein2| h.max_abs_coefficient();
        let largest = self.h.iter().map(size).fold(0.0_f64, f64::max);
        let degrees = self.h.each_ref().map(Bernstein2::degrees);
        let degree = degrees.map(|(du, dv)| if along_u { du } else { dv });
        let degree = degree.into_iter().fold(0, usize::max);
        let err = self.err + gamma(2 * degree + 2) * (largest + self.err);
        let split = |h: &Bernstein2| {
            if along_u {
                h.split_u(0.5)
            } else {
                h.split_v(0.5)
            }
        };
        let [(x0, x1), (y0, y1), (z0, z1), (w0, w1)] = self.h.each_ref().map(split);
        let [u0, u1, v0, v1] = self.uv;
        let (um, vm) = (0.5 * (u0 + u1), 0.5 * (v0 + v1));
        let (low, high) = if along_u {
            ([u0, um, v0, v1], [um, u1, v0, v1])
        } else {
            ([u0, u1, v0, vm], [u0, u1, vm, v1])
        };
        let depth = self.depth + 1;
        let off = self.off_cut([along_u, !along_u]);
        let part = |h, uv| Self::new(h, err, depth, uv).map(|p| Self { off, ..p });
        Ok([part([x0, y0, z0, w0], low)?, part([x1, y1, z1, w1], high)?])
    }

    /// Its control points about the point, and how far each coordinate of one may be off.
    pub(crate) fn hull(&self) -> Result<(Vec<[f64; 3]>, f64)> {
        let (_, _, widen) = euclid_box(&self.h, self.err)?;
        Ok((euclid_points(&self.h), widen))
    }

    /// Its four quarters: one de Casteljau level each way, which adds the rounding of a
    /// convex combination per level (`gamma` of twice the degree plus two) of the largest
    /// coefficient.
    pub fn quarters(&self) -> Result<[Self; 4]> {
        let largest = self
            .h
            .iter()
            .map(Bernstein2::max_abs_coefficient)
            .fold(0.0_f64, f64::max);
        let (du, dv) = self.h[3].degrees();
        let err = self.err + gamma(2 * (du + dv) + 4) * (largest + self.err);
        let split = |h: &Bernstein2| {
            let (l, r) = h.split_u(0.5);
            let (ll, lr) = l.split_v(0.5);
            let (rl, rr) = r.split_v(0.5);
            [ll, lr, rl, rr]
        };
        let [x0, x1, x2, x3] = split(&self.h[0]);
        let [y0, y1, y2, y3] = split(&self.h[1]);
        let [z0, z1, z2, z3] = split(&self.h[2]);
        let [w0, w1, w2, w3] = split(&self.h[3]);
        let [u0, u1, v0, v1] = self.uv;
        let (um, vm) = (0.5 * (u0 + u1), 0.5 * (v0 + v1));
        let depth = self.depth + 1;
        let off = self.off_cut([true; 2]);
        let part = |h, uv| Self::new(h, err, depth, uv).map(|p| Self { off, ..p });
        Ok([
            part([x0, y0, z0, w0], [u0, um, v0, vm])?,
            part([x1, y1, z1, w1], [u0, um, vm, v1])?,
            part([x2, y2, z2, w2], [um, u1, v0, vm])?,
            part([x3, y3, z3, w3], [um, u1, vm, v1])?,
        ])
    }
}

/// The certified lower bound of the distance from the origin (the point) to the patch whose
/// homogeneous coefficients `h` carry at most `err` each, from the hull of its Euclidean
/// control points, each widened by the error a quotient of coefficients within `err` can
/// carry: the larger of two bounds, each rounded down. The box's distance; and the hull's
/// support along `u`, the direction of the points' mean (for X in the hull, X . u is at
/// least the least P . u, and |X| >= X . u / |u|), which, unlike the box, tightens with the
/// square of the piece's size on a piece tilted to the axes.
fn hull_bound(h: &[Bernstein2; 4], err: f64) -> Result<f64> {
    let (lo, hi, widen) = euclid_box(h, err)?;
    let points = euclid_points(h);
    let size = lo.iter().chain(&hi).fold(0.0_f64, |m, v| m.max(v.abs()));
    let mut sum_points = [0.0_f64; 3];
    for e in &points {
        for (t, v) in sum_points.iter_mut().zip(e) {
            *t += v;
        }
    }
    let mut sum = 0.0_f64;
    for (l, u) in lo.into_iter().zip(hi) {
        let out = (l - widen).max(-(u + widen)).max(0.0);
        // (each difference rounded up by at most gamma_1 of its terms' size)
        let out = (out - gamma(1) * (l.abs().max(u.abs()) + widen)).max(0.0);
        sum += out * out;
    }
    let by_box = sum.sqrt() * (1.0 - gamma(5));
    // the support along u: each P . u rounded within gamma_3 |P| |u|, each P within widen
    // per coordinate of the true point (sqrt 3 widen in length, under 2 widen)
    let [sx, sy, sz] = sum_points;
    let len = (sx * sx + sy * sy + sz * sz).sqrt();
    let mut by_support = 0.0_f64;
    if len > 0.0 && len.is_finite() {
        let u = [sx / len, sy / len, sz / len];
        let u_len = (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]).sqrt() * (1.0 + gamma(6));
        let least = points
            .iter()
            .map(|e| e[0] * u[0] + e[1] * u[1] + e[2] * u[2])
            .fold(f64::INFINITY, f64::min);
        let slack = 2.0 * widen * u_len + gamma(3) * size * 3.0 * u_len;
        let lower = (least - slack) / u_len * (1.0 - gamma(2));
        if lower.is_finite() {
            by_support = lower.max(0.0);
        }
    }
    let bound = by_box.max(by_support);
    if !bound.is_finite() {
        return Err(SolidError::Unsupported {
            operation: OP,
            reason: "a patch's box is not finite",
        });
    }
    Ok(bound.max(0.0))
}

/// The Euclidean control points of the homogeneous coefficients `h`.
fn euclid_points(h: &[Bernstein2; 4]) -> Vec<[f64; 3]> {
    let [x, y, z, w] = h;
    x.coefficients()
        .iter()
        .zip(y.coefficients())
        .zip(z.coefficients())
        .zip(w.coefficients())
        .map(|(((&a, &b), &c), &wi)| [a / wi, b / wi, c / wi])
        .collect()
}

/// How far a computed quotient `v / w` of coefficients within `err` may be from the exact one, the
/// least weight `w_min` and the largest quotient `size`; `None` for weights not proved positive.
pub fn quotient_error(err: f64, w_min: f64, size: f64) -> Option<f64> {
    // |(v + dv) / (w + dw) - v / w| <= err (1 + |v / w|) / (w - err), and the quotient's
    // own rounding. The formula's own seven operations round as well, each by a share of a
    // term no larger than the whole: it is taken up by gamma_8.
    above(w_min - err, 0.0)
        .then(|| (err * (1.0 + size) / (w_min - err) + gamma(2) * size) * (1.0 + gamma(8)))
}

/// The box of the Euclidean control points of `h`, and how far each coordinate is to be
/// widened for coefficients within `err` (and the quotients' own rounding): `(lo, hi,
/// widen)`.
fn euclid_box(h: &[Bernstein2; 4], err: f64) -> Result<([f64; 3], [f64; 3], f64)> {
    let [x, y, z, w] = h;
    let (xs, ys, zs, ws) = (
        x.coefficients(),
        y.coefficients(),
        z.coefficients(),
        w.coefficients(),
    );
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    let mut size = 0.0_f64;
    for (((&a, &b), &c), &wi) in xs.iter().zip(ys).zip(zs).zip(ws) {
        let e = [a / wi, b / wi, c / wi];
        for (k, v) in e.into_iter().enumerate() {
            size = size.max(v.abs());
            if let (Some(l), Some(u)) = (lo.get_mut(k), hi.get_mut(k)) {
                *l = l.min(v);
                *u = u.max(v);
            }
        }
    }
    let w_min = ws.iter().copied().fold(f64::INFINITY, f64::min);
    let widen = quotient_error(err, w_min, size).ok_or(SolidError::Unsupported {
        operation: OP,
        reason: "a patch's weights are not proved positive",
    })?;
    if !(widen.is_finite() && lo.iter().chain(&hi).all(|v| v.is_finite())) {
        return Err(SolidError::Unsupported {
            operation: OP,
            reason: "a patch's box is not finite",
        });
    }
    Ok((lo, hi, widen))
}

/// The far point of an analytic surface's definition its NURB's constants are computed about:
/// the placement origin of a plane, cone, sphere or torus, the axis point of a revolution, the
/// origin of an extrusion; `None` for a surface that evaluates on its net (a B-spline, a
/// patch, a blend's net).
fn analytic_origin(k: &Kernel, surf: &Surface) -> Result<Option<Point3>> {
    use crate::surface::implicit::AnalyticSupport as A;
    Ok(match surf.kind_with_nurb(k)? {
        SurfaceKind::Plane(p) => Some(p.position().origin()),
        SurfaceKind::Cone(c) => Some(c.canonical().origin.origin()),
        SurfaceKind::Sphere(_) | SurfaceKind::Torus(_) => match A::of(surf) {
            Some(A::Sphere { placement, .. } | A::Torus { placement, .. }) => {
                Some(placement.origin())
            }
            // (a sphere or torus without its analytic data: refused by the caller)
            _ => None,
        },
        SurfaceKind::SurfOfRevolution(r) => Some(r.position.origin()),
        SurfaceKind::SurfOfExtrusion(e) => Some(e.origin),
        _ => None,
    })
}

/// Whether [`surface_distance_lower_bound`] can bound the distance to `surf`: it has a NURBS
/// form, three-dimensional, every coefficient finite, every weight positive (the hull holds
/// with positive weights, and subdivision keeps them so). The one test the bound and the
/// callers that must refuse before a search ([`crate::offset::wall_room`]) share.
///
/// # Errors
///
/// Those of making the NURB.
pub fn measurable(k: &Kernel, surf: &Surface) -> Result<bool> {
    measurable_with_poll(k, surf, || Ok(()))
}

fn measurable_with_poll(k: &Kernel, surf: &Surface, poll: impl Fn() -> Result<()>) -> Result<bool> {
    let Some(form) = as_b_spline(k, surf)? else {
        return Ok(false);
    };
    let Some(nurb) = form.gw_nurb() else {
        return Ok(false);
    };
    for row in nurb.rows() {
        for (i, q) in row.iter().enumerate() {
            if i & BEZIER_POLL_MASK == 0 {
                poll()?;
            }
            let w = if q.w == NOW { 1.0 } else { q.w };
            let finite = q.x.is_finite() && q.y.is_finite() && q.z.is_finite() && w.is_finite();
            if q.z == NOZ || !finite || !above(w, 0.0) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

fn validate_distance_request(p: Point3, want: f64) -> Result<()> {
    if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
        return Err(SolidError::invalid_input(OP, "point not finite"));
    }
    if !(want.is_finite() && want >= 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "the bound asked for is finite and not negative",
        ));
    }
    Ok(())
}

/// A certified lower bound in the parameters used by a surface-point solve.
/// Curve-bounded wrappers evaluate their basis at the same parameters. A STEP
/// wrapper does so only for kinds whose STEP evaluation is their native evaluation;
/// the other parameter maps are not inferred. An unsupported or unproved domain
/// returns `None`, which must not authorize dropping a candidate.
///
/// Planes use their full affine point set, so unbounded/extrapolated domains are
/// covered too. Every other supported case uses the existing finite-patch bound.
///
/// # Errors
///
/// An invalid query point or requested bound, cancellation, missing dependencies and
/// preparation failures during certification.
pub fn surface_solve_distance_lower_bound(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    point: Point3,
    want: f64,
) -> Result<Option<f64>> {
    validate_distance_request(point, want)?;
    let mut surface = surface;
    for _ in 0..crate::surface::surface::p2::MAX_GEOMETRY_NESTING {
        surface = match surface.kind() {
            SurfaceKind::CurveBounded(boundary) => boundary.basis(),
            SurfaceKind::Step(step) => {
                let Some(base) = step.surface() else {
                    return Ok(None);
                };
                if matches!(
                    base.geometry().kind(),
                    SurfaceKind::Cone(_)
                        | SurfaceKind::Sphere(_)
                        | SurfaceKind::Torus(_)
                        | SurfaceKind::SurfOfRevolution(_)
                        | SurfaceKind::SurfOfExtrusion(_)
                ) {
                    return Ok(None);
                }
                base
            }
            SurfaceKind::Plane(plane) => return Ok(plane_distance_lower_bound(plane, point)),
            _ => {
                return crate::error::native_failure(surface_distance_lower_bound(
                    k,
                    surface,
                    Some(domain),
                    point,
                    want,
                ))
            }
        };
    }
    Ok(None)
}

/// The distance to the whole affine plane is a lower bound for any of its domains.
/// For its axes x,y and origin o the exact bound is |(p-o).(x cross y)|/|x cross y|.
/// With `S` bounding the largest component of `p-o`, the six triple products of the
/// difference, cross and dot round by at most `gamma_10 * 6 S X Y` in total.
/// The denominator is bounded above by its rounded length plus cross-product error.
/// `None` when the axes are not proved independent or the bound is not finite.
#[must_use]
pub fn plane_distance_lower_bound(plane: &crate::surface::plane::Plane, p: Point3) -> Option<f64> {
    let at = plane.position();
    let (o, x, y) = (at.origin(), at.x_axis(), at.y_axis());
    let (xs, ys) = (x.max_dimension(), y.max_dimension());
    let offset = p - o;
    // Each stored coordinate difference rounds once. Widen its magnitude to bound
    // the exact displacement, even when both world coordinates are large.
    let size = round_up(offset.max_dimension());
    let n = x.cross(y);
    let n_err = gamma(2) * 2.0 * xs * ys * 3.0_f64.sqrt();
    let n_lo = n.length() * (1.0 - gamma(4)) - n_err;
    if n_lo.is_nan() || n_lo <= 0.0 {
        return None;
    }
    let n_hi = round_up(n.length() * (1.0 + gamma(4)) + n_err);
    let dot = offset.dot(n).abs();
    let err = gamma(10) * 6.0 * size * xs * ys;
    let lo = round_down(round_down(dot - err) / n_hi * (1.0 - gamma(1)));
    lo.is_finite().then_some(lo.max(0.0))
}

/// A certified lower bound on positive depth along the plane's normal, or against it
/// when `reverse` is set. Zero when no positive depth on that side is proved.
/// The cross and dot products are enclosed component by component. Exact zero
/// components of the normal contribute zero even for a distant tangent origin.
/// The upper norm bound scales before squaring to enclose subnormal products.
/// `None` when the axes are not proved independent or the bound is not finite.
#[must_use]
pub fn plane_side_distance_lower_bound(
    plane: &crate::surface::plane::Plane,
    p: Point3,
    reverse: bool,
) -> Option<f64> {
    let at = plane.position();
    let [x0, x1, x2] = at.x_axis().to_array().map(Ivl::from);
    let [y0, y1, y2] = at.y_axis().to_array().map(Ivl::from);
    let normal = [
        x1.mul_ulp(y2).sub_ulp(x2.mul_ulp(y1)),
        x2.mul_ulp(y0).sub_ulp(x0.mul_ulp(y2)),
        x0.mul_ulp(y1).sub_ulp(x1.mul_ulp(y0)),
    ];
    if !normal.iter().all(|n| n.is_finite()) || normal.iter().all(|n| n.mig() == 0.0) {
        return None;
    }
    let n_hi = norm3_upper(normal.map(Ivl::mag));
    let dot = p
        .to_array()
        .into_iter()
        .zip(at.origin().to_array())
        .zip(normal)
        .fold(Ivl::from(0.0), |sum, ((p, o), n)| {
            sum.add_ulp(Ivl::from(p).sub_ulp(Ivl::from(o)).mul_ulp(n))
        });
    if !dot.is_finite() {
        return None;
    }
    let projection = if reverse { -dot.hi } else { dot.lo };
    let lo = Ivl::from(projection.max(0.0)).div_ulp(Ivl::from(n_hi)).lo;
    lo.is_finite().then_some(lo.max(0.0))
}

/// A certified lower bound of the distance from `p` to the whole sphere of `radius` about
/// `centre`, so to any face on it: the exact distance is `||p - c| - r|`. The difference's
/// coordinates round once each, the sum of their squares three more times and the square root
/// once: the computed length is within `gamma_4` of exact, relative (Higham §3.1, as the plane's
/// bound counts its products), and the difference with the radius rounds once more; all of it
/// is taken off within `gamma_8 (|p - c| + r)`, and the result rounded down. `None` for a
/// radius not finite and positive, or a bound not finite. (solidcraft#27213: the bound of a
/// sphere's NURBS patches closes in on it only to about a thousandth of its radius at
/// [`MAX_PATCHES`], so a ball of radius 1000 could not prove the centre 999.0001 from it.)
#[must_use]
pub fn sphere_distance_lower_bound(centre: Point3, radius: f64, p: Point3) -> Option<f64> {
    if !(radius.is_finite() && radius > 0.0) {
        return None;
    }
    let len = (p - centre).length();
    let err = gamma(8) * (len + radius);
    let lo = round_down(round_down((len - radius).abs() - err) * (1.0 - gamma(1)));
    lo.is_finite().then_some(lo.max(0.0))
}

/// A certified lower bound of the distance from `p` to `surf` over `uv_box` (its NURB
/// parameters; `None`, or an empty box, for the whole surface): no point of it is nearer to
/// `p`. The NURBS form's Bézier patches over the box are subdivided, nearest bound first,
/// until the nearest is at least `want` (then so is the bound returned), the nearest piece's
/// centre is nearer than `want`, or [`MAX_PATCHES`] pieces have been made; the bound returned
/// is the least over the pieces left, so it is certified whatever stopped the subdivision.
///
/// What the bound carries:
/// - a surface that evaluates on a definition its net is within a certified bound of (a
///   procedural blend, `sm_DefinitionBound`): that bound subtracted, clamped at 0;
/// - the Bézier extraction's knot insertions, when the net has interior knots below full
///   multiplicity: each insertion's `alpha = (u_b - u_a) / (u_k - u_a)` within `gamma_3`,
///   `1 - alpha` one more rounding and `alpha P + (1 - alpha) Q` three, at most `8 u M` with
///   `|P|, |Q| <= M`; a coefficient passes through at most `p - 1` insertions at each end of
///   its span in u and `q - 1` in v: `gamma_{16 (p + q)}` of the net's largest homogeneous
///   coefficient (`decompose_to_bez`, The NURBS Book A5.6);
/// - an analytic surface's form against its definition (the face evaluates on the analytic
///   surface): its constants are the definition's data through at most eight roundings per
///   coordinate (the circle weights' `cos`/`sin` an ulp each, two roundings, as
///   [`crate::geom::certified`] counts them; the products and sums with the frame), on sizes
///   at most the net's plus the distance of the definition's origin, and a generator's own
///   circle within twice the net's size: `gamma_32 (2 M + |O|)`;
/// - the translation to `p`, the restriction to the box (four de Casteljau levels, measured on
///   the coefficients before it) and each subdivision ([`Piece`]).
///
/// # Errors
///
/// `InvalidInput` for a point or `want` not finite, `want` negative, or a UV box not inside
/// the patches' knot range (to its rounding); [`QueryFailure::NoPatchInBox`] for a box inside
/// that rounding but past every patch; `Unsupported` for a surface without a NURBS
/// form, a 2D form, or weights not proved positive; those of making the form and of its
/// Bézier decomposition.
pub fn surface_distance_lower_bound(
    k: &Kernel,
    surf: &Surface,
    uv_box: Option<&Extent2d>,
    p: Point3,
    want: f64,
) -> Result<f64> {
    validate_distance_request(p, want)?;
    BezierPatches::of(k, surf)?.distance_lower_bound(uv_box, p, want)
}

/// A certified lower bound of the distance from `p` to a clamped 3D B-spline curve.
/// The curve is represented as a tensor-product patch constant in its second
/// parameter: duplicating each homogeneous coefficient preserves the point
/// set exactly, including rational weights. This reuses the surface bound's
/// extraction, subdivision and rounding allowances. The same patch budget
/// applies; subdivision in the redundant direction can limit its tightness.
///
/// # Errors
/// Invalid spline dimensions or knot data, unsupported non-clamped curves,
/// and the errors of [`surface_distance_lower_bound`].
pub fn bspline_curve_distance_lower_bound(
    k: &Kernel,
    curve: &crate::nurbs::crv_basic::Curve,
    p: Point3,
    want: f64,
) -> Result<f64> {
    const OP: &str = "query::distance_bound::bspline_curve_distance_lower_bound";
    let degree = curve.degree();
    let points = curve.cpts();
    let knots = curve.knots();
    if degree == 0
        || points.len() <= degree
        || points
            .len()
            .checked_add(degree)
            .and_then(|n| n.checked_add(1))
            != Some(knots.len())
        || knots.iter().any(|x| !x.is_finite())
        || knots.windows(2).any(|pair| matches!(pair, [a, b] if a > b))
    {
        return Err(SolidError::invalid_input(OP, "invalid spline data"));
    }
    let (&lo, &hi) = knots
        .first()
        .zip(knots.last())
        .ok_or_else(|| SolidError::invalid_input(OP, "empty knot vector"))?;
    if lo >= hi
        || !knots.iter().take(degree + 1).all(|x| *x == lo)
        || !knots.iter().rev().take(degree + 1).all(|x| *x == hi)
    {
        return Err(SolidError::Unsupported {
            operation: OP,
            reason: "a curve without a clamped knot domain",
        });
    }
    let net = points.iter().map(|point| vec![*point, *point]).collect();
    let surface = crate::nurbs::srf_basic::Surface::new(
        net,
        degree,
        1,
        knots.to_vec(),
        vec![0.0, 0.0, 1.0, 1.0],
    )?;
    // Preserve the curve's knots, rather than applying a surface constructor's
    // knot fixup to the lifted representation.
    let surface = Surface::from(crate::nurbs::b_spline_surface::BSplineSurface::from_nurb(
        surface, true,
    ));
    surface_distance_lower_bound(k, &surface, None, p, want)
}

/// The pieces of `surf` over `uv_box` (as [`surface_distance_lower_bound`] takes it) about
/// `p`: its NURBS form's Bézier patches restricted to the box, translated by `-p`, each
/// with its coefficients' error (the form's against its definition, the extraction's and
/// the translation's, module docs); and the slack every distance from them is to lose (a
/// net's certified bound from its definition, 0 for a surface that evaluates on its net).
/// The one construction of the face pieces that [`surface_distance_lower_bound`] and the
/// contact test between bodies ([`crate::query::contact`]) bound distances with.
///
/// # Errors
///
/// As [`surface_distance_lower_bound`]'s, but for `want`.
pub fn pieces_about(
    k: &Kernel,
    surf: &Surface,
    uv_box: Option<&Extent2d>,
    p: Point3,
) -> Result<(Vec<Piece>, f64)> {
    if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
        return Err(SolidError::invalid_input(OP, "point not finite"));
    }
    BezierPatches::of(k, surf)?.pieces_about(uv_box, p)
}

/// A surface's NURBS form decomposed into its Bézier patches once, with what every piece made
/// from them carries (the form's error and the slack of the net from its definition), for a
/// caller that takes the pieces of many boxes of one surface ([`BezierPatches::pieces_about`]
/// gives each box's pieces exactly as [`pieces_about`] does, without decomposing the whole
/// surface again for each).
#[derive(Debug, Clone)]
pub struct BezierPatches {
    /// The Bézier decomposition of the form, as [`decompose_to_bez`] gives it.
    patches: Vec<Vec<crate::nurbs::srf_basic::Surface>>,
    /// The error of the form's coefficients against its definition (module docs).
    form_err: f64,
    /// The bound of a piece's weights alone, 0 for a net without any: all are one then, exactly.
    /// `form_err` counts a weight as if it were as large as a coordinate (#34749).
    weight_err: f64,
    /// Whether a piece counts its weights' error by `weight_err` ([`Self::weights_apart`]).
    apart: bool,
    /// The slack every distance from the pieces is to lose.
    slack: f64,
    /// The patches' knot range: `[ulo, uhi, vlo, vhi]`.
    range: [f64; 4],
}

impl BezierPatches {
    /// The Bézier patches of `surf`'s NURBS form.
    ///
    /// # Errors
    ///
    /// `Unsupported` for a surface without a NURBS form, or one without a finite 3D NURBS form
    /// of positive weights, or an analytic surface without its analytic data; those of making
    /// the form and of its Bézier decomposition.
    pub fn of(k: &Kernel, surf: &Surface) -> Result<Self> {
        Self::of_with_poll(k, surf, || Ok(()))
    }

    pub(crate) fn of_with_poll(
        k: &Kernel,
        surf: &Surface,
        poll: impl Fn() -> Result<()>,
    ) -> Result<Self> {
        if !measurable_with_poll(k, surf, &poll)? {
            return Err(SolidError::Unsupported {
                operation: OP,
                reason: "a surface without a finite 3D NURBS form of positive weights",
            });
        }
        let unsupported = SolidError::Unsupported {
            operation: OP,
            reason: "a surface without a NURBS form",
        };
        let form = as_b_spline(k, surf)?.ok_or_else(|| unsupported.clone())?;
        let nurb = form.gw_nurb().ok_or(unsupported)?;
        let slack = definition_bound(surf);
        // the net's largest homogeneous coefficient, for the extraction's and the form's rounding
        let mut net_size = 0.0_f64;
        let (mut weighted, mut weights) = (false, 0.0_f64);
        for row in nurb.rows() {
            for (i, q) in row.iter().enumerate() {
                if i & BEZIER_POLL_MASK == 0 {
                    poll()?;
                }
                let w = if q.w == NOW { 1.0 } else { q.w };
                weighted |= q.w != NOW;
                weights = weights.max(w.abs());
                net_size = net_size
                    .max(q.x.abs())
                    .max(q.y.abs())
                    .max(q.z.abs())
                    .max(w.abs());
            }
        }
        let (np, nq) = (nurb.p(), nurb.q());
        // an interior knot below full multiplicity is where the extraction inserts
        let inserts = |knots: &[f64], degree: usize| -> Result<bool> {
            let (Some(&first), Some(&last)) = (knots.first(), knots.last()) else {
                return Ok(false);
            };
            let mut i = 0;
            while let Some(&u) = knots.get(i) {
                poll()?;
                let mut m = 1;
                while knots.get(i + m) == Some(&u) {
                    m += 1;
                    if m & BEZIER_POLL_MASK == 0 {
                        poll()?;
                    }
                }
                if u > first && u < last && m < degree {
                    return Ok(true);
                }
                i += m;
            }
            Ok(false)
        };
        // (the form's and the extraction's as below, and the cut to a box, each on the weights alone)
        let weight_err = if weighted {
            gamma(24 * (np + nq) + 48) * weights * (1.0 + gamma(4))
        } else {
            0.0
        };
        let mut form_err = 0.0;
        if inserts(nurb.u_knots(), np)? || inserts(nurb.v_knots(), nq)? {
            form_err += gamma(16 * (np + nq)) * net_size;
        }
        let kind = surf.kind_with_nurb(k)?;
        let analytic_kind = matches!(
            kind,
            SurfaceKind::Plane(_)
                | SurfaceKind::Cone(_)
                | SurfaceKind::Sphere(_)
                | SurfaceKind::Torus(_)
                | SurfaceKind::SurfOfRevolution(_)
                | SurfaceKind::SurfOfExtrusion(_)
        );
        let origin = analytic_origin(k, surf)?;
        if analytic_kind && origin.is_none() {
            return Err(SolidError::Unsupported {
                operation: OP,
                reason: "an analytic surface without its analytic data",
            });
        }
        if let Some(o) = origin {
            let far = o.x.abs().max(o.y.abs()).max(o.z.abs());
            form_err += gamma(32) * (2.0 * net_size + far);
        }
        let patches = decompose_to_bez_with_poll(nurb, &poll)?;
        // the patches' knot range
        let (mut ulo, mut uhi, mut vlo, mut vhi) = (
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
        );
        for patch in patches.iter().flatten() {
            poll()?;
            let (uk, vk) = (patch.u_knots(), patch.v_knots());
            for &u in uk {
                ulo = ulo.min(u);
                uhi = uhi.max(u);
            }
            for &v in vk {
                vlo = vlo.min(v);
                vhi = vhi.max(v);
            }
        }
        Ok(Self {
            patches,
            form_err,
            weight_err,
            apart: false,
            slack,
            range: [ulo, uhi, vlo, vhi],
        })
    }

    /// [`surface_distance_lower_bound`] on these patches: the same bound, for a caller that
    /// bounds the distance from many points to one surface without decomposing it for each.
    ///
    /// # Errors
    ///
    /// As [`surface_distance_lower_bound`]'s, but for making the patches.
    pub fn distance_lower_bound(
        &self,
        uv_box: Option<&Extent2d>,
        p: Point3,
        want: f64,
    ) -> Result<f64> {
        validate_distance_request(p, want)?;
        let (pieces, slack) = self.pieces_about(uv_box, p)?;
        let want_net = want + slack;
        let mut made = pieces.len();
        let mut heap: BinaryHeap<Piece> = pieces.into_iter().collect();
        let off = |lower: f64| (lower - slack).max(0.0);
        loop {
            // (empty only at the start, for a box within the range's rounding but past every
            // patch, or a decomposition with no patch: each piece popped later is bounded or
            // replaced by its quarters)
            let nearest = heap
                .pop()
                .ok_or_else(|| SolidError::query(OP, QueryFailure::NoPatchInBox))?;
            if nearest.lower >= want_net || made >= MAX_PATCHES {
                return Ok(off(nearest.lower));
            }
            // the piece's centre is a point of the net over the box: nearer than the target,
            // no bound reaches it
            let (centre, _) = nearest.centre();
            if (centre[0] * centre[0] + centre[1] * centre[1] + centre[2] * centre[2]).sqrt()
                < want_net
            {
                return Ok(off(nearest.lower));
            }
            for q in nearest.quarters()? {
                heap.push(q);
            }
            made += 4;
        }
    }

    /// The pieces of the surface over `uv_box` about `p`, and the slack, exactly as
    /// [`pieces_about`] gives them.
    ///
    /// # Errors
    ///
    /// As [`pieces_about`]'s for the box and the point.
    pub fn pieces_about(&self, uv_box: Option<&Extent2d>, p: Point3) -> Result<(Vec<Piece>, f64)> {
        self.pieces_about_with_poll(uv_box, p, || Ok(()))
    }

    /// Also poll the caller's work limit before reading each patch.
    pub(crate) fn pieces_about_with_poll(
        &self,
        uv_box: Option<&Extent2d>,
        p: Point3,
        mut poll: impl FnMut() -> Result<()>,
    ) -> Result<(Vec<Piece>, f64)> {
        if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
            return Err(SolidError::invalid_input(OP, "point not finite"));
        }
        let Self {
            patches,
            slack,
            range: [ulo, uhi, vlo, vhi],
            ..
        } = self;
        let (slack, ulo, uhi, vlo, vhi) = (*slack, *ulo, *uhi, *vlo, *vhi);
        let dom = uv_box.filter(|d| {
            let (lo, hi) = (d.min(), d.max());
            lo.x < hi.x && lo.y < hi.y
        });
        if let Some(d) = dom {
            let (lo, hi) = (d.min(), d.max());
            // the box's ends within the rounding of the knots they were made from
            let du = 8.0 * f64::EPSILON * (ulo.abs() + uhi.abs());
            let dv = 8.0 * f64::EPSILON * (vlo.abs() + vhi.abs());
            if !(lo.x >= ulo - du && hi.x <= uhi + du && lo.y >= vlo - dv && hi.y <= vhi + dv) {
                return Err(SolidError::invalid_input(
                    OP,
                    "a UV box outside its surface's patches",
                ));
            }
        }
        // (the room is only asked for once: a failed reservation leaves the pushes to grow it)
        let mut pieces = Vec::new();
        let _ = pieces.try_reserve_exact(patches.iter().map(Vec::len).sum());
        for patch in patches.iter().flatten() {
            poll()?;
            let [u0, u1, v0, v1] = knots_of(patch)?;
            // the part of the patch inside the UV box, in the patch's [0, 1]^2
            let mut part = WHOLE;
            if let Some(d) = dom {
                let (dlo, dhi) = (d.min(), d.max());
                if dhi.x <= u0 || dlo.x >= u1 || dhi.y <= v0 || dlo.y >= v1 {
                    continue;
                }
                let a0 = ((dlo.x - u0) / (u1 - u0)).max(0.0);
                let a1 = ((dhi.x - u0) / (u1 - u0)).min(1.0);
                let b0 = ((dlo.y - v0) / (v1 - v0)).max(0.0);
                let b1 = ((dhi.y - v0) / (v1 - v0)).min(1.0);
                // each end and the restriction's own split parameters ((u1 - u0) / (1 - u0))
                // round within 3 u of the unit interval: 8 EPSILON (16 u) each way covers them
                part = [
                    (a0 - 8.0 * f64::EPSILON).max(0.0),
                    (a1 + 8.0 * f64::EPSILON).min(1.0),
                    (b0 - 8.0 * f64::EPSILON).max(0.0),
                    (b1 + 8.0 * f64::EPSILON).min(1.0),
                ];
            }
            pieces.push(self.piece(patch, [u0, u1, v0, v1], part, p)?);
        }
        Ok((pieces, slack))
    }

    /// Every patch's rectangle in the surface's parameters, in the order of the patches, as the
    /// piece of the whole patch carries it ([`Self::piece_about`], and [`Self::pieces_about`]
    /// without a box): the patches' knot lines, without translating a patch.
    ///
    /// # Errors
    ///
    /// A defect for a patch without its knots.
    pub(crate) fn rectangles(&self) -> Result<Vec<[f64; 4]>> {
        self.patches
            .iter()
            .flatten()
            .map(|patch| Ok(rectangle(knots_of(patch)?, WHOLE)))
            .collect()
    }

    /// The piece of the whole patch `index` (in the order of [`Self::rectangles`]) about `p`,
    /// exactly as [`Self::pieces_about`] without a box gives it: for a caller that reads a few
    /// patches of a surface of many.
    ///
    /// # Errors
    ///
    /// As [`Self::pieces_about`]'s for the point and the patch; a defect for an index past the
    /// patches (the callers take it from [`Self::rectangles`]).
    pub(crate) fn piece_about(&self, index: usize, p: Point3) -> Result<Piece> {
        if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
            return Err(SolidError::invalid_input(OP, "point not finite"));
        }
        let patch = self
            .patches
            .iter()
            .flatten()
            .nth(index)
            .ok_or_else(|| {
                SolidError::query(OP, QueryFailure::Defect { why: "a patch index past the patches, though the index is a rectangle's of the same patches" })
            })?;
        self.piece(patch, knots_of(patch)?, WHOLE, p)
    }

    /// The same patches, whose pieces count the point times the error of the weights alone
    /// ([`Self::weight_err`]) where that is less than the form's: nothing for a net without
    /// weights. Only the proof of a wall asks for it (`query::contact::clearance`). Another error
    /// moves a bound's last digits, so every other caller keeps the one it had, to the bit
    /// (#39522: `goldens`' `wr56_stitched_rows_are_covered_and_checked`).
    #[must_use]
    pub(crate) const fn weights_apart(mut self) -> Self {
        self.apart = true;
        self
    }

    /// The bound of a piece's weights alone, before it is halved; 0 where all of them are one.
    #[must_use]
    pub(crate) const fn weight_err(&self) -> f64 {
        self.weight_err
    }

    /// The slack every distance from the pieces is to lose (as [`Self::pieces_about`] returns
    /// it).
    #[must_use]
    pub(crate) fn slack(&self) -> f64 {
        self.slack
    }

    /// `patch`'s piece about `p`, restricted to `part` of its `[0, 1]^2` (`[a0, a1, b0, b1]`;
    /// [`WHOLE`] for all of it); `knots` its knot ranges ([`knots_of`]).
    fn piece(
        &self,
        patch: &crate::nurbs::srf_basic::Surface,
        knots: [f64; 4],
        part: [f64; 4],
        p: Point3,
    ) -> Result<Piece> {
        let [a0, a1, b0, b1] = part;
        let (pu, pv) = patch.degrees();
        let mut c = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        let count = patch.rows().map(<[_]>::len).sum();
        for v in &mut c {
            let _ = v.try_reserve_exact(count);
        }
        let mut err = 0.0_f64;
        let p_size = p.x.abs().max(p.y.abs()).max(p.z.abs());
        for prow in patch.rows() {
            for q in prow {
                if q.z == NOZ {
                    return Err(SolidError::Unsupported {
                        operation: OP,
                        reason: "a 2D form",
                    });
                }
                let w = if q.w == NOW { 1.0 } else { q.w };
                // H - p W, each rounded within gamma_2 of its terms
                let t = [q.x - p.x * w, q.y - p.y * w, q.z - p.z * w];
                for (h, o) in [q.x, q.y, q.z].into_iter().zip([p.x, p.y, p.z]) {
                    err = err.max(gamma(2) * (h.abs() + (o * w).abs()));
                }
                for (dst, v) in c.iter_mut().zip([t[0], t[1], t[2], w]) {
                    dst.push(v);
                }
            }
        }
        // the form's error in H and, `p` times, in W: as if W had the form's too, or its own
        let form = if self.apart {
            self.form_err + p_size * self.weight_err.min(self.form_err)
        } else {
            self.form_err * (1.0 + p_size)
        };
        err += form * (1.0 + gamma(2));
        let [cx, cy, cz, cw] = c;
        let h = [
            Bernstein2::new(pu, pv, cx)?,
            Bernstein2::new(pu, pv, cy)?,
            Bernstein2::new(pu, pv, cz)?,
            Bernstein2::new(pu, pv, cw)?,
        ];
        let h = if part == WHOLE {
            h
        } else {
            // four de Casteljau levels at most, on the coefficients before them
            let largest = h
                .iter()
                .map(Bernstein2::max_abs_coefficient)
                .fold(0.0_f64, f64::max);
            err += gamma(4 * (2 * (pu + pv) + 4)) * (largest + err);
            h.map(|x| x.restrict(a0, a1, b0, b1))
        };
        // A side of a part is mapped to the unit interval, cut there and mapped back: the quotient,
        // the cut's own quotient, the difference, the product and the sum are each rounded once, by
        // at most half an epsilon of the knots' size (#40645 review)
        let [u0, u1, v0, v1] = knots;
        let off = [
            restricted_off(a0 <= 0.0 && a1 >= 1.0, u0, u1),
            restricted_off(b0 <= 0.0 && b1 >= 1.0, v0, v1),
        ];
        Ok(Piece {
            off,
            ..Piece::new(h, err, 0, rectangle(knots, part))?
        })
    }
}

/// How far a side of a part of the knots `from` to `to` may lie from the parameter told for it, nothing
/// where the part is the `whole`. Never less than the smallest number, below which nothing rounds by a
/// share of itself, as in [`Piece::off_cut`] (#39522 review). Pinned by
/// `a_part_among_the_smallest_numbers_has_room_for_its_rounding`.
fn restricted_off(whole: bool, from: f64, to: f64) -> f64 {
    if whole {
        0.0
    } else {
        (8.0 * f64::EPSILON * (from.abs() + to.abs())).max(f64::from_bits(1))
    }
}

/// The whole of a patch's `[0, 1]^2`, as `[a0, a1, b0, b1]`.
const WHOLE: [f64; 4] = [0.0, 1.0, 0.0, 1.0];

/// `patch`'s knot range, `[u0, u1, v0, v1]`.
fn knots_of(patch: &crate::nurbs::srf_basic::Surface) -> Result<[f64; 4]> {
    let (uk, vk) = (patch.u_knots(), patch.v_knots());
    let (Some(&u0), Some(&u1), Some(&v0), Some(&v1)) =
        (uk.first(), uk.last(), vk.first(), vk.last())
    else {
        return Err(SolidError::query(OP, QueryFailure::Defect { why: "a patch of the surface's Bézier decomposition has no knots, though the decomposition gives each patch the knots of its span" }));
    };
    Ok([u0, u1, v0, v1])
}

/// The rectangle in the surface's parameters of `part` (`[a0, a1, b0, b1]` of `[0, 1]^2`) of the
/// patch over `knots` (`[u0, u1, v0, v1]`). At the patch's own ends these are the knots, to the last
/// digit: `u0 + (u1 - u0)` need not be `u1`, and two patches of a line are told to meet at it by its
/// parameter (#39522 review, `a_crease_is_seen_wherever_its_parameters_start`).
fn rectangle([u0, u1, v0, v1]: [f64; 4], [a0, a1, b0, b1]: [f64; 4]) -> [f64; 4] {
    let at = |from: f64, to: f64, part: f64| {
        if part >= 1.0 {
            to
        } else {
            from + part * (to - from)
        }
    };
    [
        at(u0, u1, a0),
        at(u0, u1, a1),
        at(v0, v1, b0),
        at(v0, v1, b1),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::vector2d::{Point2, Vec2};
    use crate::math::det;
    use crate::math::Vec3;
    use crate::primitive::api_primitives::{create_box, create_cylinder, create_sphere};
    use crate::query::api_queries::face_bounding_box;
    use crate::query::distance_bound::face_distance_lower_bound;
    use crate::query::exact::{distance2, le, Exact, Samples};
    use crate::surface::plane::Plane;
    use crate::topology::brep::p1 as brep_p1;
    use crate::topology::{Brep, FaceId};

    /// Point-to-rectangle distance with exact clamped differences, including corners.
    fn rectangle_distance2(p: Point3, lo: Point3, hi: Point3) -> Exact {
        let nearest = Point3::new(
            p.x.clamp(lo.x, hi.x),
            p.y.clamp(lo.y, hi.y),
            p.z.clamp(lo.z, hi.z),
        );
        distance2(p, nearest)
    }

    /// The first binary64 `want` above `sqrt(norm2)-radius`, without taking a root.
    /// Every fixture's distance is positive and below 8; 64 is only a bisection
    /// bracket. A huge target could stop immediately at a non-nearest patch centre.
    fn want_above_exact_distance(norm2: &Exact, radius: f64) -> f64 {
        let above = |want| {
            Exact::of(want)
                .add(&Exact::of(radius))
                .square()
                .sub(norm2)
                .sign()
                == Ordering::Greater
        };
        let (mut lo, mut hi) = (0.0_f64, 64.0_f64);
        assert!(!above(lo) && above(hi));
        while lo.next_up() < hi {
            let mid = lo + (hi - lo) * 0.5;
            if above(mid) {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        hi
    }

    /// Axis-aligned box faces: `bound^2 <= distance^2` exactly, before and after
    /// refinement, at the origin and at coordinate scale `2^20`.
    #[test]
    fn rectangle_bounds_stay_below_exact_distances() {
        let mut rng = Samples::new();
        let mut k = Kernel::default();
        // Two scales isolate ordinary and far analytic constants;
        // eight points per scale cover face interiors, edges and corners.
        // Coordinate scale 2^29 is covered by the nonanalytic bilinear sheet in
        // extracted_and_restricted_bounds_stay_below_the_exact_plane below.
        for scale in [0.0, det::powi(2.0_f64, 20)] {
            // Dyadic origins with short mantissas ensure adding 16 is exact. A
            // full-mantissa origin alone would not guarantee this across a binade.
            let c = Point3::new(1.5 * scale, -scale, scale * 0.5);
            // api_primitives::xy_frame is the identity frame translated to c;
            // box_faces uses the Y,Z axes on the x side, domains [0,16]^2, and
            // translates the opposite plane by X*16. No rotated-frame rounding.
            let side = 16.0;
            let b = create_box(&mut k, c, side, side, side).unwrap();
            let x = c.x + side;
            assert_eq!(
                Exact::of(c.x)
                    .add(&Exact::of(side))
                    .sub(&Exact::of(x))
                    .sign(),
                Ordering::Equal
            );
            let f = faces(&b)
                .into_iter()
                .min_by(|&a, &bface| {
                    let cost = |f| {
                        let bx = face_bounding_box(&k, &b, f, true).unwrap();
                        (bx.min().x - x).abs() + (bx.max().x - x).abs()
                    };
                    cost(a).total_cmp(&cost(bface))
                })
                .unwrap();
            let face = b.face(f).unwrap();
            let surf = face.surface.as_ref().unwrap();
            let lo = Point3::new(x, c.y, c.z);
            let hi = Point3::new(x, c.y + side, c.z + side);
            for i in 0..8 {
                let p = Point3::new(
                    if i == 0 {
                        x.next_up()
                    } else {
                        x + rng.mantissa()
                    },
                    c.y + if i % 2 == 0 { 8.0 } else { -rng.mantissa() },
                    c.z + if i % 3 == 0 { 18.0 } else { rng.mantissa() },
                );
                let exact2 = rectangle_distance2(p, lo, hi);
                // The second target is only one float beyond the exact distance,
                // so an off-centre projection requires subdivision, up to the cap.
                for want in [0.0, want_above_exact_distance(&exact2, 0.0)] {
                    for bound in [
                        face_distance_lower_bound(&k, &b, f, p, want).unwrap(),
                        surface_distance_lower_bound(&k, surf, Some(&face.uv_domain), p, want)
                            .unwrap(),
                    ] {
                        assert!(bound >= 0.0);
                        le(&Exact::of(bound).square(), &exact2);
                    }
                }
            }
        }
    }

    /// Outside a sphere, `bound <= |p-c|-r` iff `(bound+r)^2 <= |p-c|^2`;
    /// both the addition and each coordinate difference are exact expansions.
    #[test]
    fn sphere_bounds_stay_below_exact_distances() {
        let mut rng = Samples::new();
        let mut k = Kernel::default();
        // Coordinate scale 2^29 is covered by the nonanalytic bilinear sheet below;
        // these analytic sphere fixtures exercise scales through 2^20.
        for scale in [0.0, det::powi(2.0_f64, 20)] {
            let c = Point3::new(scale * rng.mantissa(), -scale, scale * 0.5);
            let radius = rng.mantissa();
            let b = create_sphere(&mut k, c, radius).unwrap();
            for _ in 0..16 {
                let p = c + Point3::new(
                    2.0 * rng.mantissa(),
                    -2.0 * rng.mantissa(),
                    2.0 * rng.mantissa(),
                );
                let exact2 = distance2(p, c);
                assert_eq!(
                    exact2.sub(&Exact::of(radius).square()).sign(),
                    Ordering::Greater,
                    "the outside-sphere inequality requires |p-c| > radius"
                );
                // Taking the minimum covers the complete sphere, rather than claiming
                // that every trimmed face has the whole sphere's distance.
                for want in [0.0, want_above_exact_distance(&exact2, radius)] {
                    let bound = faces(&b)
                        .into_iter()
                        .map(|f| face_distance_lower_bound(&k, &b, f, p, want).unwrap())
                        .fold(f64::INFINITY, f64::min);
                    assert!(bound >= 0.0);
                    le(&Exact::of(bound).add(&Exact::of(radius)).square(), &exact2);
                }
            }
        }
    }

    /// Exact de Casteljau evaluation on expansions; convex weights are formed exactly.
    fn exact_eval(h: &Bernstein2, u: f64, v: f64) -> Exact {
        fn curve(mut c: Vec<Exact>, t: f64) -> Exact {
            let complement = Exact::of(1.0).sub(&Exact::of(t));
            while c.len() > 1 {
                c = c
                    .windows(2)
                    .map(|w| w[0].mul(&complement).add(&w[1].scale(t)))
                    .collect();
            }
            c.pop().unwrap()
        }
        curve(
            h.coefficients()
                .chunks_exact(h.degrees().1 + 1)
                .map(|r| curve(r.iter().copied().map(Exact::of).collect(), v))
                .collect(),
            u,
        )
    }

    /// A rational point `(X,Y,Z)/W`: `bound^2 W^2 <= X^2+Y^2+Z^2`,
    /// so neither projection nor the reference norm is rounded.
    fn below_homogeneous_point(bound: f64, p: &[Exact; 4]) {
        assert_eq!(p[3].sign(), Ordering::Greater);
        let norm2 = p[..3]
            .iter()
            .fold(Exact::of(0.0), |s, x| s.add(&x.square()));
        le(&Exact::of(bound).square().mul(&p[3].square()), &norm2);
    }

    /// Constant and bicubic positive-weight nets: the hull bound is no larger than
    /// every exactly projected control point or exactly evaluated patch sample.
    #[test]
    fn hull_bounds_stay_below_exact_rational_points() {
        let mut rng = Samples::new();
        // 128 nets of each degree. Constant nets make the box tight; almost-constant
        // bicubics make the tilted support tight and also exercise summation of u.
        for degree in [0, 1, 3] {
            for _ in 0..128 {
                let base = [rng.mantissa(), -rng.mantissa(), rng.mantissa()];
                let count = (degree + 1) * (degree + 1);
                let weights: Vec<_> = (0..count).map(|_| rng.mantissa()).collect();
                let h = std::array::from_fn(|axis| {
                    Bernstein2::new(
                        degree,
                        degree,
                        weights
                            .iter()
                            .map(|&w| {
                                if axis == 3 {
                                    w
                                } else {
                                    // 2^-40 is above ulps but keeps the support nearly
                                    // attained, rather than testing a loose hull only.
                                    base[axis] * w + rng.mantissa() * det::powi(2.0_f64, -40)
                                }
                            })
                            .collect(),
                    )
                    .unwrap()
                });
                for err in [0.0, gamma(2)] {
                    let bound = hull_bound(&h, err).unwrap();
                    assert!(bound >= 0.0);
                    for i in 0..count {
                        let point =
                            std::array::from_fn(|axis| Exact::of(h[axis].coefficients()[i]));
                        below_homogeneous_point(bound, &point);
                        // An allowed coefficient perturbation towards the origin,
                        // with increased weight: directly exercises quotient widening.
                        let perturbed = std::array::from_fn(|axis| {
                            let x = h[axis].coefficients()[i];
                            Exact::of(x).add(&Exact::of(if axis == 3 {
                                err
                            } else {
                                -err.copysign(x)
                            }))
                        });
                        below_homogeneous_point(bound, &perturbed);
                    }
                    // Dyadic corners, centre and off-centre samples; exact evaluation
                    // also checks the interior where the hull support is attained.
                    for (u, v) in [(0.0, 0.0), (1.0, 1.0), (0.5, 0.5), (0.25, 0.75)] {
                        below_homogeneous_point(
                            bound,
                            &std::array::from_fn(|axis| exact_eval(&h[axis], u, v)),
                        );
                    }
                }
            }
        }
    }

    /// Interior-knot extraction and non-dyadic UV restriction of a planar spline:
    /// `bound^2 <= (p.z-height)^2` exactly, with the projection inside the rectangle.
    #[test]
    fn extracted_and_restricted_bounds_stay_below_the_exact_plane() {
        let k = Kernel::default();
        let mut rng = Samples::new();
        // Two extraction scales and one very far bilinear scale, each with 16
        // full-mantissa heights. The extraction charge carried through translation
        // would leave weights unproved at the largest scale, so the bilinear case
        // isolates translation/restriction there without an extraction charge.
        for scale in [1.0, det::powi(2.0_f64, 20), det::powi(2.0_f64, 29)] {
            for _ in 0..16 {
                let height = rng.mantissa() * scale;
                let points: Vec<_> = [0.0, 1.0, 3.0, 4.0]
                    .into_iter()
                    .flat_map(|x| [Point3::new(x, 0.0, height), Point3::new(x, 2.0, height)])
                    .collect();
                let net = if scale == det::powi(2.0_f64, 29) {
                    BSplineSurface::create_bilinear_surface(
                        Point3::new(0.0, 0.0, height),
                        Point3::new(4.0, 0.0, height),
                        Point3::new(0.0, 2.0, height),
                        Point3::new(4.0, 2.0, height),
                    )
                    .unwrap()
                } else {
                    // Interior multiplicity 1 is below degree 2: extraction inserts.
                    BSplineSurface::create_canonical(&CanonicalSurfaceData {
                        u_degree: 2,
                        v_degree: 1,
                        control_points: &points,
                        form: BSplineSurfaceForm::Unspecified,
                        u_multiplicities: &[3, 1, 3],
                        v_multiplicities: &[2, 2],
                        u_knots: &[0.0, 0.5, 1.0],
                        v_knots: &[0.0, 1.0],
                        knot_type: KnotType::Unspecified,
                        weights: None,
                        uv_domain: None,
                    })
                    .unwrap()
                };
                let surf = Surface::from(net);
                let mut restricted = Extent2d::default();
                // 0.1 and 0.9 force rounded restriction ratios; symmetry retains
                // the point (2,1,height), whose distance is the exact normal gap.
                restricted.set_min_max_coords(0.1, 0.1, 0.9, 0.9).unwrap();
                let p = Point3::new(2.0, 1.0, height + rng.mantissa());
                let exact2 = Exact::of(p.z).sub(&Exact::of(height)).square();
                for uv in [None, Some(&restricted)] {
                    // Zero asks for the initial bound; the first float above the
                    // exact gap exercises refinement on the two-span net.
                    for want in [0.0, want_above_exact_distance(&exact2, 0.0)] {
                        let bound = surface_distance_lower_bound(&k, &surf, uv, p, want).unwrap();
                        le(&Exact::of(bound).square(), &exact2);
                    }
                }
            }
        }
    }

    /// #34749: halves along `u` cut along `v` are the quarters: the same coefficients over the same
    /// rectangles, the rounding of both levels added to the error.
    #[test]
    fn halves_of_halves_are_the_quarters() {
        let net = |f: fn(f64, f64) -> f64| {
            let at = |i: i32| (f64::from(i / 4), f64::from(i % 4));
            let c = (0..12).map(at).map(|(i, j)| f(i, j)).collect();
            Bernstein2::new(2, 3, c).unwrap()
        };
        let h = [
            net(|i, j| 3.0 * i + 0.1 * j),
            net(|i, j| 2.0 * j - 0.3 * i * j),
            net(|i, j| 0.7 * i * i - 0.2 * j * j),
            net(|i, j| 1.0 + 0.1 * i + 0.05 * j),
        ];
        let whole = Piece::new(h, 1e-15, 0, [0.0, 2.0, 1.0, 5.0]).unwrap();
        let halves = whole.halves(true).unwrap();
        let twice = halves.iter().flat_map(|p| p.halves(false).unwrap());
        for (half, quarter) in twice.zip(whole.quarters().unwrap()) {
            assert_eq!(half.h, quarter.h);
            assert_eq!(half.uv, quarter.uv);
            assert!(half.err > whole.err);
        }
    }

    /// (#40645 review) The same among the smallest numbers there are: between the first and the second
    /// the middle is told as the second, and a share of them is nothing.
    #[test]
    fn a_cut_among_the_smallest_numbers_lies_in_the_rectangles_of_both_parts() {
        let one = |c: [f64; 4]| Bernstein2::new(1, 1, c.to_vec()).unwrap();
        let h = [
            one([0.0, 0.0, 1.0, 1.0]),
            one([0.0, 1.0, 0.0, 1.0]),
            one([3.0; 4]),
            one([1.0; 4]),
        ];
        let [from, to] = [1, 2].map(f64::from_bits);
        let whole = Piece::new(h, 0.0, 0, [from, to, from, to]).unwrap();
        for along_u in [true, false] {
            let ends = |p: &Piece| {
                let [u0, u1, v0, v1] = p.around();
                if along_u {
                    [u0, u1]
                } else {
                    [v0, v1]
                }
            };
            let [low, high] = whole.halves(along_u).unwrap();
            let ([a0, a1], [b0, b1]) = (ends(&low), ends(&high));
            assert!(a0 <= from && to <= a1, "the first half: {a0:e} {a1:e}");
            assert!(b0 <= from && to <= b1, "the second half: {b0:e} {b1:e}");
        }
    }

    /// (#39522 review) The part from 2 to 4 of knots from 1 to 6 times the smallest number there is: the
    /// share its side is cut at stands for a parameter a little below 2, which only a step of that size
    /// takes in. A whole patch is not cut, so its sides stand.
    #[test]
    fn a_part_among_the_smallest_numbers_has_room_for_its_rounding() {
        let [least, from, side, to] = [1, 1, 2, 6].map(f64::from_bits);
        let share = (side - from) / (to - from);
        assert!(share < 0.2 + f64::EPSILON && 8.0 * f64::EPSILON * (from + to) == 0.0);
        assert_eq!(restricted_off(false, from, to), least);
        assert_eq!(restricted_off(true, from, to), 0.0);
        let off = restricted_off(false, 1.0, 2.0);
        assert!((24.0 * f64::EPSILON..1e-13).contains(&off));
    }

    /// #39522 (review): a piece is cut at the middle of its parameters, which lies between two doubles
    /// where they span five of them: at 1 + 2.5 of their steps, while the sides of the parts' own
    /// rectangles lie at 1 + 2. A trim curve between the two was told to pass beside the first part. The
    /// rectangles a trim is held against take in the middle itself, however the piece is cut.
    #[test]
    fn a_cut_between_two_doubles_lies_in_the_rectangles_of_both_parts() {
        let one = |c: [f64; 4]| Bernstein2::new(1, 1, c.to_vec()).unwrap();
        let h = [
            one([0.0, 0.0, 1.0, 1.0]),
            one([0.0, 1.0, 0.0, 1.0]),
            one([3.0; 4]),
            one([1.0; 4]),
        ];
        let step = f64::EPSILON;
        let (from, to) = (1.0, 1.0 + 5.0 * step);
        let whole = Piece::new(h, 0.0, 0, [from, to, from, to]).unwrap();
        assert_eq!(whole.around(), whole.uv, "nothing is cut yet");
        let (below, above) = (1.0 + 2.0 * step, 1.0 + 3.0 * step);
        for along_u in [true, false] {
            let along = |p: &Piece| {
                let [u0, u1, v0, v1] = p.around();
                if along_u {
                    ([u0, u1], [v0, v1])
                } else {
                    ([v0, v1], [u0, u1])
                }
            };
            let [low, high] = whole.halves(along_u).unwrap();
            let (([a0, a1], across), ([b0, b1], _)) = (along(&low), along(&high));
            assert!(
                a0 <= from && above <= a1,
                "the first half along u {along_u}: {a0} {a1}"
            );
            assert!(
                b0 <= below && to <= b1,
                "the second half along u {along_u}: {b0} {b1}"
            );
            assert_eq!(across, [from, to], "not cut that way");
        }
        for (i, part) in whole.quarters().unwrap().iter().enumerate() {
            let [u0, u1, v0, v1] = part.around();
            for (first, a, b) in [(i < 2, u0, u1), (i % 2 == 0, v0, v1)] {
                let holds = if first {
                    a <= from && above <= b
                } else {
                    a <= below && to <= b
                };
                assert!(holds, "quarter {i}: {a} {b}");
            }
        }
    }

    /// #39522: a net without weights is off by no more about a point 91 from the origin than about the
    /// origin itself, but for the rounding of the difference: all its weights are one exactly, so the
    /// point times one is not off. Counted as if they were off as much as a coordinate, the error was
    /// 92 times the form's; the patches of every other caller still count it so.
    #[test]
    fn the_error_of_a_net_without_weights_does_not_grow_with_the_point() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::CPoint;
        let row = |i: i32| {
            let at = |j: i32| {
                let (x, y) = (182.0 - 30.0 * f64::from(i), 9.0 * f64::from(j));
                CPoint::new(x, y, f64::from(i * j), NOW)
            };
            (0..4).map(at).collect::<Vec<_>>()
        };
        let net = (0..5).map(row).collect();
        let u = vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0];
        let v = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let net = crate::nurbs::srf_basic::Surface::new(net, 3, 3, u, v).unwrap();
        let net = Surface::from(BSplineSurface::from_nurb(net, false));
        let patches = BezierPatches::of(&Kernel::default(), &net).unwrap();
        let most = |patches: &BezierPatches, p: Point3| {
            let (pieces, _) = patches.pieces_about(None, p).unwrap();
            assert_eq!(pieces.len(), 2);
            pieces.iter().fold(0.0_f64, |m, p| m.max(p.err))
        };
        let out = Point3::new(91.0, 0.0, 0.0);
        let shared = most(&patches, out);
        let patches = patches.weights_apart();
        let (here, there) = (most(&patches, Point3::ZERO), most(&patches, out));
        assert!(here > 0.0 && there < 2.0 * here, "{here} {there}");
        assert!(shared > 50.0 * here, "{here} {shared}");
    }

    /// Each quarter's coefficient error encloses exact midpoint de Casteljau,
    /// independently of the other hull charges which could hide this rounding.
    #[test]
    fn quarters_enclose_exact_subdivision_coefficients() {
        // Bernstein2::rows chunks by dv+1, so (i,j) lives at i*(dv+1)+j.
        // Piece::quarters splits u, then v and returns [ll,lr,rl,rr].
        // split_1d computes (1-t)*a+t*b, hence at t=1/2 both products
        // are exact in this normal-range corpus; its sum has the same rounding
        // as (a+b)*1/2. The oracle computes that sum exactly before scaling.
        fn split(c: &[Exact]) -> (Vec<Exact>, Vec<Exact>) {
            let mut c = c.to_vec();
            let (mut l, mut r) = (Vec::new(), Vec::new());
            while !c.is_empty() {
                l.push(c.first().unwrap().clone());
                r.push(c.last().unwrap().clone());
                c = c.windows(2).map(|w| w[0].add(&w[1]).scale(0.5)).collect();
            }
            r.reverse();
            (l, r)
        }
        fn exact_quarters(h: &Bernstein2) -> [Vec<Exact>; 4] {
            let (du, dv) = h.degrees();
            let mut halves = [Vec::new(), Vec::new()];
            for j in 0..=dv {
                let column: Vec<_> = (0..=du)
                    .map(|i| Exact::of(h.coefficients()[i * (dv + 1) + j]))
                    .collect();
                let (l, r) = split(&column);
                halves[0].push(l);
                halves[1].push(r);
            }
            let mut out = std::array::from_fn(|_| Vec::new());
            for (side, columns) in halves.iter().enumerate() {
                for i in 0..=du {
                    let row: Vec<_> = columns.iter().map(|c| c[i].clone()).collect();
                    let (l, r) = split(&row);
                    out[2 * side].extend(l);
                    out[2 * side + 1].extend(r);
                }
            }
            out
        }
        let mut rng = Samples::new();
        // 32 nets of each degree through 4: repeated averaging builds residuals
        // across multiple levels while leaving the exact oracle small.
        for degree in 1..=4 {
            for _ in 0..32 {
                let h = std::array::from_fn(|_| {
                    Bernstein2::new(
                        degree,
                        degree,
                        (0..(degree + 1) * (degree + 1))
                            .map(|_| rng.mantissa())
                            .collect(),
                    )
                    .unwrap()
                });
                let exact = h.each_ref().map(exact_quarters);
                let quarters = Piece::new(h, 0.0, 0, [0.0, 1.0, 0.0, 1.0])
                    .unwrap()
                    .quarters()
                    .unwrap();
                for (q, quarter) in quarters.iter().enumerate() {
                    for (axis, component) in quarter.h.iter().enumerate() {
                        for (rounded, reference) in
                            component.coefficients().iter().zip(&exact[axis][q])
                        {
                            let error = Exact::of(*rounded).sub(reference);
                            le(&error, &Exact::of(quarter.err));
                            le(&Exact::of(-quarter.err), &error);
                        }
                    }
                }
            }
        }
    }

    /// The homogeneous coefficients `X W, Y W, Z W, W` of `s`'s stored net, row by row.
    fn stored_net(k: &Kernel, s: &Surface) -> [Vec<f64>; 4] {
        let form = as_b_spline(k, s).unwrap().unwrap();
        let mut c: [Vec<f64>; 4] = std::array::from_fn(|_| Vec::new());
        for row in form.gw_nurb().unwrap().rows() {
            for q in row {
                let w = if q.w == NOW { 1.0 } else { q.w };
                for (dst, v) in c.iter_mut().zip([q.x, q.y, q.z, w]) {
                    dst.push(v);
                }
            }
        }
        c
    }

    fn unit(v: [f64; 3]) -> [f64; 3] {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        [v[0] / l, v[1] / l, v[2] / l]
    }

    fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    }

    /// A plane placed 2^10 to 2^30 out whose face lies near the origin, the point just off
    /// it: the form's corners `O + u X + v Y` round on the size of the placement, far above
    /// the face's coordinates and the point's, and only the analytic term
    /// (`gamma_32 (2 M + |O|)`) charges that. Exact, with the stored axes `X`, `Y` and
    /// `N = X x Y`: `bound^2 |N|^2 <= ((p - O) . N)^2`, the face's foot inside its box.
    #[test]
    fn a_plane_placed_far_away_is_bounded_below_its_definition() {
        let k = Kernel::default();
        let mut rng = Samples::new();
        // 256 planes: placements 2^10 to 2^30 out, faces 2^-3 to 2^3 wide, distances
        // 2^-10 to 2^3, signs and tilts from the sample index.
        for i in 0..256_i32 {
            let sign = |bit: i32| if (i >> bit) & 1 == 0 { 1.0 } else { -1.0 };
            let n = unit([
                sign(0) * rng.mantissa(),
                sign(1) * rng.mantissa(),
                rng.mantissa(),
            ]);
            let x = unit(cross(n, [rng.mantissa(), -rng.mantissa(), rng.mantissa()]));
            let y = cross(n, x);
            let far = det::powi(2.0_f64, 10 + i % 21);
            let (s0, t0) = (
                sign(2) * rng.mantissa() * far,
                sign(3) * rng.mantissa() * far,
            );
            let c = rng.mantissa() * det::powi(2.0_f64, (i / 3) % 9 - 4);
            let o = Point3::new(
                -s0 * x[0] - t0 * y[0] + c * n[0],
                -s0 * x[1] - t0 * y[1] + c * n[1],
                -s0 * x[2] - t0 * y[2] + c * n[2],
            );
            let half = rng.mantissa() * det::powi(2.0_f64, (i / 5) % 7 - 3);
            let dom = Extent2d::from_bounds(s0 - half, t0 - half, s0 + half, t0 + half);
            let plane = Plane::new(
                o,
                Vec3::new(x[0], x[1], x[2]),
                Vec3::new(y[0], y[1], y[2]),
                Vec2::new(1.0, 1.0),
                &dom,
            );
            let pos = *plane.position();
            let s = Surface::from(plane);
            let d = c + rng.mantissa() * det::powi(2.0_f64, (i / 7) % 14 - 10);
            let p = Point3::new(d * n[0], d * n[1], d * n[2]);
            let (o, xs, ys) = (pos.origin(), pos.x_axis(), pos.y_axis());
            let (xs, ys) = ([xs.x, xs.y, xs.z], [ys.x, ys.y, ys.z]);
            let normal: [Exact; 3] = std::array::from_fn(|j| {
                let (a, b) = ((j + 1) % 3, (j + 2) % 3);
                Exact::of(xs[a])
                    .scale(ys[b])
                    .sub(&Exact::of(xs[b]).scale(ys[a]))
            });
            let (pv, ov) = ([p.x, p.y, p.z], [o.x, o.y, o.z]);
            let mut height = Exact::of(0.0);
            let mut n2 = Exact::of(0.0);
            for j in 0..3 {
                height = height.add(&Exact::of(pv[j]).sub(&Exact::of(ov[j])).mul(&normal[j]));
                n2 = n2.add(&normal[j].square());
            }
            let bound = surface_distance_lower_bound(&k, &s, None, p, 0.0).unwrap();
            le(&Exact::of(bound).square().mul(&n2), &height.square());
        }
    }

    /// (#40645 review) A piece of a part of a patch says how far off its rectangle may be: a part a
    /// fifth wide of a patch from -1e10 to 1e10 is mapped there and back with the rounding of 1e10. A
    /// whole patch has the knots themselves.
    #[test]
    fn a_part_of_a_patch_counts_the_rounding_of_its_sides() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::CPoint;
        let k = Kernel::default();
        let far = 1e10;
        let row = |x: f64| [0.0, 1.0].map(|y| CPoint::new(x, y, 0.0, 1.0)).to_vec();
        let (u, v) = ([-far, -far, far, far], [0.0, 0.0, 1.0, 1.0]);
        let net = BSplineSurface::from_data(1, 1, 1, 1, 3, 3, &[row(-1.0), row(1.0)], &u, &v);
        let patches = BezierPatches::of(&k, &Surface::from(net.unwrap())).unwrap();
        let part = Extent2d::from_bounds(-0.1, 0.0, 0.1, 1.0);
        let (pieces, _) = patches.pieces_about(Some(&part), Point3::ZERO).unwrap();
        let [piece] = pieces.as_slice() else {
            panic!("one patch");
        };
        assert!(piece.off[0] >= 4.0 * f64::EPSILON * far, "{:?}", piece.off);
        assert_eq!(piece.off[1], 0.0);
        let around = piece.around();
        assert!(around[0] <= -0.1 && around[1] >= 0.1, "{around:?}");
        let (whole, _) = patches.pieces_about(None, Point3::ZERO).unwrap();
        assert!(whole.iter().all(|piece| piece.off == [0.0; 2]));
    }

    /// A UV box inside the rounding of the patches' knot range but past every patch leaves
    /// no piece to bound: the caller's box, named.
    #[test]
    fn a_box_past_every_patch_is_refused_by_name() {
        use crate::error::query::QueryFailure;
        let k = Kernel::default();
        let dom = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let plane = Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::X,
            Vec3::Y,
            Vec2::new(1.0, 1.0),
            &dom,
        );
        let s = Surface::from(plane);
        let full = s.natural_uv_domain_with_nurb(&k).unwrap();
        let u1 = full.max().x;
        let du = 4.0 * f64::EPSILON * u1.abs().max(1.0);
        let past = Extent2d::from_bounds(u1, full.min().y, u1 + du, full.max().y);
        let p = Point3::new(0.5, 0.5, 1.0);
        let e = surface_distance_lower_bound(&k, &s, Some(&past), p, 0.0).unwrap_err();
        assert_eq!(e.query_failure(), Some(&QueryFailure::NoPatchInBox), "{e}");
        assert_eq!(e.sm_status(), Some(crate::error::SM_ERR));
        assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput);
    }

    /// A flat rational sheet far from the origin, the point just above it: `z = hz` exactly
    /// (hz and the weights have short mantissas, so every `Z W = hz W` is exact), and
    /// translating to the point rounds each `p.z W` on the size of `p`, far above the
    /// distance, which only the translation term (`gamma_2 (|H| + |p W|)`) charges. The foot
    /// `(p.x, p.y, hz)` lies on the sheet, so `bound^2 <= (p.z - hz)^2`, exactly.
    #[test]
    fn a_far_rational_sheet_is_bounded_below_its_height() {
        let k = Kernel::default();
        let mut rng = Samples::new();
        // a 23-bit mantissa (hz, x0, y0) and 25-bit weights in [1/2, 1): products exact
        let short = |m: f64, bits: i32| {
            (m * det::powi(2.0_f64, bits - 1)).floor() * det::powi(2.0_f64, 1 - bits)
        };
        // 64 sheets 2^4 to 2^28 out, 2^-2 to 2^4 wide, 2^-12 to 2^3 below or above the point
        for i in 0..64_i32 {
            let sign = |bit: i32| if (i >> bit) & 1 == 0 { 1.0 } else { -1.0 };
            let far = det::powi(2.0_f64, 4 + (i * 7) % 25);
            let hz = sign(0) * short(rng.mantissa(), 23) * far;
            let (x0, y0) = (
                sign(1) * short(rng.mantissa(), 23) * far,
                sign(2) * short(rng.mantissa(), 23) * far,
            );
            let half = det::powi(2.0_f64, i % 7 - 2);
            let weights: Vec<f64> = (0..4).map(|_| 0.5 * short(rng.mantissa(), 25)).collect();
            let corners: Vec<Point3> = [-half, half]
                .into_iter()
                .flat_map(|du| [-half, half].map(|dv| Point3::new(x0 + du, y0 + dv, hz)))
                .collect();
            let s = Surface::from(
                BSplineSurface::create_canonical(&CanonicalSurfaceData {
                    u_degree: 1,
                    v_degree: 1,
                    control_points: &corners,
                    form: BSplineSurfaceForm::Unspecified,
                    u_multiplicities: &[2, 2],
                    v_multiplicities: &[2, 2],
                    u_knots: &[0.0, 1.0],
                    v_knots: &[0.0, 1.0],
                    knot_type: KnotType::Unspecified,
                    weights: Some(&weights),
                    uv_domain: None,
                })
                .unwrap(),
            );
            let [_, _, z, w] = stored_net(&k, &s);
            for (&z, &w) in z.iter().zip(&w) {
                assert_ne!(w, 1.0, "the sheet stays rational");
                assert_eq!(
                    Exact::of(z).sub(&Exact::of(hz).scale(w)).sign(),
                    Ordering::Equal
                );
            }
            let gap = sign(3) * rng.mantissa() * det::powi(2.0_f64, (i * 5) % 16 - 12);
            let p = Point3::new(
                x0 + half * (rng.mantissa() - 1.5),
                y0 + half * (rng.mantissa() - 1.5),
                hz + gap,
            );
            let exact2 = Exact::of(p.z).sub(&Exact::of(hz)).square();
            for want in [0.0, want_above_exact_distance(&exact2, 0.0)] {
                let bound = surface_distance_lower_bound(&k, &s, None, p, want).unwrap();
                le(&Exact::of(bound).square(), &exact2);
            }
        }
    }

    /// `C(t)` of one row of a clamped curve of degree `p` with the single interior knot `t`
    /// (knots `0^(p+1), t, 1^(p+1)`), in exact arithmetic: `t` inserted `p - 1` times
    /// (Boehm). Every insertion's `alpha = (t - u_i) / (u_{i+p} - u_i)` is 0, 1 or `t`, since
    /// the knots are 0, `t` and 1, so `alpha` and `1 - alpha` are exact.
    fn exact_at_knot(row: &[Exact], p: usize, t: f64) -> Exact {
        let mut knots: Vec<f64> = std::iter::repeat_n(0.0, p + 1)
            .chain([t])
            .chain(std::iter::repeat_n(1.0, p + 1))
            .collect();
        let mut points = row.to_vec();
        let complement = Exact::of(1.0).sub(&Exact::of(t));
        for _ in 1..p {
            let span = knots.iter().rposition(|&u| u <= t).unwrap();
            let mut next = Vec::new();
            for i in 0..=points.len() {
                next.push(if i + p <= span {
                    points[i].clone()
                } else if i > span || knots[i] == t {
                    points[i - 1].clone()
                } else if knots[i + p] == t {
                    points[i].clone()
                } else {
                    points[i].scale(t).add(&points[i - 1].mul(&complement))
                });
            }
            points = next;
            knots.insert(span + 1, t);
        }
        let first = knots.iter().position(|&u| u == t).unwrap();
        points[first - 1].clone()
    }

    /// The knot oracle on a closed form: with the control values `binom(p, 2)` times the
    /// blossom of `u^2` (the sum of the products of each pair of the point's knots, exact
    /// for a dyadic `t`), the curve is `binom(p, 2) u^2`, so `C(t) = binom(p, 2) t^2`.
    #[test]
    fn the_exact_knot_insertion_reproduces_a_square() {
        for p in 2..=6 {
            for t in [0.25, 0.375, 0.5, 0.6875] {
                let knots: Vec<f64> = std::iter::repeat_n(0.0, p + 1)
                    .chain([t])
                    .chain(std::iter::repeat_n(1.0, p + 1))
                    .collect();
                let row: Vec<Exact> = (0..p + 2)
                    .map(|i| {
                        let k = &knots[i + 1..=i + p];
                        let mut pairs = Exact::of(0.0);
                        for a in 0..p {
                            for b in a + 1..p {
                                pairs = pairs.add(&Exact::of(k[a]).scale(k[b]));
                            }
                        }
                        pairs
                    })
                    .collect();
                let pairs = (p * (p - 1) / 2) as f64;
                let want = Exact::of(t).square().scale(pairs);
                assert_eq!(
                    exact_at_knot(&row, p, t).sub(&want).sign(),
                    Ordering::Equal,
                    "p = {p}, t = {t}"
                );
            }
        }
    }

    /// #39522: a net with weights has them off by the extraction's rounding, `gamma_{24 (p + q) + 48}`
    /// of the largest, and about a point `p` out that comes into the coordinates `p` times over. With
    /// weights from 0.001 to 100 on a net of degree 3 by 1 it passes the least of them between 2^29
    /// and 2^30 out (`144 u 100 2^29 = 0.00086`): bounded at the first, refused at the second. The
    /// same net without weights has none to be off, and is bounded at both.
    #[test]
    fn weights_are_refused_where_the_point_is_too_far_out_to_prove_them() {
        let k = Kernel::default();
        let points: Vec<Point3> = (0..5)
            .flat_map(|i| [0.0, 2.0].map(|y| Point3::new(f64::from(i), y, 0.0)))
            .collect();
        let weights = [1.0, 1.0, 1e-3, 1.0, 1.0, 1.0, 1.0, 100.0, 1.0, 1.0];
        let net = |weights: Option<&[f64]>| {
            Surface::from(
                BSplineSurface::create_canonical(&CanonicalSurfaceData {
                    u_degree: 3,
                    v_degree: 1,
                    control_points: &points,
                    form: BSplineSurfaceForm::Unspecified,
                    u_multiplicities: &[4, 1, 4],
                    v_multiplicities: &[2, 2],
                    u_knots: &[0.0, 0.5, 1.0],
                    v_knots: &[0.0, 1.0],
                    knot_type: KnotType::Unspecified,
                    weights,
                    uv_domain: None,
                })
                .unwrap(),
            )
        };
        let (weighted, plain) = (net(Some(&weights)), net(None));
        let [.., stored] = stored_net(&k, &weighted);
        assert_eq!(stored, weights);
        let about = |s: &Surface, out: i32| {
            let p = Point3::new(det::powi(2.0_f64, out), 1.0, 0.0);
            let patches = BezierPatches::of(&k, s).unwrap().weights_apart();
            patches.distance_lower_bound(None, p, 0.0)
        };
        assert!(about(&weighted, 29).is_ok() && about(&plain, 30).is_ok());
        let refused = about(&weighted, 30);
        assert!(
            matches!(refused, Err(SolidError::Unsupported { .. })),
            "{refused:?}"
        );
    }

    /// A sheet of degree `p` in u with one simple interior knot `t`, a ridge at the knot,
    /// the point above the ridge: the extraction's `p - 1` insertions round each new
    /// coefficient on the size of the net, which only the extraction term
    /// (`gamma_{16 (p + q)}` of the net's largest coefficient) charges. `C(t)`, exact
    /// ([`exact_at_knot`]), is a point of the sheet, so `bound^2 <= |p - C(t)|^2`, or the
    /// bound is refused. The first case was found by hill climbing the extraction's
    /// rounding against the bound with that term removed (a ridge 2^23.7 out, degree 5):
    /// with the term its weights are not proved positive and the bound is refused, without
    /// it the bound claims more than the distance. 32 ridges of degree 2 to 6 up to 2^20
    /// out follow, all bounded.
    #[test]
    fn an_extracted_ridge_is_bounded_below_its_knot_point() {
        let k = Kernel::default();
        let check = |p: usize, t: f64, gap: f64, z: &[f64]| {
            let knots: Vec<f64> = std::iter::repeat_n(0.0, p + 1)
                .chain([t])
                .chain(std::iter::repeat_n(1.0, p + 1))
                .collect();
            let mut points = Vec::new();
            for (i, &z) in z.iter().enumerate() {
                // the Greville abscissa, scaled
                let x = knots[i + 1..=i + p].iter().sum::<f64>() / p as f64 * 4.0;
                points.extend([Point3::new(x, 0.0, z), Point3::new(x, 2.0, z)]);
            }
            let s = Surface::from(
                BSplineSurface::create_canonical(&CanonicalSurfaceData {
                    u_degree: p,
                    v_degree: 1,
                    control_points: &points,
                    form: BSplineSurfaceForm::Unspecified,
                    u_multiplicities: &[p + 1, 1, p + 1],
                    v_multiplicities: &[2, 2],
                    u_knots: &[0.0, t, 1.0],
                    v_knots: &[0.0, 1.0],
                    knot_type: KnotType::Unspecified,
                    weights: None,
                    uv_domain: None,
                })
                .unwrap(),
            );
            let net = stored_net(&k, &s);
            // C(t) at v = 1/2: the mean of the two rows' knot points
            let at: [Exact; 4] = std::array::from_fn(|a| {
                let row = |j: usize| -> Vec<Exact> {
                    (0..z.len()).map(|i| Exact::of(net[a][2 * i + j])).collect()
                };
                exact_at_knot(&row(0), p, t)
                    .add(&exact_at_knot(&row(1), p, t))
                    .scale(0.5)
            });
            assert_eq!(at[3].sub(&Exact::of(1.0)).sign(), Ordering::Equal);
            let foot = s.evaluate_point(&k, Point2::new(t, 0.5)).unwrap();
            let q = Point3::new(foot.x, 1.0, foot.z + gap);
            let exact2 = at[..3]
                .iter()
                .zip([q.x, q.y, q.z])
                .fold(Exact::of(0.0), |sum, (c, x)| {
                    sum.add(&Exact::of(x).sub(c).square())
                });
            let mut bounded = 0;
            for want in [0.0, want_above_exact_distance(&exact2, 0.0)] {
                match surface_distance_lower_bound(&k, &s, None, q, want) {
                    Ok(bound) => {
                        le(&Exact::of(bound).square(), &exact2);
                        bounded += 1;
                    }
                    // the charges, carried through the translation, leave the weights
                    // unproved far out: refused, never over-claimed
                    Err(SolidError::Unsupported { .. }) => {}
                    Err(e) => panic!("{e:?}"),
                }
            }
            bounded
        };
        // refused with the term: its weights are not proved positive
        let found = check(
            5,
            f64::from_bits(0x3fd4_b75d_5285_638b),
            f64::from_bits(0xbf63_73f0_a9b3_1dac),
            &[
                0xc169_e968_ab9d_1810,
                0xc169_e97b_ec40_da97,
                0xc169_e97c_2566_9c2f,
                0xc169_e97c_6f5a_c094,
                0xc169_e97b_8411_d9c2,
                0xc169_e97b_751d_ae9f,
                0xc169_ea50_a262_b198,
            ]
            .map(f64::from_bits),
        );
        assert_eq!(found, 0);
        let mut rng = Samples::new();
        let mut bounded = 0;
        for i in 0..32_i32 {
            let p = 2 + (i % 5) as usize;
            let t = 0.1 + 0.8 * (rng.mantissa() - 1.0);
            let up = if i % 2 == 0 { 1.0 } else { -1.0 };
            let height = up * rng.mantissa() * det::powi(2.0_f64, (i * 7) % 21);
            let bend = rng.mantissa() * det::powi(2.0_f64, -(i % 20)) * height.abs().max(1.0);
            let knots: Vec<f64> = std::iter::repeat_n(0.0, p + 1)
                .chain([t])
                .chain(std::iter::repeat_n(1.0, p + 1))
                .collect();
            let z: Vec<f64> = (0..p + 2)
                .map(|j| {
                    let g = knots[j + 1..=j + p].iter().sum::<f64>() / p as f64;
                    height - up * bend * (g - t) * (g - t)
                })
                .collect();
            bounded += check(
                p,
                t,
                up * rng.mantissa() * det::powi(2.0_f64, -(i % 15)),
                &z,
            );
        }
        // every ridge up to 2^20 out is bounded, at both targets
        assert_eq!(bounded, 64);
    }

    fn faces(b: &Brep) -> Vec<FaceId> {
        brep_p1::faces(b, None).unwrap()
    }

    /// The face of the 10 mm box at the origin whose box lies on `x = 10`.
    fn box_side(k: &Kernel, b: &Brep) -> FaceId {
        faces(b)
            .into_iter()
            .find(|&f| {
                let bx = face_bounding_box(k, b, f, true).unwrap();
                (bx.min().x - 10.0).abs() < 1e-9 && (bx.max().x - 10.0).abs() < 1e-9
            })
            .unwrap()
    }

    #[test]
    fn a_plane_face_is_bounded_by_its_distance_and_proves_it() {
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let f = box_side(&k, &b);
        // straight out of the face: 5; past its edge: to the edge's nearest point, (10, 10, 5),
        // sqrt(25 + 225). The plane's form carries its analytic constants' rounding,
        // gamma_32 (2 M + |O|) (no knot insertion: one span), which the quotient widening
        // scales by the distance: proved to 1e-10 relative here
        for (p, exact) in [
            (Point3::new(15.0, 5.0, 5.0), 5.0),
            (Point3::new(15.0, 25.0, 5.0), 250.0_f64.sqrt()),
        ] {
            let d = face_distance_lower_bound(&k, &b, f, p, exact * (1.0 - 1e-10)).unwrap();
            assert!((exact * (1.0 - 1e-10)..=exact).contains(&d), "{d}");
        }
    }

    #[test]
    fn a_sphere_is_bounded_by_its_distance_from_every_side() {
        let mut k = Kernel::default();
        let b = create_sphere(&mut k, Point3::ZERO, 5.0).unwrap();
        for i in 0..24 {
            let t = f64::from(i) * 0.37;
            let dir = Point3::new(
                det::cos(t) * det::cos(0.3 * t),
                det::sin(t) * det::cos(0.3 * t),
                det::sin(0.3 * t),
            );
            let p = dir * 7.0;
            // the sphere's distance from p is 2, over all its faces
            let mut least = f64::INFINITY;
            for f in faces(&b) {
                least =
                    least.min(face_distance_lower_bound(&k, &b, f, p, 2.0 * (1.0 - 1e-6)).unwrap());
            }
            assert!(least <= 2.0 + 1e-12, "{i}: {least} above the distance");
            assert!(least >= 2.0 * (1.0 - 1e-6), "{i}: {least} not proved");
        }
    }

    /// A sphere far from the origin (its centre at 2^20): its form's constants round on the
    /// size of the centre, far above the net's own span, which the analytic term charges
    /// (`gamma_32 (2 M + |O|)`). Asked for more than the distance, the bound subdivides until
    /// its pieces are far finer than that rounding, and must stay at or below the exact
    /// distance (`p - c` is exact, so `|p - c| - r` is within 1e-15 of it). (The translation's
    /// and the subdivisions' own charges, of the same order, keep it below without the term
    /// too: the term is the proof's, see `notes-kprim/HANDOFF.md`. At 2^30 the term leaves the
    /// weights unproved: refused, never over-claimed.)
    #[test]
    fn a_far_sphere_is_bounded_below_its_exact_distance() {
        let mut k = Kernel::default();
        let c = Point3::new(1_048_576.0, -524_288.0, 262_144.0);
        let b = create_sphere(&mut k, c, 1.0).unwrap();
        for i in 0..24 {
            let t = f64::from(i) * 0.37;
            let dir = Point3::new(
                det::cos(t) * det::cos(0.3 * t),
                det::sin(t) * det::cos(0.3 * t),
                det::sin(0.3 * t),
            );
            let p = c + dir * 3.0;
            let exact = (p - c).length() - 1.0;
            let mut least = f64::INFINITY;
            for f in faces(&b) {
                least = least.min(face_distance_lower_bound(&k, &b, f, p, exact + 1e-9).unwrap());
            }
            assert!(
                least <= exact - 1e-15,
                "{i}: {least} above the distance {exact}"
            );
        }
    }

    #[test]
    fn a_bound_asked_beyond_the_distance_stays_below_it() {
        let mut k = Kernel::default();
        let b = create_cylinder(&mut k, Point3::ZERO, 3.0, 10.0).unwrap();
        // from the axis at mid height: the side wall is 3 away, the caps 5
        let p = Point3::new(0.0, 0.0, 5.0);
        for f in faces(&b) {
            let d = face_distance_lower_bound(&k, &b, f, p, 100.0).unwrap();
            assert!(d <= 5.0 + 1e-12, "{d}");
        }
        // every point of the wall's circle at mid height is nearest: the pieces a bound
        // within 1e-3 of it takes grow as the inverse square root of that precision
        let least = faces(&b)
            .into_iter()
            .map(|f| face_distance_lower_bound(&k, &b, f, p, 3.0 * (1.0 - 1e-3)).unwrap())
            .fold(f64::INFINITY, f64::min);
        assert!(
            (3.0 * (1.0 - 1e-3)..=3.0 + 1e-12).contains(&least),
            "{least}"
        );
    }

    #[test]
    fn solve_distance_refuses_invalid_queries_before_certifying_the_surface() {
        let k = Kernel::default();
        let surface = Surface::from(
            BSplineSurface::create_bilinear_surface(
                Point3::ZERO,
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
                Point3::new(1.0, 1.0, 0.0),
            )
            .unwrap(),
        );
        let domain = surface.natural_uv_domain_with_nurb(&k).unwrap();
        for (point, want) in [
            (Point3::new(f64::NAN, 0.0, 0.0), 1.0),
            (Point3::ZERO, f64::INFINITY),
            (Point3::ZERO, -1.0),
        ] {
            assert!(matches!(
                surface_solve_distance_lower_bound(&k, &surface, &domain, point, want),
                Err(SolidError::InvalidInput { .. })
            ));
        }
    }

    #[test]
    fn translating_a_plane_and_point_preserves_the_distance_certificate() {
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let bound = |x| {
            let origin = Point3::new(x, 0.0, 0.0);
            let plane = Plane::new(origin, Vec3::X, Vec3::Y, Vec2::new(1.0, 1.0), &domain);
            plane_distance_lower_bound(&plane, Point3::new(x, 0.0, 2.0)).unwrap()
        };
        // At both placements the point is exactly two units above the XY plane,
        // so the certificate must exclude a target of one and must not exceed two.
        let local = bound(0.0);
        assert!(local > 1.0 && local <= 2.0);
        assert_eq!(bound(1e15), local);
    }

    #[test]
    fn surface_solve_keeps_the_conservative_plane_bound_for_a_distant_tangent_origin() {
        let k = Kernel::default();
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let surface = Surface::from(Plane::new(
            Point3::new(2e15, 0.0, 0.0),
            Vec3::X,
            Vec3::Y,
            Vec2::new(1.0, 1.0),
            &domain,
        ));
        let point = Point3::new(0.0, 0.0, 2.0);
        // The shared bound subtracts gamma(10) * 6 * 2e15, which exceeds the
        // exact distance of 2. It therefore cannot certify discarding this candidate.
        let bound = surface_solve_distance_lower_bound(&k, &surface, &domain, point, 1.0).unwrap();
        assert_eq!(bound, Some(0.0));
    }

    #[test]
    fn plane_depth_ignores_a_distant_tangent_origin_and_keeps_its_side() {
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let plane = Plane::new(
            Point3::new(2e15, 0.0, 0.0),
            Vec3::X,
            Vec3::Y,
            Vec2::new(1.0, 1.0),
            &domain,
        );
        let front = Point3::new(0.0, 0.0, 2.0);
        let back = Point3::new(0.0, 0.0, -2.0);
        for (point, reverse) in [(front, false), (back, true)] {
            let depth = plane_side_distance_lower_bound(&plane, point, reverse).unwrap();
            assert!(depth > 1.999999999 && depth <= 2.0, "{depth}");
            assert_eq!(
                plane_side_distance_lower_bound(&plane, point, !reverse),
                Some(0.0)
            );
        }
    }

    #[test]
    fn plane_depth_bounds_a_normal_whose_squared_length_is_subnormal() {
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        // A failed canonical placement leaves X as Z and retains the supplied Y.
        let plane = Plane::new(
            Point3::ZERO,
            Vec3::ZERO,
            Vec3::new(0.0, 2.5e-162, 0.0),
            Vec2::new(1.0, 1.0),
            &domain,
        );
        let depth =
            plane_side_distance_lower_bound(&plane, Point3::new(-1.0, 0.0, 0.0), false).unwrap();
        assert!(depth > 0.999999999 && depth <= 1.0, "{depth}");
    }

    /// A sphere of radius 1000 about (1, 2, 3): from its centre, 5 from it, on it (a 3-4-5
    /// point, 600 and 800 off), and 200 outside it, the bound is at most the exact distance and
    /// within a millionth of a micrometre of it per millimetre of size (#27213: the patch bound
    /// stays about a millimetre short from the centre). A radius not positive gives none.
    #[test]
    fn a_sphere_is_bounded_by_its_exact_distance() {
        let c = Point3::new(1.0, 2.0, 3.0);
        for (off, exact) in [
            (Vec3::ZERO, 1000.0),
            (Vec3::new(3.0, 4.0, 0.0), 995.0),
            (Vec3::new(600.0, 0.0, 800.0), 0.0),
            (Vec3::new(0.0, 0.0, 1200.0), 200.0),
        ] {
            let lo = sphere_distance_lower_bound(c, 1000.0, c + off).unwrap();
            assert!(
                lo <= exact && lo >= exact - 1e-9 * 2200.0,
                "{off:?}: {lo} vs {exact}"
            );
        }
        for r in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(sphere_distance_lower_bound(c, r, c), None, "{r}");
        }
    }

    /// The sphere's bound against exact arithmetic, no square root in the oracle: `lo` is at
    /// most `||p - c| - r|` when `lo + r <= |p - c|` or `|p - c| <= r - lo`, compared squared
    /// on error-free expansions. 4096 spheres of full-mantissa centres and radii at four scales
    /// (1, 2^20, 2^-20 and 1e6, so a centre a million out), with `p` on the sphere as rounded,
    /// one ulp of the radius inside it, or anywhere within half the radius of it. A point not
    /// finite, or one whose squared distance overflows, gives none.
    #[test]
    fn the_sphere_bound_is_at_most_the_exact_distance() {
        use std::cmp::Ordering;
        let at_most = |lo: f64, c: Point3, r: f64, p: Point3| {
            let d2 = distance2(p, c);
            let out = d2.sub(&Exact::of(r).add(&Exact::of(lo)).square()).sign() != Ordering::Less;
            let r_lo = Exact::of(r).sub(&Exact::of(lo));
            let inside =
                r_lo.sign() != Ordering::Less && r_lo.square().sub(&d2).sign() != Ordering::Less;
            lo == 0.0 || out || inside
        };
        let mut rng = Samples::new();
        for i in 0..4096 {
            let scale = match i % 4 {
                0 => 1.0,
                1 => det::powi(2.0_f64, 20),
                2 => det::powi(2.0_f64, -20),
                _ => 1e6,
            };
            let c = Point3::new(
                rng.mantissa() * scale,
                -rng.mantissa() * scale,
                rng.mantissa() * scale,
            );
            let r = rng.mantissa() * scale;
            let dir = Vec3::new(
                rng.mantissa() - 1.5,
                rng.mantissa() - 1.5,
                rng.mantissa() - 1.5,
            );
            let t = match i % 3 {
                0 => 1.0,
                1 => 1.0 - f64::EPSILON,
                _ => 0.5 + rng.mantissa() * 0.5,
            };
            let p = c + dir * (r * t / dir.length());
            let lo = sphere_distance_lower_bound(c, r, p).unwrap();
            assert!(at_most(lo, c, r, p), "{i}: {c:?} {r} {p:?}: {lo}");
        }
        let c = Point3::new(1.0, 2.0, 3.0);
        for p in [
            Point3::new(f64::NAN, 0.0, 0.0),
            Point3::new(f64::INFINITY, 0.0, 0.0),
            Point3::new(1e200, 1e200, 0.0),
        ] {
            assert_eq!(sphere_distance_lower_bound(c, 1.0, p), None, "{p:?}");
        }
    }

    #[test]
    fn a_point_not_finite_is_refused() {
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let f = box_side(&k, &b);
        assert!(matches!(
            face_distance_lower_bound(&k, &b, f, Point3::new(f64::NAN, 0.0, 0.0), 1.0),
            Err(SolidError::InvalidInput { .. })
        ));
    }
    use crate::geom::extent2d::Extent2d;
    use crate::nurbs::b_spline_curve::p1::KnotType;
    use crate::nurbs::b_spline_surface::p1::{
        BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData,
    };

    /// The face's surface bound over half its UV box is the bound of the half: from a point
    /// beyond the half, at least the bound of the whole, and never more than the half's
    /// sampled distance.
    #[test]
    fn a_face_bounded_over_part_of_its_box_takes_the_part() {
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let f = box_side(&k, &b);
        let surf = b.face(f).unwrap().surface.clone().unwrap();
        let whole = b.face(f).unwrap().uv_domain;
        let (lo, hi) = (whole.min(), whole.max());
        let mut half = Extent2d::default();
        half.set_min_max_coords(lo.x, lo.y, 0.5 * (lo.x + hi.x), hi.y)
            .unwrap();
        // the sampled least distance over the half, from a point off the face's far half
        let probe = |p: Point3| {
            let mut best = f64::INFINITY;
            for i in 0..=200 {
                for j in 0..=200 {
                    let uv = half.evaluate(f64::from(i) / 200.0, f64::from(j) / 200.0);
                    best = best.min(surf.evaluate_point(&k, uv).unwrap().distance(p));
                }
            }
            best
        };
        for p in [Point3::new(15.0, 9.0, 9.0), Point3::new(15.0, 1.0, 1.0)] {
            let sampled = probe(p);
            let all = surface_distance_lower_bound(&k, &surf, Some(&whole), p, 4.0).unwrap();
            let part =
                surface_distance_lower_bound(&k, &surf, Some(&half), p, sampled * (1.0 - 1e-9))
                    .unwrap();
            assert!(
                part >= all - 1e-12 && part <= sampled + 1e-12,
                "{all} {part} {sampled}"
            );
            assert!(part >= sampled * (1.0 - 1e-9) - 1e-9, "{part} {sampled}");
        }
    }

    /// A quadratic sheet of two spans (interior knot at 0.5): the bound reaches the sampled
    /// distance and stays below it.
    #[test]
    fn a_multi_span_spline_is_bounded() {
        let k = Kernel::default();
        let pts: Vec<Point3> = [0.0, 1.0, 3.0, 4.0]
            .iter()
            .zip([0.0, 2.0, -1.0, 0.5])
            .flat_map(|(&x, z)| [Point3::new(x, 0.0, z), Point3::new(x, 2.0, z + 0.3)])
            .collect();
        let s = Surface::from(
            BSplineSurface::create_canonical(&CanonicalSurfaceData {
                u_degree: 2,
                v_degree: 1,
                control_points: &pts,
                form: BSplineSurfaceForm::Unspecified,
                u_multiplicities: &[3, 1, 3],
                v_multiplicities: &[2, 2],
                u_knots: &[0.0, 0.5, 1.0],
                v_knots: &[0.0, 1.0],
                knot_type: KnotType::Unspecified,
                weights: None,
                uv_domain: None,
            })
            .unwrap(),
        );
        let p = Point3::new(2.0, 1.0, 4.0);
        let dom = s.natural_uv_domain_with_nurb(&k).unwrap();
        let mut sampled = f64::INFINITY;
        for i in 0..=400 {
            for j in 0..=40 {
                let uv = dom.evaluate(f64::from(i) / 400.0, f64::from(j) / 40.0);
                sampled = sampled.min(s.evaluate_point(&k, uv).unwrap().distance(p));
            }
        }
        let d = surface_distance_lower_bound(&k, &s, None, p, sampled * (1.0 - 1e-4)).unwrap();
        assert!(
            (sampled * (1.0 - 1e-4)..=sampled + 1e-12).contains(&d),
            "{d} {sampled}"
        );
    }

    /// One decomposition serves many boxes: [`BezierPatches::pieces_about`] gives each box's
    /// pieces about each point bit for bit as [`pieces_about`] does from the surface (the
    /// two-span quadratic sheet above, boxes on a span, across its knot and the whole sheet).
    #[test]
    fn one_decomposition_gives_every_box_the_same_pieces() {
        let k = Kernel::default();
        let pts: Vec<Point3> = [0.0, 1.0, 3.0, 4.0]
            .iter()
            .zip([0.0, 2.0, -1.0, 0.5])
            .flat_map(|(&x, z)| [Point3::new(x, 0.0, z), Point3::new(x, 2.0, z + 0.3)])
            .collect();
        let s = Surface::from(
            BSplineSurface::create_canonical(&CanonicalSurfaceData {
                u_degree: 2,
                v_degree: 1,
                control_points: &pts,
                form: BSplineSurfaceForm::Unspecified,
                u_multiplicities: &[3, 1, 3],
                v_multiplicities: &[2, 2],
                u_knots: &[0.0, 0.5, 1.0],
                v_knots: &[0.0, 1.0],
                knot_type: KnotType::Unspecified,
                weights: None,
                uv_domain: None,
            })
            .unwrap(),
        );
        let patches = BezierPatches::of(&k, &s).unwrap();
        let bits = |(pieces, slack): (Vec<Piece>, f64)| {
            let mut out = vec![slack.to_bits()];
            for q in pieces {
                out.push(q.err.to_bits());
                out.extend(q.uv.iter().map(|x| x.to_bits()));
                for h in &q.h {
                    out.extend(h.coefficients().iter().map(|x| x.to_bits()));
                }
            }
            out
        };
        for (lo, hi) in [(0.0, 0.5), (0.1, 0.3), (0.25, 0.75), (0.5, 1.0), (0.0, 1.0)] {
            let rect = Extent2d::from_bounds(lo, 0.2, hi, 1.0);
            for p in [Point3::new(2.0, 1.0, 4.0), Point3::new(-3.0, 0.5, 1.0)] {
                assert_eq!(
                    bits(patches.pieces_about(Some(&rect), p).unwrap()),
                    bits(pieces_about(&k, &s, Some(&rect), p).unwrap()),
                    "{lo} {hi} {p:?}"
                );
            }
        }
        // one patch at a time: each the same bits as among every patch's, and the rectangles
        // theirs, without a box
        let rects = patches.rectangles().unwrap();
        for p in [Point3::new(2.0, 1.0, 4.0), Point3::new(-3.0, 0.5, 1.0)] {
            let (all, slack) = patches.pieces_about(None, p).unwrap();
            assert_eq!(rects.len(), all.len());
            assert_eq!(patches.slack().to_bits(), slack.to_bits());
            for (i, (whole, rect)) in all.into_iter().zip(&rects).enumerate() {
                let one = patches.piece_about(i, p).unwrap();
                assert_eq!(
                    bits((vec![one], slack)),
                    bits((vec![whole.clone()], slack)),
                    "{i}"
                );
                assert_eq!(rect.map(f64::to_bits), whole.uv.map(f64::to_bits), "{i}");
            }
            let past = patches.piece_about(rects.len(), p).unwrap_err();
            assert!(past.is_defect(), "{past:?}");
        }
    }

    /// A procedural blend evaluates on its definition, which its net is within its bound of:
    /// the net (the unit square in z = 0) is 1 from (0.5, 0.5, 1), and the bound is 1 less the
    /// definition's 1e-3, not more.
    #[test]
    fn a_procedural_blend_is_bounded_less_its_definitions_bound() {
        use crate::blend::fillet_section::section::GnSectionFsg;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::surface::procedural_blend::{BlendDefinitionInput, ProceduralBlend};
        let k = Kernel::default();
        let bilinear = |p: [Point3; 4]| {
            BSplineSurface::create_bilinear_surface(p[0], p[1], p[2], p[3]).unwrap()
        };
        let line = |a: Point3, b: Point3| BSplineCurve::create_line_segment(3, a, b).unwrap();
        let (l, r) = (10.0, 2.0);
        let o = Point3::ZERO;
        let a = Surface::from(bilinear([
            o,
            Point3::new(l, 0.0, 0.0),
            Point3::new(0.0, 0.0, l),
            Point3::new(l, 0.0, l),
        ]));
        let b = Surface::from(bilinear([
            o,
            Point3::new(l, 0.0, 0.0),
            Point3::new(0.0, l, 0.0),
            Point3::new(l, l, 0.0),
        ]));
        let net = bilinear([
            o,
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
            Point3::new(1.0, 1.0, 0.0),
        ]);
        let leader = line(Point3::new(0.0, r, r), Point3::new(l, r, r));
        let seed = line(Point3::new(0.0, r / l, 0.0), Point3::new(1.0, r / l, 0.0));
        let input = BlendDefinitionInput {
            supports: [&a, &b],
            sides: [-1.0, 1.0],
            offsets: [r, r],
            law: None,
            order: 2,
            thumbweight: 0.0,
            leader: &leader,
            seeds: [&seed, &seed],
            bound: 1e-3,
            chamfer: None,
        };
        let pb = ProceduralBlend::create(&k, &net, &input, |n, w| {
            GnSectionFsg::is_valid(n as usize, w)
        })
        .unwrap();
        let s = Surface::from(pb);
        let d =
            surface_distance_lower_bound(&k, &s, None, Point3::new(0.5, 0.5, 1.0), 0.99).unwrap();
        assert!((1.0 - 1e-3 - 1e-9..=1.0 - 1e-3 + 1e-12).contains(&d), "{d}");
    }

    #[test]
    fn what_cannot_be_bounded_is_refused() {
        let mut k = Kernel::default();
        let b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let f = box_side(&k, &b);
        let surf = b.face(f).unwrap().surface.clone().unwrap();
        let p = Point3::new(20.0, 0.0, 0.0);
        for want in [f64::NAN, -1.0, f64::INFINITY] {
            assert!(matches!(
                surface_distance_lower_bound(&k, &surf, None, p, want),
                Err(SolidError::InvalidInput { .. })
            ));
        }
        // a UV box outside the surface's patches
        let dom = surf.natural_uv_domain_with_nurb(&k).unwrap();
        let (lo, hi) = (dom.min(), dom.max());
        let mut out = Extent2d::default();
        out.set_min_max_coords(hi.x + 1.0, lo.y, hi.x + 2.0, hi.y)
            .unwrap();
        assert!(matches!(
            surface_distance_lower_bound(&k, &surf, Some(&out), p, 1.0),
            Err(SolidError::InvalidInput { .. })
        ));
        // an offset surface has no NURBS form
        let off = Surface::from(
            crate::surface::offset_surface::OffsetSurface::new(&k, 1.0, surf, true, 0).unwrap(),
        );
        assert!(matches!(
            surface_distance_lower_bound(&k, &off, None, p, 1.0),
            Err(SolidError::Unsupported { .. })
        ));
    }

    #[test]
    fn curve_distance_bound_encloses_polynomial_and_rational_segments() {
        use crate::nurbs::crv_basic::Curve;
        use crate::nurbs::math::CPoint;
        let k = Kernel::default();
        let knots = vec![0.0, 0.0, 1.0, 1.0];
        for points in [
            vec![
                CPoint::new(0.0, 0.0, 0.0, NOW),
                CPoint::new(2.0, 0.0, 0.0, NOW),
            ],
            vec![
                CPoint::new(0.0, 0.0, 0.0, 1.0),
                CPoint::new(4.0, 0.0, 0.0, 2.0),
            ],
        ] {
            let curve = Curve::new(points, 1, knots.clone()).unwrap();
            let p = Point3::new(1.0, 3.0, 0.0);
            let lower = bspline_curve_distance_lower_bound(&k, &curve, p, 2.99).unwrap();
            assert!((2.99..=3.0).contains(&lower), "{lower}");
            // A non-nearest endpoint has distance sqrt(10), while the true
            // minimum is 3. The bound must not certify the endpoint.
            let lower = bspline_curve_distance_lower_bound(&k, &curve, p, 10.0_f64.sqrt()).unwrap();
            assert!(lower <= 3.0, "{lower}");
        }
    }

    #[test]
    fn curve_distance_bound_refuses_unclamped_knots() {
        use crate::nurbs::crv_basic::Curve;
        use crate::nurbs::math::CPoint;
        let curve = Curve::new(
            vec![
                CPoint::new(0.0, 0.0, 0.0, NOW),
                CPoint::new(1.0, 0.0, 0.0, NOW),
            ],
            1,
            vec![0.0, 1.0, 2.0, 3.0],
        )
        .unwrap();
        assert!(matches!(
            bspline_curve_distance_lower_bound(&Kernel::default(), &curve, Point3::ZERO, 0.0),
            Err(SolidError::Unsupported { .. })
        ));
    }

    /// Every point of the wall's circle at mid height is nearest to the axis: a bound asked
    /// to within 1e-12 of it stops at the piece cap, below the distance, and certified.
    #[test]
    fn the_cap_stops_a_bound_below_the_distance() {
        let mut k = Kernel::default();
        let b = create_cylinder(&mut k, Point3::ZERO, 3.0, 10.0).unwrap();
        let p = Point3::new(0.0, 0.0, 5.0);
        let mut least = f64::INFINITY;
        for f in faces(&b) {
            let d = face_distance_lower_bound(&k, &b, f, p, 3.0 * (1.0 - 1e-12)).unwrap();
            assert!(d.is_finite() && d <= 5.0 + 1e-12, "{d}");
            least = least.min(d);
        }
        assert!(
            least < 3.0 * (1.0 - 1e-12),
            "the cap stopped it short: {least}"
        );
    }

    /// A net with a coefficient that is not finite is refused before anything (it was left out
    /// of the boxes, the bound 0 by luck).
    #[test]
    fn a_net_not_finite_is_refused() {
        let k = Kernel::default();
        let nan = Point3::new(f64::NAN, 0.0, 0.0);
        let s = Surface::from(
            BSplineSurface::create_bilinear_surface(
                nan,
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
                Point3::new(1.0, 1.0, 0.0),
            )
            .unwrap(),
        );
        assert!(!measurable(&k, &s).unwrap());
        assert!(matches!(
            surface_distance_lower_bound(&k, &s, None, Point3::new(0.0, 0.0, 1.0), 0.5),
            Err(SolidError::Unsupported { .. })
        ));
    }

    /// A large net restricted to a tiny box: the restriction's rounding is measured on the
    /// net before it (1e6 across), so the bound stays below the exact distance, 1e-3.
    #[test]
    fn a_large_net_on_a_tiny_box_stays_below_the_distance() {
        let k = Kernel::default();
        let w = 1e6;
        let s = Surface::from(
            BSplineSurface::create_bilinear_surface(
                Point3::new(-w, -w, 0.3),
                Point3::new(w, -w, 0.7),
                Point3::new(-w, w, 0.1),
                Point3::new(w, w, 0.9),
            )
            .unwrap(),
        );
        let dom = s.natural_uv_domain_with_nurb(&k).unwrap();
        let c = dom.evaluate(0.5, 0.5);
        let mut tiny = Extent2d::default();
        tiny.set_min_max_coords(c.x, c.y, c.x + 1e-12, c.y + 1e-12)
            .unwrap();
        let at = s.evaluate_point(&k, c).unwrap();
        let p = at + Vec3::new(0.0, 0.0, 1e-3);
        let d = surface_distance_lower_bound(&k, &s, Some(&tiny), p, 0.0).unwrap();
        // the surface over the tiny box is within its size of `at`: no nearer than 1e-3 less it
        assert!(d <= 1e-3 + 1e-12, "{d}");
    }

    /// Coefficients 0 and 4 within 1 can be 1 and 3: the quotient is off by a third, exactly.
    /// The nearest number to a third is below it, so the bound is above that one. Weights
    /// within their error of 0 have no bound.
    #[test]
    fn a_quotients_error_bound_is_not_below_the_error() {
        let bound = quotient_error(1.0, 4.0, 0.0).unwrap();
        assert!(bound > 1.0 / 3.0 && bound < 1.0 / 3.0 + 1e-12, "{bound:e}");
        // 2 and 4 within 1, the quotient 0.5 at most: 3 / 3 against 2 / 4 is off by a half
        let bound = quotient_error(1.0, 4.0, 0.5).unwrap();
        assert!((0.5..0.5 + 1e-12).contains(&bound), "{bound:e}");
        assert!(quotient_error(1.0, 1.0, 0.0).is_none());
        assert!(quotient_error(2.0, 1.0, 0.0).is_none());
    }
}
