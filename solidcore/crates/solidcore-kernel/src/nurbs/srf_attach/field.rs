//! The neighbour's field across one curve of a chain: a parametrisation `N(s, u)` of the face
//! beside the curve, with `N(s, 0)` the curve, read as exact homogeneous splines in `s`.
//!
//! Not upstream.
//!
//! **What a field is.** A side that meets a neighbour face along a curve `E` with G1 or G2 needs
//! the neighbour near `E` to second order: `N_u`, `N_uu` and `N_us` along `E`, for any
//! parametrisation `N(s, u)` of the neighbour with `N(s, 0) = E(s)` and `u` increasing into it.
//! Geometric continuity does not depend on which one (`DeRose`, *Geometric continuity: a
//! parametrization independent measure of continuity for computer aided geometric design*,
//! thesis, Berkeley, 1985, and "Necessary and sufficient conditions for tangent plane
//! continuity of Bezier surfaces", *CAGD* 7, 1990; Peters, "Geometric continuity", *Handbook of
//! CAGD*, 2002, §1-§3: two surfaces meet G^k when some reparametrisation of one meets the other
//! C^k). So each case below picks the parametrisation whose cross derivatives are polynomial in
//! the curve's own homogeneous coefficients, and the field is exact. Everything is
//! homogeneous: `E^h = (P, w)` with `P = w E`, and a field `N^h(s, u)` whose derivatives at
//! `u = 0` are [`CrossField`]'s curves. Every curve built here carries explicit `z` and `w` (a
//! non-rational input reads `w = 1`, a 2D one `z = 0`); the cross derivatives of the analytic
//! cases have `w = 0` (directions).
//!
//! **The cases**. `ẽ = w P' - w' P` is `w^2 E'` (`P'` itself when every weight
//! is 1: then `w' ≡ 0`, and the product form would only raise the degree), `r̃ = P - w c`.
//! - [`iso`]: the curve is an iso line `u = u_0` of the neighbour's own (rational) tensor
//!   surface. The knot `u_0` is inserted to multiplicity `p` (Boehm's insertion, Piegl and
//!   Tiller, *The NURBS Book*, §5.2), so the face on either side is a clamped B-spline in `u`
//!   whose first rows are the net rows `R_0, R_1, R_2` from the iso line into the face. With
//!   `h_1, h_2` the distances from `u_0` to the next two distinct knots into the face, the
//!   clamped end formulas (*The NURBS Book*, eq. 3.8, read on the face's side) give
//!   `N^h_u = (p / h_1) (R_1 - R_0)` and
//!   `N^h_uu = p (p - 1) / h_1 ((R_2 - R_1) / h_2 - (R_1 - R_0) / h_1)` with `u` measured into
//!   the face, the same form on both sides: one-sided from the face's side at a knot.
//!   `N^h_us` is the hodograph of `N^h_u`. This generalises
//!   [`cross_bound_deriv_crv_non_rat_srf`](crate::nurbs::crv_basic::cross_bound_deriv_crv_non_rat_srf)
//!   to rational surfaces, interior iso lines and the second order.
//! - [`plane`]: `N^h = (P + u n × ẽ, w)`, the plane ruled across the curve.
//! - [`ruled`]: `N^h = (P + u a, w)` on a cylinder of axis `a`, `N^h = (P + u r̃, w)` on a
//!   cone of apex `c`: its rulings, straight, so `N^h_uu = 0`.
//! - [`sphere`]: rotation about the curve's tangent through the centre,
//!   `N^h = (w c + exp(u [ẽ]×) r̃, w)`: `N^h_u = (ẽ × r̃, 0)`,
//!   `N^h_uu = (ẽ × (ẽ × r̃), 0)`, `N^h_us = ∂_s N^h_u`. In Euclidean terms
//!   `N_u ∝ E' × r`, `N_uu ∝ -|E'|^2 r` (the curve's tangent `E'` is square to `r` on the
//!   sphere), never along `E'`.
//! - [`revolution`]: rotation about the axis `(c, a)`,
//!   `N^h = (w c + exp(u [a]×) r̃, w)`: `N^h_u = (a × r̃, 0)`, `N^h_uu = (a × (a × r̃), 0)`,
//!   `N^h_us = (a × r̃', 0)`. Linear in `E^h`.
//! - [`sampled`] (F): the face's own derivatives at stations, made homogeneous as
//!   `N^h = (w N, w)` (so `N^h_u = (w N_u, 0)`, `N^h_uu = (w N_uu, 0)`,
//!   `N^h_us = (w' N_u + w N_us, 0)`) and interpolated ([`interp_given_params`]); exact only at
//!   the stations. The stations lie at the knots' Greville abscissae ([`sample_sites`]), the
//!   averages of `p` consecutive knots, where interpolation on the given knots is well posed (de
//!   Boor, *A Practical Guide to Splines*, 1978, ch. XIII; on uniform interior knots each row of
//!   a cubic's system is `(1/6, 2/3, 1/6)`, diagonally dominant). Stations even in the parameter
//!   under clamped uniform knots were not: spaced `1/(n-1)` of the range against the knots'
//!   `1/(n-p)` (`n` the stations), they fall out of step with the Greville abscissae towards the
//!   ends, and there the system was so poorly conditioned that the interpolant rang between the
//!   stations with the field's slope at the end: a window's closed rim on a cylinder, its field
//!   read so from its one vertex, had control points alternating up to 59 times the data and
//!   `N_u` 28 times its length near the vertex, along the curve (64 stations; 16 rang less), and
//!   the filled sheet folded back along the rim there.
//!
//! **The neighbour's quantities the caller decides with** ([`plane_normal`], [`into_face`],
//! [`cone_apex`], [`station`]): a plane's natural normal from its axes, the direction into a
//! face across an edge from the face's partials and the pcurve's tangent (the face lies left of
//! its loop in its (u, v)), a cone's apex from its axis and radius function, and one station of
//! a sampled field from the face's first and second partials by the chain rule.
//!
//! The cross product of two splines is [`cross_crv_4d`]; a function times a curve the kernel's
//! [`CurveFunction::multiply_crv_4d`] (both: knots refined to their union, the Bernstein
//! product span by span, Piegl and Tiller §5.3).
//!
//! **The predicates** ([`on_plane`], [`on_cylinder`], [`on_cone`], [`on_sphere`],
//! [`on_torus`], [`ruling_crosses`], [`crosses_parallels`]) let the caller decide an edge's case
//! from the record before anything is built. An on-surface predicate writes
//! the surface's implicit equation in the curve's homogeneous coordinates, a polynomial spline
//! that is identically 0 exactly when the curve lies on the surface, and tests every Bernstein
//! coefficient against the rounding bound of its computation (below). A crossing predicate
//! tests that a vector spline has no zero, by the sign of its coefficients along a direction
//! per Bezier segment (the convex hull property), subdividing a segment whose hull reaches the
//! origin (Lane and Riesenfeld, "Bounds on a polynomial", *BIT* 21, 1981), to a fixed depth.
//!
//! **Rounding bounds.** A computed coefficient is a chain of at most `n` rounded operations on
//! the inputs, each step a combination whose terms are bounded by the products of the factors'
//! largest coefficients (Bernstein products and knot insertion are convex combinations), so
//! its error is at most `γ_n` ([`gamma`]) times that magnitude (Higham, *Accuracy and Stability
//! of Numerical Algorithms*, 2002, §3.1). `n` is counted by `ops` from the degrees and the
//! knots involved; the magnitude is computed per test from the inputs' largest coefficients.
//! No other tolerance is used.
//!
//! Deviations: none (no upstream counterpart). Bounded: a sign test examines at most
//! [`MAX_PIECES`] pieces, subdividing a Bezier segment at most [`MAX_SPLIT_DEPTH`] times; no
//! recursion.

#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing tests

use crate::error::{Result, SolidError};
use crate::kernel::CancelToken;
use crate::math::Vec3;
use crate::nurbs::crv_basic::Curve;
use crate::nurbs::crv_fit::p1::interp_given_params;
use crate::nurbs::crv_tool::p2::make_compatible_exact;
use crate::nurbs::funcs_adv::cross_crv_4d;
use crate::nurbs::funcs_basic::CurveFunction;
use crate::nurbs::knots::{KnotVector, Side};
use crate::nurbs::math::{gamma, CPoint, NOW, NOZ};
use crate::nurbs::srf_basic::{Direction, Surface};
use crate::nurbs::srf_tool::p1::insert_knot;

use super::chain::{onto_knot, settled_range};
use super::{CrossField, FieldKind, MAX_ORDER};

const OP: &str = "nurbs::srf_attach::field";

/// The deepest subdivision of one Bezier segment in a sign test.
pub const MAX_SPLIT_DEPTH: usize = 12;
/// The most pieces one sign test examines.
pub const MAX_PIECES: usize = 1 << 14;

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

fn poll(cancel: Option<&CancelToken>) -> Result<()> {
    match cancel {
        Some(t) => t.check(OP),
        None => Ok(()),
    }
}

/// Which way the field's `u` runs, against the direction each case names natural: for
/// [`iso`] the surface parameter across the curve increasing; for [`plane`] `n × E'`; for
/// [`ruled`] along the axis, or away from the apex; for [`sphere`] `E' × (E - c)`; for
/// [`revolution`] `a × (E - c)`. The caller picks the one that points into the neighbour face,
/// from the face's loop orientation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sense {
    /// `u` runs the natural way.
    Natural,
    /// `u` runs against it.
    Reversed,
}

impl Sense {
    /// `1` or `-1`.
    #[must_use]
    pub const fn factor(self) -> f64 {
        match self {
            Sense::Natural => 1.0,
            Sense::Reversed => -1.0,
        }
    }
}

/// The rulings of a cylinder or a cone ([`ruled`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ruling {
    /// A cylinder's: parallel to this axis direction (not necessarily unit).
    Axis(Vec3),
    /// A cone's: through this apex.
    Apex(Vec3),
}

/// The neighbour's derivatives at one station of a [`sampled`] field, Euclidean.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Station {
    /// The station's parameter on the curve.
    pub param: f64,
    /// `N_u`.
    pub n_u: Vec3,
    /// `N_uu`.
    pub n_uu: Vec3,
    /// `N_us`.
    pub n_us: Vec3,
}

// ---- the neighbour's quantities ----------------------------------------------------------

/// A plane's natural normal from its two axes, `du × dv` (not unit).
#[must_use]
pub fn plane_normal(du: Vec3, dv: Vec3) -> Vec3 {
    du.cross(dv)
}

/// The pcurve's tangent `c1 = (u', v')` turned a quarter towards the face: the face lies left of
/// its loop in its (u, v), so `(-v', u')` where the loop runs along the pcurve (`forward`) and
/// `(v', -u')` against it.
fn turn([a, b]: [f64; 2], forward: bool) -> [f64; 2] {
    if forward {
        [-b, a]
    } else {
        [b, -a]
    }
}

/// The direction into a face across an edge, at a point of the edge where the face's partials
/// are `su`, `sv` and the edge's pcurve has the tangent `c1 = (u', v')`, the loop running along
/// the pcurve when `forward`: the face's image of the tangent turned towards the face,
/// `S_u d_0 + S_v d_1` (not unit).
#[must_use]
pub fn into_face(su: Vec3, sv: Vec3, c1: [f64; 2], forward: bool) -> Vec3 {
    let [x, y] = turn(c1, forward);
    su * x + sv * y
}

/// A cone's apex: on its axis `axis` from `origin`, where its radius `radius_at_origin + slope h`
/// (`h` measured along `axis`, in `axis`'s units) is 0; `None` for a slope that is 0 or not
/// finite, or an apex that is not finite.
#[must_use]
pub fn cone_apex(origin: Vec3, axis: Vec3, radius_at_origin: f64, slope: f64) -> Option<Vec3> {
    if !(slope != 0.0 && slope.is_finite()) {
        return None;
    }
    let apex = origin + axis * (-radius_at_origin / slope);
    (apex.x.is_finite() && apex.y.is_finite() && apex.z.is_finite()).then_some(apex)
}

/// One station of a [`sampled`] field: the face parametrised across the edge as
/// `N(s, u) = S(c(s) + u d(s))`, `c` the pcurve as a function of the edge's parameter `s` and
/// `d` the direction for which `N_u` is the edge's own `E'` turned a quarter in the face's tangent
/// plane, towards the face: `d = turn(S_u . E', S_v . E') / |S_u x S_v|`, [`into_face`]'s turn of
/// the pcurve's tangent where `S_u` and `S_v` are square to each other and of length 1. Turned in
/// the parameters alone, `N_u` leans with their scales: on a cone, whose angle and height differ in
/// scale by its radius, it ran almost along a round opening's rim wherever the rim runs up the
/// cone, and the strip beside the rim folded. Where the face has no tangent plane (`S_u x S_v = 0`)
/// the pcurve's tangent is turned as it is. So (the chain rule)
///
/// ```text
/// N_u  = S_u d_0 + S_v d_1
/// N_uu = S_uu d_0^2 + 2 S_uv d_0 d_1 + S_vv d_1^2
/// N_us = (S_uu c'_0 + S_uv c'_1) d_0 + (S_uv c'_0 + S_vv c'_1) d_1 + S_u d'_0 + S_v d'_1
/// ```
///
/// `partials` is `[S_u, S_v, S_uu, S_uv, S_vv]` at `c(s)`. The pcurve's derivatives `c1`, `c2`
/// are in its own parameter `r`, which is `r(s)` with `reparam = [r', r'']` at `s` (`[1, 0]` when
/// the edge and its pcurve share their parameter, as a conic's exact form does not:
/// [`super::chain::conic_angle`]): `c' = c1 r'`, `c'' = c2 r'^2 + c1 r''`.
#[must_use]
pub fn station(
    param: f64,
    partials: [Vec3; 5],
    c1: [f64; 2],
    c2: [f64; 2],
    reparam: [f64; 2],
    forward: bool,
) -> Station {
    let [su, sv, suu, suv, svv] = partials;
    let [r1, r2] = reparam;
    let [p, q] = c1;
    let [pp, qq] = c2;
    let (a, b) = (p * r1, q * r1);
    let second = [pp * r1 * r1 + p * r2, qq * r1 * r1 + q * r2];
    // `S_u` and `S_v` along the edge, the edge's own `E' = S_u c'_0 + S_v c'_1` and its derivative
    let (su1, sv1) = (suu * a + suv * b, suv * a + svv * b);
    let tangent = su * a + sv * b;
    let tangent1 = su1 * a + sv1 * b + su * second[0] + sv * second[1];
    // the quarter turn in the tangent plane, in the basis `S_u, S_v` (the notes above)
    let (normal, normal1) = (su.cross(sv), su1.cross(sv) + su.cross(sv1));
    let area = normal.length();
    let ([d0, d1], [e0, e1]) = if area > 0.0 {
        let m = [su.dot(tangent), sv.dot(tangent)];
        let m1 = [
            su1.dot(tangent) + su.dot(tangent1),
            sv1.dot(tangent) + sv.dot(tangent1),
        ];
        let shrink = normal.dot(normal1) / area / area;
        (
            turn(m.map(|x| x / area), forward),
            turn(
                [
                    (m1[0] - m[0] * shrink) / area,
                    (m1[1] - m[1] * shrink) / area,
                ],
                forward,
            ),
        )
    } else {
        (turn([a, b], forward), turn(second, forward))
    };
    Station {
        param,
        n_u: su * d0 + sv * d1,
        n_uu: suu * (d0 * d0) + suv * (2.0 * d0 * d1) + svv * (d1 * d1),
        n_us: su1 * d0 + sv1 * d1 + su * e0 + sv * e1,
    }
}

// ---- homogeneous spline algebra (shared with `targets`) ---------------------------------

/// `[x, y, z, w]` of a control point read explicitly: a missing `z` is 0, a missing `w` is 1.
fn explicit(c: CPoint) -> CPoint {
    CPoint::new(
        c.x,
        c.y,
        if c.z == NOZ { 0.0 } else { c.z },
        if c.w == NOW { 1.0 } else { c.w },
    )
}

/// `a p + b q` in all four coordinates (the control points are explicit).
pub(super) fn lin4(a: f64, p: CPoint, b: f64, q: CPoint) -> CPoint {
    CPoint::new(
        a * p.x + b * q.x,
        a * p.y + b * q.y,
        a * p.z + b * q.z,
        a * p.w + b * q.w,
    )
}

/// The first three coordinates.
pub(super) fn xyz(c: CPoint) -> Vec3 {
    Vec3::new(c.x, c.y, c.z)
}

/// A direction in homogeneous space: `(v, 0)`.
pub(super) fn dir4(v: Vec3) -> CPoint {
    CPoint::new(v.x, v.y, v.z, 0.0)
}

/// `c` with each control point mapped by `f`, on the same knots.
pub(super) fn map_pts(c: &Curve, f: impl Fn(CPoint) -> CPoint) -> Result<Curve> {
    let pts: Vec<CPoint> = c.cpts().iter().map(|&p| f(p)).collect();
    Curve::new(pts, c.degree(), c.knots().to_vec())
}

/// `c` with explicit coordinates: a non-rational curve reads `w = 1`, a 2D one `z = 0`.
pub(super) fn homog(c: &Curve) -> Result<Curve> {
    map_pts(c, explicit)
}

/// `s c` in all four coordinates.
pub(super) fn scaled(c: &Curve, s: f64) -> Result<Curve> {
    map_pts(c, |p| lin4(s, p, 0.0, p))
}

/// The constant spline `v` on `c`'s degree and knots.
fn constant_like(c: &Curve, v: CPoint) -> Result<Curve> {
    map_pts(c, |_| v)
}

/// The hodograph of `c` in all four coordinates (Piegl and Tiller, eq. 3.4:
/// `Q_i = p / (U_{i+p+1} - U_{i+1}) (P_{i+1} - P_i)` on `U_1..U_{m-1}`). A curve of degree below
/// 2 is raised to 2 first (exactly), so the hodograph has degree at least 1 and multiplies by
/// any other spline. Where `c` jumps, so does its hodograph (`piecewise`).
pub(super) fn deriv(c: &Curve) -> Result<Curve> {
    piecewise(&[c], |a| hodograph(first(a)?))
}

fn hodograph(c: &Curve) -> Result<Curve> {
    let raised;
    let c = if c.degree() < 2 {
        raised = c.elevate_degree(2 - c.degree())?;
        &raised
    } else {
        c
    };
    let p = c.degree();
    let pts = c.cpts();
    let u = c.knots();
    let mut out = Vec::new();
    for (i, pair) in pts.windows(2).enumerate() {
        let (Some(&a), Some(&b)) = (pair.first(), pair.get(1)) else {
            return Err(invalid("a malformed control polygon"));
        };
        let (Some(&hi), Some(&lo)) = (u.get(i + p + 1), u.get(i + 1)) else {
            return Err(invalid("a knot vector shorter than its control polygon"));
        };
        let den = hi - lo;
        if !(den > 0.0) {
            return Err(invalid(
                "a knot of multiplicity above the degree inside the curve",
            ));
        }
        out.push(lin4(p as f64 / den, b, -(p as f64) / den, a));
    }
    let m = u.len();
    let knots = u
        .get(1..m.saturating_sub(1))
        .ok_or_else(|| invalid("a knot vector too short for a derivative"))?
        .to_vec();
    Curve::new(out, p.saturating_sub(1), knots)
}

/// The spline `Σ k_i c_i`, the curves raised to one degree and refined to the union of their
/// knots first (exact; [`make_compatible_exact`]). They must share their parameter range bit
/// for bit.
pub(super) fn combo(terms: &[(f64, &Curve)]) -> Result<Curve> {
    let curves: Vec<&Curve> = terms.iter().map(|(_, c)| *c).collect();
    piecewise(&curves, |a| {
        let t: Vec<(f64, &Curve)> = terms.iter().map(|(k, _)| *k).zip(a).collect();
        combo_smooth(&t)
    })
}

fn combo_smooth(terms: &[(f64, &Curve)]) -> Result<Curve> {
    let Some((_, first)) = terms.first() else {
        return Err(invalid("an empty sum"));
    };
    let range = first.param_bounds();
    if terms.iter().any(|(_, c)| c.param_bounds() != range) {
        return Err(invalid("splines on different parameter ranges"));
    }
    let mut curves: Vec<Curve> = terms.iter().map(|(_, c)| (*c).clone()).collect();
    make_compatible_exact(&mut curves)?;
    let Some(base) = curves.first() else {
        return Err(invalid("an empty sum"));
    };
    let len = base.cpts().len();
    let mut acc = vec![CPoint::ZERO; len];
    for ((k, _), c) in terms.iter().zip(&curves) {
        if c.cpts().len() != len || c.knots() != base.knots() {
            return Err(invalid("splines that could not be made compatible"));
        }
        for (a, p) in acc.iter_mut().zip(c.cpts()) {
            *a = lin4(1.0, *a, *k, *p);
        }
    }
    Curve::new(acc, base.degree(), base.knots().to_vec())
}

/// Coordinate `k` (`x, y, z, w` for 0..=3) of the explicit curve `c` as a function.
pub(super) fn coord(c: &Curve, k: usize) -> Result<CurveFunction> {
    let pick = |p: CPoint| match k {
        0 => Ok(p.x),
        1 => Ok(p.y),
        2 => Ok(p.z),
        3 => Ok(p.w),
        _ => Err(invalid("a coordinate past w")),
    };
    let values = c
        .cpts()
        .iter()
        .map(|&p| pick(p))
        .collect::<Result<Vec<f64>>>()?;
    CurveFunction::new(values, c.degree(), c.knots().to_vec())
}

/// The function `f` times the curve `c`, in all four coordinates.
pub(super) fn fmul(f: &CurveFunction, c: &Curve) -> Result<Curve> {
    piecewise(&[&as_curve(f)?, c], |a| {
        let mut f = as_function(first(a)?)?;
        let mut c = second(a)?.clone();
        f.multiply_crv_4d(&mut c)
    })
}

/// The product of two functions.
pub(super) fn ffmul(f: &CurveFunction, g: &CurveFunction) -> Result<CurveFunction> {
    let c = piecewise(&[&as_curve(f)?, &as_curve(g)?], |a| {
        let mut f = as_function(first(a)?)?;
        let mut g = as_function(second(a)?)?;
        as_curve(&f.multiply_func(&mut g)?)
    })?;
    as_function(&c)
}

/// The sum `Σ k_i f_i` of functions on any knots of one range ([`combo`]).
pub(super) fn fsum(terms: &[(f64, &CurveFunction)]) -> Result<CurveFunction> {
    let curves = terms
        .iter()
        .map(|(k, f)| Ok((*k, as_curve(f)?)))
        .collect::<Result<Vec<_>>>()?;
    let terms: Vec<(f64, &Curve)> = curves.iter().map(|(k, c)| (*k, c)).collect();
    as_function(&combo(&terms)?)
}

/// The cross product of two vector splines ([`cross_crv_4d`]), weight 0.
pub(super) fn cross(a: &Curve, b: &Curve) -> Result<Curve> {
    piecewise(&[a, b], |x| cross_crv_4d(first(x)?, second(x)?))
}

// ---- splines that jump ------------------------------------------------------------------
//
// A curve whose homogeneous form is only C0 at an interior knot (a circle of several rational
// arcs: a knot of multiplicity `p`) has a hodograph that jumps there (multiplicity `p + 1` on
// degree `p - 1`). The kernel's products refine within one smooth stretch and refuse such a
// knot, so every operation here is taken stretch by stretch: the operands cut at the union of
// their jumps (exact segment extraction), the operation applied to each stretch, and the
// results joined again with a knot of full multiplicity at each cut (the B-spline of the
// pieces, exactly). With no jump the operation is applied once, as is.

/// The first of the operands.
fn first(a: &[Curve]) -> Result<&Curve> {
    a.first().ok_or_else(|| invalid("a missing operand"))
}

/// The second of the operands.
fn second(a: &[Curve]) -> Result<&Curve> {
    a.get(1).ok_or_else(|| invalid("a missing operand"))
}

/// A function as a curve: its values in `x`, the rest 0.
fn as_curve(f: &CurveFunction) -> Result<Curve> {
    let pts = f
        .values()
        .iter()
        .map(|&v| CPoint::new(v, 0.0, 0.0, 0.0))
        .collect();
    Curve::new(pts, f.degree(), f.knots().to_vec())
}

/// A curve's `x` as a function.
fn as_function(c: &Curve) -> Result<CurveFunction> {
    coord(c, 0)
}

/// The inner knots of `c` of multiplicity at least `at_least` (in order, each once).
pub(super) fn knots_of_multiplicity(c: &Curve, at_least: usize) -> Vec<f64> {
    let u = c.knots();
    let (Some(&lo), Some(&hi)) = (u.first(), u.last()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut rest = u;
    while let Some(&k) = rest.first() {
        let run = rest.iter().take_while(|&&x| x == k).count().max(1);
        if k > lo && k < hi && run >= at_least {
            out.push(k);
        }
        rest = rest.get(run..).unwrap_or(&[]);
    }
    out
}

/// `op` applied stretch by stretch between the jumps of all the operands, and joined.
fn piecewise(args: &[&Curve], op: impl Fn(&[Curve]) -> Result<Curve>) -> Result<Curve> {
    let mut at: Vec<f64> = args
        .iter()
        .flat_map(|c| knots_of_multiplicity(c, c.degree() + 1))
        .collect();
    if at.is_empty() {
        let whole: Vec<Curve> = args.iter().map(|c| (*c).clone()).collect();
        return op(&whole);
    }
    at.sort_by(f64::total_cmp);
    at.dedup();
    let cuts = args
        .iter()
        .map(|c| cut(c, &at))
        .collect::<Result<Vec<Vec<Curve>>>>()?;
    let mut out = Vec::new();
    for i in 0..=at.len() {
        let stretch = cuts
            .iter()
            .map(|pieces| pieces.get(i).cloned())
            .collect::<Option<Vec<Curve>>>()
            .ok_or_else(|| invalid("a stretch missing from a cut operand"))?;
        out.push(op(&stretch)?);
    }
    join(out, true)
}

/// `c` cut at the inner parameters `at` (increasing) into clamped pieces.
fn cut(c: &Curve, at: &[f64]) -> Result<Vec<Curve>> {
    let (lo, hi) = c.param_bounds();
    let mut ends = vec![lo];
    ends.extend(at.iter().copied().filter(|&t| t > lo && t < hi));
    ends.push(hi);
    ends.windows(2)
        .map(|w| match (w.first(), w.get(1)) {
            (Some(&a), Some(&b)) => c.extract_seg(a, b),
            _ => Err(invalid("a malformed cut")),
        })
        .collect()
}

/// The pieces (consecutive, clamped) joined into one curve, raised to one degree first: with a
/// knot of full multiplicity at each join (`jumps`), or of multiplicity the degree, the shared
/// control point taken once from the piece before (the pieces then meet: their end and start
/// points are one).
pub(super) fn join(pieces: Vec<Curve>, jumps: bool) -> Result<Curve> {
    let d = pieces.iter().map(Curve::degree).max().unwrap_or(0);
    let count = pieces.len();
    let mut pts: Vec<CPoint> = Vec::new();
    let mut knots: Vec<f64> = Vec::new();
    for (i, p) in pieces.into_iter().enumerate() {
        let p = if p.degree() < d {
            p.elevate_degree(d - p.degree())?
        } else {
            p
        };
        let k = p.knots();
        let skip = usize::from(i > 0 && !jumps);
        pts.extend(p.cpts().iter().skip(skip).copied());
        let keep = if i + 1 == count {
            k.len()
        } else {
            k.len()
                .checked_sub(d + 1)
                .ok_or_else(|| invalid("a piece with too few knots"))?
        };
        knots.extend(
            k.get(skip..keep)
                .ok_or_else(|| invalid("a piece with too few knots"))?,
        );
    }
    Curve::new(pts, d, knots)
}

/// `Σ k_i f_i` for functions on one knot vector (products of functions on one knot vector
/// come out on one knot vector), coefficient by coefficient.
fn flin(terms: &[(f64, &CurveFunction)]) -> Result<CurveFunction> {
    let Some((_, first)) = terms.first() else {
        return Err(invalid("an empty sum"));
    };
    let len = first.values().len();
    let mut acc = vec![0.0; len];
    for (k, f) in terms {
        if f.values().len() != len || f.knots() != first.knots() {
            return Err(invalid("functions on different knot vectors"));
        }
        for (a, v) in acc.iter_mut().zip(f.values()) {
            *a += k * v;
        }
    }
    CurveFunction::new(acc, first.degree(), first.knots().to_vec())
}

/// Whether every weight of the explicit curve is exactly 1.
fn polynomial(e: &Curve) -> bool {
    e.cpts().iter().all(|p| p.w == 1.0)
}

/// `ẽ = (w P' - w' P, 0)`, the tangent `w^2 E'` of the explicit curve `e` as a polynomial
/// spline; `(P', 0)` when every weight is 1 (then `w' ≡ 0`).
pub(super) fn tangent_h(e: &Curve) -> Result<Curve> {
    let d = deriv(e)?;
    if polynomial(e) {
        return map_pts(&d, |p| dir4(xyz(p)));
    }
    let w = coord(e, 3)?;
    let wd = coord(&d, 3)?;
    let t = combo(&[(1.0, &fmul(&w, &d)?), (-1.0, &fmul(&wd, e)?)])?;
    map_pts(&t, |p| dir4(xyz(p)))
}

/// `(P - w c, 0)` of the explicit curve `e`.
fn from_point(e: &Curve, c: Vec3) -> Result<Curve> {
    map_pts(e, |p| dir4(xyz(p) - c * p.w))
}

/// `(k × v, 0)` for every control vector `v` of `c`.
fn crossed_by(k: Vec3, c: &Curve) -> Result<Curve> {
    map_pts(c, |p| dir4(k.cross(xyz(p))))
}

// ---- rounding bounds and sign tests -----------------------------------------------------

/// An upper bound on the rounded operations behind one coefficient of a spline built by
/// `levels` nested products from inputs of total degree `degree` on `knots` knots: per level,
/// the refinement to the union of the knots (one convex combination of 4 operations per
/// inserted knot), the degree elevation of a sum (one per raised degree), the Bernstein
/// product (at most `degree + 1` terms of 4 operations) and the knot removal back (one
/// combination per degree), so at most `4 (knots + 3 degree + 2)` operations a level.
pub(super) fn ops(degree: usize, knots: usize, levels: usize) -> usize {
    4 * (knots + 3 * degree + 2) * levels.max(1)
}

/// The largest absolute coordinate (of the first three) over the control points of `c`.
fn max_abs(c: &Curve) -> f64 {
    c.cpts()
        .iter()
        .fold(0.0, |m, p| m.max(p.x.abs()).max(p.y.abs()).max(p.z.abs()))
}

/// The largest absolute weight of `c`.
fn max_w(c: &Curve) -> f64 {
    c.cpts().iter().fold(0.0, |m, p| m.max(p.w.abs()))
}

/// Whether the vector spline `m` (its first three coordinates) certainly has no zero: on every
/// Bezier segment some direction `d` (the sum of the segment's control vectors) has
/// `v_i · d` above its rounding bound for every control vector `v_i`, so the segment's convex
/// hull, and the segment, keep off the origin. A segment that fails is halved (de Casteljau),
/// up to [`MAX_SPLIT_DEPTH`] times. `ops` and `magnitude` bound the coefficients' own rounding
/// (`γ_ops · magnitude` a coordinate); each halving adds 3 operations a degree. `false` when
/// some piece cannot be certified: a zero, or one closer than rounding can tell.
fn no_zero(m: &Curve, ops: usize, magnitude: f64, cancel: Option<&CancelToken>) -> Result<bool> {
    let mut stack: Vec<(Curve, usize)> = Vec::new();
    for piece in cut(m, &knots_of_multiplicity(m, m.degree() + 1))? {
        stack.extend(piece.decompose_bez()?.into_iter().map(|s| (s, 0)));
    }
    let mut seen = 0usize;
    while let Some((seg, depth)) = stack.pop() {
        poll(cancel)?;
        seen += 1;
        if seen > MAX_PIECES {
            return Ok(false);
        }
        let pts: Vec<Vec3> = seg.cpts().iter().map(|&p| xyz(p)).collect();
        let d = pts.iter().fold(Vec3::ZERO, |a, &b| a + b);
        let d1 = d.x.abs() + d.y.abs() + d.z.abs();
        let bound = gamma(ops + 3 + 3 * depth * seg.degree()) * magnitude * d1;
        if d1 > 0.0 && pts.iter().all(|v| v.dot(d) > bound) {
            continue;
        }
        if depth >= MAX_SPLIT_DEPTH {
            return Ok(false);
        }
        let (a, b) = seg.param_bounds();
        let (l, r) = seg.split((a + b) / 2.0)?;
        stack.push((l, depth + 1));
        stack.push((r, depth + 1));
    }
    Ok(true)
}

/// Whether every coefficient of `f` is within `γ_ops · magnitude` of 0.
fn vanishes(f: &CurveFunction, ops: usize, magnitude: f64) -> bool {
    let tol = gamma(ops) * magnitude;
    f.values().iter().all(|v| v.abs() <= tol)
}

/// The explicit curve's coordinates `q = P - w c` (as functions) and `w`, and the bound
/// `Q` on `|q_k|` and `W` on `|w|` over the coefficients.
struct Relative {
    q: [CurveFunction; 3],
    w: CurveFunction,
    qmax: f64,
    wmax: f64,
}

impl Relative {
    fn of(e: &Curve, c: Vec3) -> Result<Self> {
        let e = homog(e)?;
        let q = from_point(&e, c)?;
        Ok(Self {
            q: [coord(&q, 0)?, coord(&q, 1)?, coord(&q, 2)?],
            w: coord(&e, 3)?,
            qmax: max_abs(&q),
            wmax: max_w(&e),
        })
    }

    /// `|q|^2`.
    fn q2(&self) -> Result<CurveFunction> {
        let [x, y, z] = &self.q;
        flin(&[
            (1.0, &ffmul(x, x)?),
            (1.0, &ffmul(y, y)?),
            (1.0, &ffmul(z, z)?),
        ])
    }

    /// `q · a`.
    fn qa(&self, a: Vec3) -> Result<CurveFunction> {
        let [x, y, z] = &self.q;
        flin(&[(a.x, x), (a.y, y), (a.z, z)])
    }

    /// `w^2`.
    fn w2(&self) -> Result<CurveFunction> {
        ffmul(&self.w, &self.w)
    }

    /// The rounding operations of a coefficient of an implicit equation of `levels` products.
    fn ops(&self, levels: usize) -> usize {
        ops(self.w.degree() * 2 * levels, self.w.knots().len(), levels) + 8
    }
}

/// A unit direction, refused when zero.
fn unit(v: Vec3) -> Result<Vec3> {
    v.unitize()
        .map_err(|_| invalid("a zero direction for a plane normal or an axis"))
}

// ---- the on-surface predicates ----------------------------------------------------------

/// Whether the curve `e` lies on the plane through `origin` with normal `normal`: every
/// coefficient of `n · (P - w p_0)` (`n` unit) is 0 to rounding. The input's own rounding (a
/// transformed point, 3 operations a coordinate, the plane the same) and the test's (5) make
/// the 16 operations counted.
pub fn on_plane(e: &Curve, origin: Vec3, normal: Vec3) -> Result<bool> {
    let n = unit(normal)?;
    let e = homog(e)?;
    let n1 = n.x.abs() + n.y.abs() + n.z.abs();
    let o = origin.x.abs().max(origin.y.abs()).max(origin.z.abs());
    Ok(e.cpts().iter().all(|&p| {
        let c = xyz(p);
        let v = n.dot(c - origin * p.w);
        let mag = n1 * (c.x.abs().max(c.y.abs()).max(c.z.abs()) + p.w.abs() * o);
        v.abs() <= gamma(16) * mag
    }))
}

/// Whether the curve `e` lies on the sphere of centre `center` and radius `radius`:
/// `|P - w c|^2 - R^2 w^2 ≡ 0`, every coefficient to rounding.
pub fn on_sphere(e: &Curve, center: Vec3, radius: f64) -> Result<bool> {
    let r = Relative::of(e, center)?;
    let f = flin(&[(1.0, &r.q2()?), (-(radius * radius), &r.w2()?)])?;
    let mag = 3.0 * r.qmax * r.qmax + radius * radius * r.wmax * r.wmax;
    Ok(vanishes(&f, r.ops(1), mag))
}

/// Whether the curve `e` lies on the cylinder of axis through `point` along `axis` and radius
/// `radius`: `|q|^2 - (q · a)^2 - R^2 w^2 ≡ 0` with `q = P - w c`, `a` unit, every
/// coefficient to rounding.
pub fn on_cylinder(e: &Curve, point: Vec3, axis: Vec3, radius: f64) -> Result<bool> {
    let a = unit(axis)?;
    let r = Relative::of(e, point)?;
    let qa = r.qa(a)?;
    let f = flin(&[
        (1.0, &r.q2()?),
        (-1.0, &ffmul(&qa, &qa)?),
        (-(radius * radius), &r.w2()?),
    ])?;
    let a1 = a.x.abs() + a.y.abs() + a.z.abs();
    let mag = (3.0 + a1 * a1) * r.qmax * r.qmax + radius * radius * r.wmax * r.wmax;
    Ok(vanishes(&f, r.ops(1), mag))
}

/// Whether the curve `e` lies on the (double) cone of apex `apex`, axis `axis` and half angle
/// `half_angle` (radians): `(q · a)^2 - cos^2 θ |q|^2 ≡ 0` with `q = P - w c`, `a` unit, every
/// coefficient to rounding.
pub fn on_cone(e: &Curve, apex: Vec3, axis: Vec3, half_angle: f64) -> Result<bool> {
    let a = unit(axis)?;
    let r = Relative::of(e, apex)?;
    let qa = r.qa(a)?;
    let c = crate::math::det::cos(half_angle);
    let f = flin(&[(1.0, &ffmul(&qa, &qa)?), (-(c * c), &r.q2()?)])?;
    let a1 = a.x.abs() + a.y.abs() + a.z.abs();
    let mag = (3.0 + a1 * a1) * r.qmax * r.qmax;
    Ok(vanishes(&f, r.ops(1), mag))
}

/// Whether the curve `e` lies on the torus of centre `center`, axis `axis`, major radius
/// `major` and minor radius `minor`:
/// `(|q|^2 + (R^2 - r^2) w^2)^2 - 4 R^2 w^2 (|q|^2 - (q · a)^2) ≡ 0` with `q = P - w c`, `a`
/// unit, every coefficient to rounding.
pub fn on_torus(e: &Curve, center: Vec3, axis: Vec3, major: f64, minor: f64) -> Result<bool> {
    let a = unit(axis)?;
    let r = Relative::of(e, center)?;
    let q2 = r.q2()?;
    let w2 = r.w2()?;
    let qa = r.qa(a)?;
    let k = major * major - minor * minor;
    let g = flin(&[(1.0, &q2), (k, &w2)])?;
    let h = flin(&[(1.0, &q2), (-1.0, &ffmul(&qa, &qa)?)])?;
    let f = flin(&[
        (1.0, &ffmul(&g, &g)?),
        (-4.0 * major * major, &ffmul(&w2, &h)?),
    ])?;
    let a1 = a.x.abs() + a.y.abs() + a.z.abs();
    let (q, w) = (r.qmax, r.wmax);
    let gm = 3.0 * q * q + k.abs() * w * w;
    let mag = gm * gm + 4.0 * major * major * w * w * (3.0 + a1 * a1) * q * q;
    Ok(vanishes(&f, r.ops(2), mag))
}

// ---- the crossing predicates ------------------------------------------------------------

/// Whether the rulings cross the curve `e` everywhere: `L × ẽ` has no zero, `L` the
/// ruling (`a`, or `P - w c` for a cone). This also rules out a cone's apex on the curve.
pub fn ruling_crosses(e: &Curve, ruling: Ruling, cancel: Option<&CancelToken>) -> Result<bool> {
    let eh = homog(e)?;
    let t = tangent_h(&eh)?;
    let (m, magnitude, levels) = match ruling {
        Ruling::Axis(a) => {
            let m = crossed_by(a, &t)?;
            let a_max = a.x.abs().max(a.y.abs()).max(a.z.abs());
            (m, 2.0 * a_max * max_abs(&t), 1)
        }
        Ruling::Apex(c) => {
            let l = from_point(&eh, c)?;
            let m = cross(&l, &t)?;
            (m, 2.0 * max_abs(&l) * max_abs(&t), 2)
        }
    };
    let n = ops(m.degree(), m.knots().len(), levels);
    no_zero(&m, n, magnitude, cancel)
}

/// Whether the curve `e` crosses the parallels of the revolution about `(point, axis)`
/// everywhere: `(a × r̃) × ẽ` has no zero. This also rules out a point of the curve on
/// the axis.
pub fn crosses_parallels(
    e: &Curve,
    point: Vec3,
    axis: Vec3,
    cancel: Option<&CancelToken>,
) -> Result<bool> {
    let eh = homog(e)?;
    let t = tangent_h(&eh)?;
    let nu = crossed_by(axis, &from_point(&eh, point)?)?;
    let m = cross(&nu, &t)?;
    let magnitude = 2.0 * max_abs(&nu) * max_abs(&t);
    let n = ops(m.degree(), m.knots().len(), 2);
    no_zero(&m, n, magnitude, cancel)
}

// ---- the fields --------------------------------------------------------------------------

fn check_order(order: usize) -> Result<()> {
    if order > MAX_ORDER {
        return Err(invalid("an order above G2"));
    }
    Ok(())
}

/// The field from its `N^h_u` and `N^h_uu` (unsigned), signed by `sense`; `N^h_us` the
/// hodograph of the signed `N^h_u`. A plane, a cylinder, a cone and a sphere are each one analytic
/// surface ([`CrossField::analytic`]); a tensor surface and a general revolution need not be.
fn field(
    kind: FieldKind,
    e: Curve,
    nu: &Curve,
    nuu: Curve,
    sense: Sense,
    order: usize,
) -> Result<CrossField> {
    let analytic = matches!(
        kind,
        FieldKind::Plane | FieldKind::Ruled | FieldKind::Sphere
    );
    if order == 0 {
        return Ok(CrossField {
            kind,
            e,
            n_u: None,
            n_uu: None,
            n_us: None,
            analytic,
        });
    }
    let nu = scaled(nu, sense.factor())?;
    let (n_uu, n_us) = if order >= 2 {
        (Some(nuu), Some(deriv(&nu)?))
    } else {
        (None, None)
    };
    Ok(CrossField {
        kind,
        e,
        n_u: Some(nu),
        n_uu,
        n_us,
        analytic,
    })
}

/// The field of the neighbour's own tensor surface along its iso line: `across` names
/// the surface parameter that is constant on the curve (`U`: the line `u = value`, along v),
/// `range` the curve's interval of the other parameter, and `sense` whether the face lies on
/// the side where `across` increases ([`Sense::Natural`]) or decreases. The rows are one-sided
/// from the face's side at a knot.
///
/// Where `value`, or an end of `range`, is one point with a knot of the surface to within
/// `tolerance` (the edge's, in space), it is that knot ([`super::chain`], Places that are one):
/// a split computed beside a knot of the face would otherwise leave a span as thin as the
/// difference across the line or at its end, and the rows here are differences divided by a
/// span. The field's range is its curve's own ([`Curve::param_bounds`] of [`CrossField::e`]).
///
/// Refused: `Direction::UV`, a degree 0 across, a value outside the surface or with no face on
/// the side asked, a range outside the surface, and (for G1 and G2) a curve along which the
/// neighbour has no tangent plane somewhere on the range: its homogeneous normal
/// `w (P' × Q) + w_u (P × P') + w' (Q × P)` (`N^h_u = (Q, w_u)`) has a zero (a sphere's pole, a
/// cone's apex, an iso line its cross direction runs along), by the sign test.
pub fn iso(
    surface: &Surface,
    across: Direction,
    value: f64,
    range: [f64; 2],
    tolerance: f64,
    sense: Sense,
    order: usize,
    cancel: Option<&CancelToken>,
) -> Result<CrossField> {
    check_order(order)?;
    poll(cancel)?;
    let mut s = surface.clone();
    match across {
        Direction::U => {}
        Direction::V => s.swap_uv(),
        Direction::UV => return Err(invalid("an iso line needs one parameter across")),
    }
    let value = settled_across(&s, value, tolerance)?;
    let p = s.p();
    if p == 0 {
        return Err(invalid("a surface of degree 0 across the iso line"));
    }
    let (lo, hi) = {
        let u = s.u_knots();
        (
            u.first().copied().unwrap_or(f64::NAN),
            u.last().copied().unwrap_or(f64::NAN),
        )
    };
    if !(value >= lo && value <= hi) {
        return Err(invalid("an iso value outside the surface"));
    }
    let mult = s.u_knots().iter().filter(|&&k| k == value).count();
    if value > lo && value < hi && mult < p {
        s = insert_knot(&s, value, p - mult, Direction::U)?;
    }
    let u = s.u_knots().to_vec();
    let first = u.iter().position(|&k| k == value);
    let last = u.iter().rposition(|&k| k == value);
    let (Some(j), Some(e_idx)) = (first, last) else {
        return Err(invalid("an iso value that is not a knot after insertion"));
    };
    // the rows from the iso line into the face, and the distances to the next knots there
    let (rows, h1, h2): ([Option<usize>; 3], Option<f64>, Option<f64>) = match sense {
        Sense::Natural => {
            let r0 = e_idx.checked_sub(p);
            (
                [r0, r0.map(|i| i + 1), r0.map(|i| i + 2)],
                u.get(e_idx + 1).map(|k| k - value),
                u.get(e_idx + 2).map(|k| k - value),
            )
        }
        Sense::Reversed => (
            [j.checked_sub(1), j.checked_sub(2), j.checked_sub(3)],
            j.checked_sub(1).and_then(|i| u.get(i)).map(|k| value - k),
            j.checked_sub(2).and_then(|i| u.get(i)).map(|k| value - k),
        ),
    };
    let row = |i: Option<usize>| -> Result<Vec<CPoint>> {
        let i = i.ok_or_else(|| invalid("no face on that side of the iso line"))?;
        Ok(s.row(i)?.iter().map(|&c| explicit(c)).collect())
    };
    let [i0, i1, i2] = rows;
    let r0 = row(i0)?;
    let v = s.v_knots().to_vec();
    let q = s.q();
    let [ra, rb] = settled_range(&Curve::new(r0.clone(), q, v.clone())?, range, tolerance)?;
    let along = |pts: Vec<CPoint>| -> Result<Curve> {
        let c = Curve::new(pts, q, v.clone())?;
        let (a, b) = c.param_bounds();
        if !(ra >= a && rb <= b && ra < rb) {
            return Err(invalid("a range outside the surface along the iso line"));
        }
        if (ra, rb) == (a, b) {
            Ok(c)
        } else {
            c.extract_seg(ra, rb)
        }
    };
    if order == 0 {
        return Ok(CrossField {
            kind: FieldKind::Iso,
            e: along(r0)?,
            n_u: None,
            n_uu: None,
            n_us: None,
            analytic: false,
        });
    }
    let h1 = h1
        .filter(|h| *h > 0.0)
        .ok_or_else(|| invalid("no face on that side of the iso line"))?;
    let pf = p as f64;
    let r1 = row(i1)?;
    let nu: Vec<CPoint> = r0
        .iter()
        .zip(&r1)
        .map(|(&a, &b)| lin4(pf / h1, b, -pf / h1, a))
        .collect();
    let nuu: Vec<CPoint> = if order >= 2 && p >= 2 {
        let h2 = h2
            .filter(|h| *h > 0.0)
            .ok_or_else(|| invalid("no face on that side of the iso line"))?;
        let r2 = row(i2)?;
        let k = pf * (pf - 1.0) / h1;
        r0.iter()
            .zip(&r1)
            .zip(&r2)
            .map(|((&a, &b), &c)| {
                let d21 = lin4(1.0 / h2, c, -1.0 / h2, b);
                let d10 = lin4(1.0 / h1, b, -1.0 / h1, a);
                lin4(k, d21, -k, d10)
            })
            .collect()
    } else {
        vec![CPoint::ZERO; r0.len()]
    };
    let e = along(r0)?;
    // `u` is measured into the face on both sides: the rows are already signed
    let nu = along(nu)?;
    let nuu = along(nuu)?;
    regular_along(&e, &nu, cancel)?;
    field(FieldKind::Iso, e, &nu, nuu, Sense::Natural, order)
}

/// The line `u = value` of `s` on the knot of `s` it is one line with within `tolerance`: the knot
/// that every column of the net, as a curve across, puts `value` on ([`onto_knot`]). The surface
/// between the two is then within `tolerance` of the line, each of its points being a combination
/// of the columns' with positive weights. `value` itself where some column keeps it.
fn settled_across(s: &Surface, value: f64, tolerance: f64) -> Result<f64> {
    let columns = s.v_knots().len().saturating_sub(s.q() + 1);
    let rows = s.u_knots().len().saturating_sub(s.p() + 1);
    let mut line: Option<f64> = None;
    for j in 0..columns {
        let mut pts = Vec::new();
        for i in 0..rows {
            pts.push(s.cpt(i, j)?);
        }
        let x = onto_knot(
            &Curve::new(pts, s.p(), s.u_knots().to_vec())?,
            value,
            tolerance,
        )?;
        if x == value || line.is_some_and(|l| l != x) {
            return Ok(value);
        }
        line = Some(x);
    }
    Ok(line.unwrap_or(value))
}

/// Refuses a field whose homogeneous normal `w (P' × Q) + w_u (P × P') + w' (Q × P)` has a
/// zero: the neighbour has no tangent plane at some point of the curve.
fn regular_along(e: &Curve, nu: &Curve, cancel: Option<&CancelToken>) -> Result<()> {
    let d = deriv(e)?;
    let w = coord(e, 3)?;
    let wu = coord(nu, 3)?;
    let wd = coord(&d, 3)?;
    let a = fmul(&w, &cross(&d, nu)?)?;
    let b = fmul(&wu, &cross(e, &d)?)?;
    let c = fmul(&wd, &cross(nu, e)?)?;
    let m = combo(&[(1.0, &a), (1.0, &b), (1.0, &c)])?;
    let (pe, pd, pn) = (max_abs(e), max_abs(&d), max_abs(nu));
    let (we, wdm, wn) = (max_w(e), max_w(&d), max_w(nu));
    let magnitude = 2.0 * (we * pd * pn + wn * pe * pd + wdm * pn * pe);
    let n = ops(m.degree(), m.knots().len(), 2);
    if no_zero(&m, n, magnitude, cancel)? {
        Ok(())
    } else {
        Err(invalid(
            "the neighbour has no tangent plane at some point of the curve (a pole or an apex)",
        ))
    }
}

/// The field of a plane of normal `normal` along the curve `e` lying on it:
/// `N^h_u = ±(n × ẽ, 0)`, `N^h_uu = 0`. The caller checks [`on_plane`] first.
pub fn plane(e: &Curve, normal: Vec3, sense: Sense, order: usize) -> Result<CrossField> {
    check_order(order)?;
    let n = unit(normal)?;
    let eh = homog(e)?;
    let nu = crossed_by(n, &tangent_h(&eh)?)?;
    let nuu = scaled(&nu, 0.0)?;
    field(FieldKind::Plane, eh, &nu, nuu, sense, order)
}

/// The field of a cylinder's or a cone's rulings along the curve `e` lying on it:
/// `N^h_u = ±(a, 0)` or `±(P - w c, 0)`, `N^h_uu = 0`. The caller checks the on-surface
/// predicate and [`ruling_crosses`] first.
pub fn ruled(e: &Curve, ruling: Ruling, sense: Sense, order: usize) -> Result<CrossField> {
    check_order(order)?;
    let eh = homog(e)?;
    let nu = match ruling {
        Ruling::Axis(a) => constant_like(&eh, dir4(a))?,
        Ruling::Apex(c) => from_point(&eh, c)?,
    };
    let nuu = scaled(&nu, 0.0)?;
    field(FieldKind::Ruled, eh, &nu, nuu, sense, order)
}

/// The field of a sphere of centre `center` along the curve `e` lying on it: rotation
/// about the curve's tangent, `N^h_u = ±(ẽ × r̃, 0)`, `N^h_uu = (ẽ × (ẽ × r̃), 0)`. The caller
/// checks [`on_sphere`] first.
pub fn sphere(e: &Curve, center: Vec3, sense: Sense, order: usize) -> Result<CrossField> {
    check_order(order)?;
    let eh = homog(e)?;
    let t = tangent_h(&eh)?;
    let nu = cross(&t, &from_point(&eh, center)?)?;
    let nuu = if order >= 2 {
        cross(&t, &nu)?
    } else {
        scaled(&nu, 0.0)?
    };
    field(FieldKind::Sphere, eh, &nu, nuu, sense, order)
}

/// The field of a surface of revolution about the axis through `point` along `axis` along the
/// curve `e` lying on it: rotation about the axis, `N^h_u = ±(a × r̃, 0)`,
/// `N^h_uu = (a × (a × r̃), 0)`. The caller checks the on-surface predicate and
/// [`crosses_parallels`] first. The profile may be a spline whose bend jumps, so the field does not count
/// as one analytic surface: the caller says so where it is ([`CrossField::analytic`]), as on a cylinder,
/// a cone or a torus.
pub fn revolution(
    e: &Curve,
    point: Vec3,
    axis: Vec3,
    sense: Sense,
    order: usize,
) -> Result<CrossField> {
    check_order(order)?;
    if !(axis.length_squared() > 0.0) {
        return Err(invalid("a zero direction for a plane normal or an axis"));
    }
    let eh = homog(e)?;
    let nu = crossed_by(axis, &from_point(&eh, point)?)?;
    let nuu = crossed_by(axis, &nu)?;
    field(FieldKind::Revolution, eh, &nu, nuu, sense, order)
}

/// Where a [`sampled`] field on `knots` of degree `degree` is read: the knots' Greville
/// abscissae, `(t_{i+1} + ... + t_{i+p}) / p` for each of the `knots.len() - p - 1` control
/// points, in increasing order; on clamped knots the first is the range's start and the last its
/// end exactly (module notes).
///
/// Refused: a degree of 0 and fewer knots than `2 (p + 1)`.
pub fn sample_sites(knots: &[f64], degree: usize) -> Result<Vec<f64>> {
    let count = knots
        .len()
        .checked_sub(degree + 1)
        .filter(|&n| degree >= 1 && n > degree)
        .ok_or_else(|| invalid("too few knots for a sampled field of this degree"))?;
    let p = degree as f64;
    let mut out = Vec::new();
    for i in 0..count {
        let window = knots
            .get(i + 1..=i + degree)
            .ok_or_else(|| invalid("too few knots for a sampled field of this degree"))?;
        // the clamped ends are the range's ends exactly, not a rounded mean of equal knots
        let site = match (window.first(), window.last()) {
            (Some(&f), Some(&l)) if f == l => f,
            _ => window.iter().sum::<f64>() / p,
        };
        out.push(site);
    }
    Ok(out)
}

/// The field sampled from the neighbour's derivatives at stations (F): `N^h_u = (w N_u, 0)`,
/// `N^h_uu = (w N_uu, 0)` and `N^h_us = (w' N_u + w N_us, 0)` at each station (`w, w'` the
/// curve's weight and its derivative there), each interpolated on `knots` with degree `degree`
/// ([`interp_given_params`]; one station per control point, each at its Greville abscissa,
/// [`sample_sites`]; module notes). The stations' derivatives are the caller's, already signed
/// into the face. Exact at the stations only. The caller says where the neighbour is one analytic surface
/// ([`CrossField::analytic`]).
///
/// Refused: knots that do not span the curve's parameter range exactly, stations that are not at
/// the knots' [`sample_sites`] one for one, and the interpolation's own refusals.
pub fn sampled(
    e: &Curve,
    stations: &[Station],
    knots: &[f64],
    degree: usize,
    order: usize,
) -> Result<CrossField> {
    check_order(order)?;
    let eh = homog(e)?;
    if order == 0 {
        return Ok(CrossField {
            kind: FieldKind::Sampled,
            e: eh,
            n_u: None,
            n_uu: None,
            n_us: None,
            analytic: false,
        });
    }
    let (a, b) = eh.param_bounds();
    if knots.first() != Some(&a) || knots.last() != Some(&b) {
        return Err(invalid("the stations' knots must span the curve's range"));
    }
    let sites = sample_sites(knots, degree)?;
    if sites.len() != stations.len() || sites.iter().zip(stations).any(|(&x, st)| x != st.param) {
        return Err(invalid(
            "the stations must lie at the knots' Greville abscissae, one per control point",
        ));
    }
    let mut params = Vec::new();
    let (mut nu, mut nuu, mut nus) = (Vec::new(), Vec::new(), Vec::new());
    for st in stations {
        if !(st.param >= a && st.param <= b) {
            return Err(invalid("a station outside the curve"));
        }
        let side = if st.param >= b {
            Side::Right
        } else {
            Side::Left
        };
        let d = eh.derivs_at_knot(st.param, side, 1)?;
        let (Some(p0), Some(p1)) = (d.first(), d.get(1)) else {
            return Err(invalid("a derivative the evaluation did not give"));
        };
        let (w, wd) = (p0.w, p1.w);
        params.push(st.param);
        nu.push(dir4(st.n_u * w));
        nuu.push(dir4(st.n_uu * w));
        nus.push(dir4(st.n_u * wd + st.n_us * w));
    }
    let kv = KnotVector::from_slice(knots)?;
    let fit = |values: &[CPoint]| -> Result<Curve> {
        let c = interp_given_params(values, &params, &kv, degree)?;
        map_pts(&c, |p| dir4(xyz(explicit(p))))
    };
    let n_u = fit(&nu)?;
    let (n_uu, n_us) = if order >= 2 {
        (Some(fit(&nuu)?), Some(fit(&nus)?))
    } else {
        (None, None)
    };
    Ok(CrossField {
        kind: FieldKind::Sampled,
        e: eh,
        n_u: Some(n_u),
        n_uu,
        n_us,
        analytic: false,
    })
}

#[cfg(test)]
mod tests;
