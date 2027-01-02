//! The curve where a surface meets a plane between two points known on both, traced on the
//! plane's equation.
//!
//! Upstream: the SolidCraft fork's `source/SMLib/src/SmFilletGeom.cpp`
//! (tangency-labs/smlib@5bdcddf, with @14a6daa's quarter points and start direction; WR-682).
//!
//! | Rust                  | Upstream               |
//! |-----------------------|------------------------|
//! | [`surface_plane_curve`] | `sm_SurfacePlaneCurve` |
//!
//! Deviations: out-params become return values; the context argument is dropped; `UVRate`'s
//! `(void)Eval` becomes `?`, where upstream would read an unset derivative array after a
//! failed evaluation. A blend by its definition is evaluated as its certified net where the
//! net's bound is within the tenth of `tol` the curve is held to (#2510). An end goes onto
//! the crossing by the least 3D step, not `OntoPlane`'s least uv step, and the curve ends
//! there, not at the given point (#2907): a point within `tol` of both surfaces is what the
//! vertices are, and the curve is held to the crossing itself. Not the fork's (#15767): a start
//! tangent the heading orients out through an open side of the domain is reversed into it. A
//! start within `tol` of that side, in 3D, is on it: an End's rib from a rail's end on the side
//! of a round's section starts that close inside it, and where the rib turns back, its chord
//! heads out (a cone's rim round running out into a chamfer's plane: the rib leaves the cone's
//! rail up the ridge and turns back to the top's rail, 105 degrees off its chord).
//! Not the fork's: the march's
//! last step, onto the end, takes no turn test, so one turning past a right angle leaves the
//! end's tangent reversed, and a span ending on it can't be fitted however often it is split
//! (the goldens' generated `blend.fillet_geom_p2` case `gen0177`, at `ang_tol` 1.2, was fitted
//! only by chance in its last pass); each refinement pass orients every station's tangent
//! along the tangent of the station before it. Not the fork's: a station off
//! the surface's domain in a direction the surface is not closed in is rejected; the step is
//! halved first (as for a turn past `ang_tol`), because on a surface whose parameter speed
//! varies steeply (a chamfer's ruled surface between rational rails with unequal weights, #2797)
//! a linear UV step from a slow side can overshoot the entire domain before landing on the
//! crossing. When the halved step vanishes while still off the domain, the trace reports leaving
//! its domain (`SM_ERR`), where the fork marches on along the B-spline's extrapolation (the
//! goldens' generated `blend.fillet_geom_p2` case `gen0014` reached u = -6e5 on a surface of
//! domain [0, 1]). Bounds: the march
//! and the refinement together hold at most [`MAX_STATIONS`] stations; a curve whose spans
//! still miss the exact curve when refining would pass it can't be fitted (`SM_ERR`), as when
//! its 20 passes run out. Each pass splits every span that misses, so without the bound a
//! curve that never fits doubles its stations each pass (the goldens' generated
//! `blend.fillet_geom_p2` case `gen0014` ran out of memory). Not the fork's: a span off the
//! exact curve is split at a point of the crossing in the middle half of its chord, marched
//! from its first station, not at the uv cubic's middle put back on the plane. Where the
//! surface's speed varies steeply along the crossing (a chamfer's ruled surface between rails
//! whose weights differ 58-fold, #19967), a station's uv rate is large, the uv cubic leaves
//! the span, and its middle put back on the plane lies outside the span: every pass split the
//! same spans again until the passes ran out. A span with no such point is left as it is; a pass
//! that splits no span while one still misses ends the fit as one past its cap
//! ([`BlendFailure::PlaneCurveFitCap`]), as every later pass would repeat it. So does a pass where
//! such a span comes back as the pass before left it, whatever else was split: it misses in every
//! later pass too, while the other spans went on to the cap of stations, for minutes (#46597: a rib
//! 0.001 long where a round's surface nearly touches the end face). Not the
//! fork's (tangency-labs/solidcore#3441): the plane's frame is read at the point of its domain
//! nearest uv (0, 0), where the fork read it at (0, 0) itself, and the curve's uv on the plane
//! is counted from that point. A plane is evaluated with its uv clamped to its domain, so on
//! a plane whose domain misses (0, 0) every uv came out short by the clamped point's (a
//! chamfer's plane over u in [40, 120] gave uv 40 short, and an End's rib on it 40 mm off its
//! curve). Not the fork's (SolidCraft #26813): an end placed just past a parameter value where
//! the surface's parameter speed jumps (two spans of a blend's spine meet there with different
//! speeds; `onto_plane_nearest` lands within rounding of it, on either side) is taken on the
//! curve's side of that value: the side the curve leaves its start to (its start tangent's
//! uv rate) and reaches its end from (the uv rate of the march's last station before it), and
//! only where that moves the end by no more than a thousandth of `tol` from the accepted
//! point and from the plane; an end that would move further stays where it was accepted. The
//! surface's derivatives are read at the station itself, so
//! past the jump the end station's uv rate was the far span's, not the one the curve arrives
//! with: the uv cubic into the end missed the crossing however often its span was split, and
//! the splits left a hook in uv at the end, of a radius under the check's (a round's end rib
//! ending at the corner of its face's domain, 2e-13 past the next span, with 14 passes).
//!
//! Failures (#15034): three reviewed defects report a successful evaluation missing its
//! promised first derivatives, a non-positive plane Gram determinant after its axes' cross
//! product was unitized, or no speed on re-evaluating an accepted unit-speed station. The
//! named causes are [`BlendFailure::PlaneCurveTouches`], [`BlendFailure::PlaneCurveEndOff`],
//! [`BlendFailure::PlaneCurveLeavesDomain`], [`BlendFailure::PlaneCurveStepVanished`] (a
//! stopped march, a defect), and [`BlendFailure::PlaneCurveFitCap`]. All keep `SM_ERR`.
//! Four unreachable checks are deleted: no last station (the trace starts with one and only
//! grows), a reversed end tangent (the tangent is oriented to the previous one), and two
//! missing span arc lengths (one arc-length entry is built for every station).

#![allow(clippy::neg_cmp_op_on_partial_ord)] // a NaN must take the failing branch, as upstream

use crate::curve::curve::Curve;
use crate::error::blend::BlendFailure;
use crate::error::{Result, SolidError};
use crate::geom::vector2d::Point2;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Point3, Vec3};
use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::knots::Side;
use crate::surface::procedural_blend::NetScope;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;

const OP: &str = "blend::fillet_geom::surface_plane_curve::surface_plane_curve";

/// The most stations the trace holds, marched and refined.
const MAX_STATIONS: usize = 100_000;

/// The three curves of [`surface_plane_curve`].
#[derive(Debug)]
pub struct SurfacePlaneCurves {
    /// `rp3D`.
    pub curve_3d: Curve,
    /// `rpUVSurf`: its uv on the surface.
    pub uv_surface: Curve,
    /// `rpUVPlane`: its uv on the plane.
    pub uv_plane: Curve,
}

/// `smos_Max`.
fn smax(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

/// `D`, `Du` and `Dv` of `surface` at `uv` (`Evaluate(uv, 1, 1, TRUE, TRUE, FALSE, .., FALSE)`).
fn first_derivs(k: &Kernel, surface: &Surface, uv: Point2) -> Result<(Vec3, Vec3, Vec3)> {
    let flags = EvaluateFlags {
        u_side: Side::Left,
        v_side: Side::Left,
        only_upper_half: false,
        non_zero_tangents: false,
    };
    let d = surface.evaluate(k, uv, 1, 1, flags)?;
    let at = |i: usize, j: usize| {
        d.get(i).and_then(|row| row.get(j)).copied().ok_or_else(|| {
            SolidError::blend(OP, BlendFailure::Defect {
                why: "the surface's evaluation succeeded but returned no first derivative at the requested order, which the evaluator promises for the orders asked",
            })
        })
    };
    Ok((at(0, 0)?, at(1, 0)?, at(0, 1)?))
}

/// What the routine solves on: the surface and the plane's point, axes and normal.
struct Tracer<'a> {
    k: &'a Kernel,
    surf: &'a Surface,
    origin: Point3,
    normal: Vec3,
    plane_u: Vec3,
    plane_v: Vec3,
    g11: f64,
    g12: f64,
    g22: f64,
    det_g: f64,
    scale: f64,
}

impl Tracer<'_> {
    /// `PlaneUV`: the plane's uv of a vector in it.
    fn plane_uv(&self, v: Vec3) -> Vec3 {
        let (a, b) = (v.dot(self.plane_u), v.dot(self.plane_v));
        Vec3::new(
            (self.g22 * a - self.g12 * b) / self.det_g,
            (self.g11 * b - self.g12 * a) / self.det_g,
            0.0,
        )
    }

    /// `Eval`: `D`, `Du`, `Dv` on the surface and the plane's equation there.
    fn eval(&self, uv: Point2) -> Result<(Vec3, Vec3, Vec3, f64)> {
        let (d, du, dv) = first_derivs(self.k, self.surf, uv)?;
        Ok((d, du, dv, (d - self.origin).dot(self.normal)))
    }

    /// `OntoPlane`: onto the plane's equation from a guess, by minimum-norm Newton steps.
    fn onto_plane(&self, uv: &mut Point2) -> Result<bool> {
        for _ in 0..40 {
            let (_, su, sv, g) = self.eval(*uv)?;
            let (gu, gv) = (su.dot(self.normal), sv.dot(self.normal));
            let gg = gu * gu + gv * gv;
            if !(gg > 0.0) {
                return Ok(false);
            }
            let (du, dv) = (-g * gu / gg, -g * gv / gg);
            *uv = Point2::new(uv.x + du, uv.y + dv);
            if g.abs() <= 1.0e-12 * self.scale
                && du.abs() + dv.abs() <= 1.0e-14 * (1.0 + uv.x.abs() + uv.y.abs())
            {
                return Ok(true);
            }
        }
        let (_, _, _, g) = self.eval(*uv)?;
        Ok(g.abs() <= 1.0e-10 * self.scale)
    }

    /// From `uv`, the crossing's point nearest in 3D: Newton steps of least 3D length, the
    /// surface's first fundamental form weighing the uv step. [`Tracer::onto_plane`]'s
    /// least uv step runs along the crossing wherever the parameters' speeds differ.
    fn onto_plane_nearest(&self, uv: &mut Point2) -> Result<bool> {
        for _ in 0..40 {
            let (_, su, sv, g) = self.eval(*uv)?;
            let (gu, gv) = (su.dot(self.normal), sv.dot(self.normal));
            let (e, f, h) = (su.dot(su), su.dot(sv), sv.dot(sv));
            let (mu, mv) = (h * gu - f * gv, e * gv - f * gu);
            let gg = gu * mu + gv * mv;
            if !(gg > 0.0) {
                return Ok(false);
            }
            let (du, dv) = (-g * mu / gg, -g * mv / gg);
            *uv = Point2::new(uv.x + du, uv.y + dv);
            if g.abs() <= 1.0e-12 * self.scale
                && du.abs() + dv.abs() <= 1.0e-14 * (1.0 + uv.x.abs() + uv.y.abs())
            {
                return Ok(true);
            }
        }
        let (_, _, _, g) = self.eval(*uv)?;
        Ok(g.abs() <= 1.0e-10 * self.scale)
    }

    /// The end `uv` of a curve that leaves it towards `inward` (a uv direction), on the curve's
    /// side of a jump in the surface's parameter speed: `uv` itself where the first derivatives
    /// a step of 1e-10 (of the parameters' size) inward are the ones at `uv`, to 1e-4 of
    /// their lengths; else the last parameter, by bisection between the two, whose derivatives
    /// are still the inward ones. A smooth surface's derivatives change over that step by its
    /// length over the parameter's radius of curvature, far under 1e-4, so only a jump moves
    /// the end, and by less than the step.
    fn on_curve_side(&self, uv: Point2, inward: Point2) -> Result<Point2> {
        let length = (inward.x * inward.x + inward.y * inward.y).sqrt();
        if !(length > 0.0) {
            return Ok(uv);
        }
        let step = 1.0e-10 * (1.0 + uv.x.abs() + uv.y.abs()) / length;
        let mut inside = Point2::new(uv.x + step * inward.x, uv.y + step * inward.y);
        let (_, su, sv, _) = self.eval(inside)?;
        let same = |at: Point2| -> Result<bool> {
            let (_, u, v, _) = self.eval(at)?;
            Ok((u - su).length() <= 1.0e-4 * su.length()
                && (v - sv).length() <= 1.0e-4 * sv.length())
        };
        if same(uv)? {
            return Ok(uv);
        }
        let mut outside = uv;
        for _ in 0..80 {
            let middle = Point2::new(0.5 * (inside.x + outside.x), 0.5 * (inside.y + outside.y));
            if (middle.x == inside.x && middle.y == inside.y)
                || (middle.x == outside.x && middle.y == outside.y)
            {
                break;
            }
            if same(middle)? {
                inside = middle;
            } else {
                outside = middle;
            }
        }
        Ok(inside)
    }

    /// The accepted end `uv` (the surface's point `x` there), taken on the curve's side of a
    /// jump in the surface's parameter speed ([`Tracer::on_curve_side`], `inward` the uv
    /// direction the curve runs in from the end): its parameters and point there. `None`
    /// where the end stays as accepted: no jump is found, or the end on the curve's side is
    /// further than a thousandth of `tol` from `x` or from the plane (a jump the end is
    /// really past, or derivatives that only vary steeply over the probe's step), or further
    /// than `tol` from `asked`, the point the end was given as.
    fn sided_end(
        &self,
        uv: Point2,
        x: Point3,
        asked: Point3,
        inward: Point2,
        tol: f64,
    ) -> Result<Option<(Point2, Point3)>> {
        let sided = self.on_curve_side(uv, inward)?;
        if sided.x == uv.x && sided.y == uv.y {
            return Ok(None);
        }
        let at = self.surf.evaluate_point(self.k, sided)?;
        let off = smax(at.distance(x), (at - self.origin).dot(self.normal).abs());
        if !(off <= 1.0e-3 * tol && at.distance(asked) <= tol) {
            return Ok(None);
        }
        Ok(Some((sided, at)))
    }

    /// `Tangent`: the unit 3D tangent at `uv` along the level line and its uv rate, oriented
    /// by `dir`.
    fn tangent(&self, uv: Point2, dir: Vec3) -> Result<(Vec3, Point2)> {
        let (_, su, sv, _) = self.eval(uv)?;
        let (gu, gv) = (su.dot(self.normal), sv.dot(self.normal));
        let t = su * gv - sv * gu;
        let len = t.length();
        if !(len > 0.0) {
            return Err(SolidError::blend(
                OP,
                BlendFailure::PlaneCurveTouches { u: uv.x, v: uv.y },
            ));
        }
        let (mut a, mut b) = (gv / len, -gu / len);
        let mut t = t * (1.0 / len);
        if t.dot(dir) < 0.0 {
            t = -t;
            a = -a;
            b = -b;
        }
        Ok((t, Point2::new(a, b)))
    }

    /// A point of the crossing between two stations, to split their span at, marched from
    /// `a` as the trace marches: a step along the tangent, onto the plane's equation by
    /// [`Tracer::onto_plane`], its tangent turning by at most `ang_tol`, halved where it turns
    /// too far and grown by half where it turns by under a quarter of that. Each step starts on
    /// the stretch of the crossing `a` lies on, so its point is on that stretch as far as the
    /// trace's own stations are, not on another branch passing between the stations (where a
    /// point put back on the plane from the chord's middle in uv can land). Taken once it lies
    /// in the middle half of their chord (its side of the plane through the chord's middle,
    /// normal to it, at most a quarter of the chord's length from that plane), so each new
    /// span keeps at least a quarter of the old one; a step landing past the middle half is
    /// halved. The crossing runs from `a` behind the middle half to `b` past it, so it crosses
    /// the middle half on the way; neither its distance to the stations nor its side tells
    /// its progress: on a deep span (a hairpin, its chord across the bend) it first runs away
    /// from the chord, and the point in the middle lies farther from either station than the
    /// chord is long. The first step is half the chord. `None` where a station has no speed,
    /// a side is not a number, or 256 steps find no point in the middle half.
    fn between_in_domain(
        &self,
        a: &Station,
        b: &Station,
        ang_tol: f64,
        on_domain: &impl Fn(Point2) -> bool,
    ) -> Result<Option<Point2>> {
        let chord = b.x - a.x;
        let mid = a.x + chord * 0.5;
        let length = chord.length();
        if !(length > 0.0) {
            return Ok(None);
        }
        let (mut last, mut h) = (*a, 0.5 * length);
        for _ in 0..256 {
            let (_, su, sv, _) = self.eval(last.uv)?;
            let speed = (su * last.rate.x + sv * last.rate.y).length();
            if !(speed > 0.0) {
                return Ok(None);
            }
            let predicted = Point2::new(
                last.uv.x + h * last.rate.x / speed,
                last.uv.y + h * last.rate.y / speed,
            );
            let mut uv = predicted;
            let ok = match self.onto_plane(&mut uv) {
                Ok(ok) => ok,
                Err(_) if !on_domain(predicted) || !on_domain(uv) => false,
                Err(err) => return Err(err),
            };
            if !ok || !on_domain(uv) {
                h *= 0.5;
                continue;
            }
            let (t, rate) = self.tangent(uv, last.t)?;
            let x = self.eval(uv)?.0;
            // the signed distance from the middle plane, along the chord
            let side = (x - mid).dot(chord) / length;
            if !side.is_finite() {
                return Ok(None);
            }
            let turn = t.angle_between(last.t)?;
            if !(turn <= ang_tol) || side > 0.25 * length {
                h *= 0.5;
                continue;
            }
            if side >= -0.25 * length {
                return Ok(Some(uv));
            }
            if turn < 0.25 * ang_tol {
                h *= 1.5;
            }
            last = Station { uv, x, t, rate };
        }
        Ok(None)
    }

    /// `UVRate`: the uv rate of station `rate` per unit 3D length.
    fn uv_rate_per_length(&self, uv: Point2, rate: Point2) -> Result<Vec3> {
        let (_, su, sv, _) = self.eval(uv)?;
        let speed = (su * rate.x + sv * rate.y).length();
        Ok(Vec3::new(rate.x / speed, rate.y / speed, 0.0))
    }
}

/// One station of the trace.
#[derive(Clone, Copy, PartialEq)]
struct Station {
    uv: Point2,
    x: Point3,
    t: Vec3,
    rate: Point2,
}

/// A cubic B-spline with Bézier knots: `dim` 3 for the curve, 2 for its uv.
fn hermite(dim: u64, control: &[Point3], mult: &[usize], knots: &[f64]) -> Result<Curve> {
    Ok(Curve::from(BSplineCurve::create_canonical(
        &CanonicalData {
            dim,
            degree: 3,
            control_points: control,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: mult,
            knots,
            knot_type: KnotType::PiecewiseBezierKnots,
            weights: None,
            trim: None,
        },
    )?))
}

/// `sm_SurfacePlaneCurve`: the curve where `surf` meets `plane` between two points known on
/// both: the zero set of `g(u, v) = (S(u, v) - O) . N` on `surf`, traced from `start` to
/// `end`, its points solved on `surf` onto the plane's equation. A plane is unbounded: its
/// own domain does not limit the curve.
///
/// Each station is the surface's point nearest the predicted one on `g = 0`, the step along
/// the level line cut to keep the turn of its 3D tangent under `ang_tol`. The three curves are
/// cubic Hermite interpolants of the stations, a span split where a quarter point is off the
/// exact curve by more than a tenth of `tol`, at a point of the crossing in the middle half of
/// the span's chord.
///
/// `start_dir`: the way the curve leaves `start`; `None`: towards `end`.
///
/// # Errors
///
/// Typed blend causes with status `SM_ERR` for an end off the crossing, a surface that
/// touches the plane, a trace leaving the surface's domain or whose step vanishes, and a
/// fit past its work cap; reviewed defects with the same status for broken evaluation or
/// tracing invariants; those of the evaluations and the point drops.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)] // one upstream routine
pub fn surface_plane_curve(
    k: &Kernel,
    surf: &Surface,
    plane: &Surface,
    start: Point3,
    end: Point3,
    start_dir: Option<Vec3>,
    tol: f64,
    ang_tol: f64,
) -> Result<SurfacePlaneCurves> {
    // the curve is held to a tenth of `tol` of the exact one: a blend by its definition
    // whose net's bound is within that evaluates as its net (#2510)
    let _scope = NetScope::within(k, 0.1 * tol);
    // the plane: O + (u - u0) Pu + (v - v0) Pv, read at (u0, v0), the point of its STEP domain
    // nearest (0, 0) ((0, 0) itself where the domain holds it): a plane is evaluated with its
    // uv clamped to that domain, so O is the point the plane gives there, and a uv on the
    // plane is (u0, v0) plus its offset from O
    let base = plane
        .step_uv_domain_with_nurb(k)?
        .clamp_point(Point2::new(0.0, 0.0));
    let (origin, plane_u, plane_v) = first_derivs(k, plane, base)?;
    let normal = plane_u.cross(plane_v).unitize()?;
    let (g11, g12, g22) = (
        plane_u.dot(plane_u),
        plane_u.dot(plane_v),
        plane_v.dot(plane_v),
    );
    let det_g = g11 * g22 - g12 * g12;
    if !(det_g > 0.0) {
        return Err(SolidError::blend(OP, BlendFailure::Defect {
            why: "the cutting plane's Gram determinant is not positive though its axes' cross product was just unitized, so the axes are independent and only the determinant's arithmetic can have failed",
        }));
    }
    let tr = Tracer {
        k,
        surf,
        origin,
        normal,
        plane_u,
        plane_v,
        g11,
        g12,
        g22,
        det_g,
        scale: smax(1.0, start.distance(end)),
    };

    // both ends on the surface
    let dom = surf.natural_uv_domain_with_nurb(k)?;
    let mut end_uv = [Point2::new(0.0, 0.0); 2];
    let mut end_x = [start, end];
    // where the surface's evaluation clamps uv into a domain, an end solved past that domain's
    // side is the side's own point: the solve saw the side's point and partials there, while
    // a blend's point by its definition is read past the side, off the plane (#41144)
    let evaluated = surf.evaluation_domain(k)?;
    for (((uv, x), &p), at_end) in end_uv
        .iter_mut()
        .zip(end_x.iter_mut())
        .zip([start, end].iter())
        .zip([false, true])
    {
        let d = surf.drop_point::<NoObject>(k, p, &dom, &DropPointOptions::default())?;
        *uv = d.result_uv;
        let ok = if d.success {
            tr.onto_plane_nearest(uv)?
        } else {
            false
        };
        if let Some(side) = evaluated.as_ref().filter(|_| ok) {
            *uv = side.clamp_point(*uv);
        }
        let on = surf.evaluate_point(k, *uv)?;
        if !ok || on.distance(p) > tol || (p - origin).dot(normal).abs() > tol {
            return Err(SolidError::blend(
                OP,
                BlendFailure::PlaneCurveEndOff {
                    at_end,
                    distance: if ok {
                        Some(smax(on.distance(p), (p - origin).dot(normal).abs()))
                    } else {
                        None
                    },
                },
            ));
        }
        *x = on;
    }
    let [mut start_uv, mut stop_uv] = end_uv;
    let [mut start_x, mut stop_x] = end_x;
    // the curve stays on the surface: within its domain (widened to the accepted end
    // parameters, which `onto_plane_nearest` may place within `tol` of an open side), but
    // across a seam it is closed over
    let closed =
        |param| -> Result<bool> { Ok(surf.is_closed(k, &dom, param, Some(tol), false)?.0) };
    let (closed_u, closed_v) = (closed(SurfParamType::U)?, closed(SurfParamType::V)?);
    let trace_lo = Point2::new(
        dom.min().x.min(start_uv.x).min(stop_uv.x),
        dom.min().y.min(start_uv.y).min(stop_uv.y),
    );
    let trace_hi = Point2::new(
        dom.max().x.max(start_uv.x).max(stop_uv.x),
        dom.max().y.max(start_uv.y).max(stop_uv.y),
    );
    let pad = |a: f64, b: f64| 1.0e-12 * (1.0 + a.abs() + b.abs());
    let (pu, pv) = (pad(trace_lo.x, trace_hi.x), pad(trace_lo.y, trace_hi.y));
    let on_domain = |uv: Point2| {
        (closed_u || (uv.x >= trace_lo.x - pu && uv.x <= trace_hi.x + pu))
            && (closed_v || (uv.y >= trace_lo.y - pv && uv.y <= trace_hi.y + pv))
    };

    // the stations: from the start, along the level line, to the end
    let (mut t0, mut r0) = tr.tangent(start_uv, start_dir.unwrap_or(end - start))?;
    // Not the fork's (#15767): a curve on the surface between two points cannot start by
    // leaving its domain. From a start on an open side of the domain, a tangent oriented by
    // the heading (the chord to the end, where none is given) that leaves through that side
    // by more than `ang_tol` is the level line's other branch: the curve takes the one into
    // the domain. The chord heads the wrong way where the curve turns through more than a
    // half turn, as a round's end rib does where the round nearly fills the end face.
    // A start within `tol` of a side, in 3D, is on it: the ends are placed to `tol`.
    let (_, su0, sv0, _) = tr.eval(start_uv)?;
    let side_pad = |pad: f64, speed: f64| {
        if speed > 0.0 {
            pad.max(tol / speed)
        } else {
            pad
        }
    };
    let (su_pad, sv_pad) = (side_pad(pu, su0.length()), side_pad(pv, sv0.length()));
    let leaves = |rate: Point2| {
        let out = |at: f64, lo: f64, hi: f64, pad: f64, rate: f64| {
            (at <= lo + pad && rate < 0.0) || (at >= hi - pad && rate > 0.0)
        };
        (
            !closed_u && out(start_uv.x, trace_lo.x, trace_hi.x, su_pad, rate.x),
            !closed_v && out(start_uv.y, trace_lo.y, trace_hi.y, sv_pad, rate.y),
        )
    };
    let steep = |rate: Point2, (out_u, out_v): (bool, bool)| {
        (out_u && (rate.x * su0.length()).abs() > det::sin(ang_tol))
            || (out_v && (rate.y * sv0.length()).abs() > det::sin(ang_tol))
    };
    let flipped = Point2::new(-r0.x, -r0.y);
    if steep(r0, leaves(r0)) && leaves(flipped) == (false, false) {
        t0 = -t0;
        r0 = flipped;
    }
    // the start on the curve's side of a jump in the surface's parameter speed (#26813): the
    // side its tangent leaves it to
    if let Some((uv, x)) = tr.sided_end(start_uv, start_x, start, r0, tol)? {
        start_uv = uv;
        start_x = x;
        (t0, r0) = tr.tangent(start_uv, t0)?;
    }
    let mut last = Station {
        uv: start_uv,
        x: start_x,
        t: t0,
        rate: r0,
    };
    let mut st = vec![last];
    let mut h = 0.0625 * start.distance(end);
    for _ in 0..MAX_STATIONS {
        k.check_cancelled(OP)?;
        if last.x.distance(end) <= 1.5 * h {
            // the last step: onto the end itself; tangent already orients te to last.t,
            // so its dot with last.t cannot be negative (nor can a NaN compare less than 0)
            // on the curve's side of a jump in the surface's parameter speed (#26813): the
            // side the march arrives from
            let back = Point2::new(-last.rate.x, -last.rate.y);
            if let Some((uv, x)) = tr.sided_end(stop_uv, stop_x, end, back, tol)? {
                stop_uv = uv;
                stop_x = x;
            }
            let (te, re) = tr.tangent(stop_uv, last.t)?;
            last = Station {
                uv: stop_uv,
                x: stop_x,
                t: te,
                rate: re,
            };
            st.push(last);
            break;
        }
        // predict: a step of h along the tangent, in uv by its rate
        let (_, su, sv, _) = tr.eval(last.uv)?;
        let speed = (su * last.rate.x + sv * last.rate.y).length();
        if !(speed > 0.0) {
            return Err(SolidError::blend(OP, BlendFailure::Defect {
                why: "re-evaluating an accepted station found no speed along the uv rate the tracer built there to have unit 3D speed on the same surface",
            }));
        }
        let predicted = Point2::new(
            last.uv.x + h * last.rate.x / speed,
            last.uv.y + h * last.rate.y / speed,
        );
        let mut next = predicted;
        let ok = match tr.onto_plane(&mut next) {
            Ok(ok) => ok,
            Err(_) if !on_domain(predicted) || !on_domain(next) => false,
            Err(err) => return Err(err),
        };
        let in_domain = ok && on_domain(next);
        let mut turned = None;
        if in_domain {
            let (tn, rn) = tr.tangent(next, last.t)?;
            turned = Some((tn, rn, tn.angle_between(last.t)?));
        }
        match turned {
            Some((tn, rn, turn)) if turn <= ang_tol => {
                let x = surf.evaluate_point(k, next)?;
                last = Station {
                    uv: next,
                    x,
                    t: tn,
                    rate: rn,
                };
                st.push(last);
                if turn < 0.25 * ang_tol {
                    h *= 1.5;
                }
            }
            _ => {
                h *= 0.5;
                if h < 1.0e-9 * tr.scale {
                    if ok && !in_domain {
                        return Err(SolidError::blend(
                            OP,
                            BlendFailure::PlaneCurveLeavesDomain {
                                u: next.x,
                                v: next.y,
                            },
                        ));
                    }
                    return Err(SolidError::blend(
                        OP,
                        BlendFailure::PlaneCurveStepVanished {
                            u: last.uv.x,
                            v: last.uv.y,
                            step: h,
                            minimum: 1.0e-9 * tr.scale,
                        },
                    ));
                }
            }
        }
    }

    // the Hermite spans, by arc length estimated by the chords, split until their quarter
    // points are on the exact curve
    // the first span of the pass before that misses with no point to split it at
    let mut stuck: Option<[Station; 2]> = None;
    for pass in 0..20 {
        // each station's tangent along the one before it (the march's last step takes no
        // turn test; a split station takes the one before it, which may lie across a bend)
        let mut before: Option<Vec3> = None;
        for here in &mut st {
            if before.is_some_and(|t| here.t.dot(t) < 0.0) {
                here.t = -here.t;
                here.rate = Point2::new(-here.rate.x, -here.rate.y);
            }
            before = Some(here.t);
        }
        // one arc-length entry per station: neither span loop below can lack its pair
        let mut s = Vec::with_capacity(st.len());
        let mut along = 0.0;
        s.push(along);
        for pair in st.windows(2) {
            if let [a, b] = pair {
                along += b.x.distance(a.x);
                s.push(along);
            }
        }
        let last_index = st.len().saturating_sub(1);
        let mult: Vec<usize> = (0..st.len())
            .map(|j| if j == 0 || j == last_index { 4 } else { 3 })
            .collect();
        let (mut cp3, mut cp_uv, mut cp_pl) = (Vec::new(), Vec::new(), Vec::new());
        for (j, ((a, b), (&sa, &sb))) in st
            .iter()
            .zip(st.iter().skip(1))
            .zip(s.iter().zip(s.iter().skip(1)))
            .enumerate()
        {
            let third = (sb - sa) / 3.0;
            let (ra, rb) = (
                tr.uv_rate_per_length(a.uv, a.rate)?,
                tr.uv_rate_per_length(b.uv, b.rate)?,
            );
            let (ua, ub) = (
                Vec3::new(a.uv.x, a.uv.y, 0.0),
                Vec3::new(b.uv.x, b.uv.y, 0.0),
            );
            let corner = Vec3::new(base.x, base.y, 0.0);
            let (pa, pb) = (
                corner + tr.plane_uv(a.x - origin),
                corner + tr.plane_uv(b.x - origin),
            );
            if j == 0 {
                cp3.push(a.x);
                cp_uv.push(ua);
                cp_pl.push(pa);
            }
            cp3.extend([a.x + a.t * third, b.x - b.t * third, b.x]);
            cp_uv.extend([ua + ra * third, ub - rb * third, ub]);
            cp_pl.extend([
                pa + tr.plane_uv(a.t) * third,
                pb - tr.plane_uv(b.t) * third,
                pb,
            ]);
        }
        let c3d = hermite(3, &cp3, &mult, &s)?;
        let uv_surface = hermite(2, &cp_uv, &mult, &s)?;
        let uv_plane = hermite(2, &cp_pl, &mult, &s)?;

        // each span at its quarters against the exact curve there, to a tenth of the tolerance;
        // a span off is split at the crossing's point between its stations
        let mut off: Vec<(usize, Point2)> = Vec::new();
        // a span that misses with no point to split at stays as it is: the first one, and whether
        // the one of the pass before is still there. That one would miss in every later pass too
        let mut missed: Option<[Station; 2]> = None;
        let mut repeats = false;
        for (j, ((&sa, &sb), (a, b))) in s
            .iter()
            .zip(s.iter().skip(1))
            .zip(st.iter().zip(st.iter().skip(1)))
            .enumerate()
        {
            k.check_cancelled(OP)?;
            let mut span_ok = true;
            for q in 1..=3 {
                let at = sa + 0.25 * f64::from(q) * (sb - sa);
                let m = c3d.evaluate_point(k, at)?;
                let w = uv_surface.evaluate_point(k, at)?;
                let w_uv = Point2::new(w.x, w.y);
                if !on_domain(w_uv) {
                    span_ok = false;
                    break;
                }
                let mut on_uv = w_uv;
                let ok = match tr.onto_plane(&mut on_uv) {
                    Ok(ok) => ok,
                    Err(_) if !on_domain(on_uv) => false,
                    Err(err) => return Err(err),
                };
                if !ok || !on_domain(on_uv) {
                    span_ok = false;
                    break;
                }
                let exact = surf.evaluate_point(k, on_uv)?;
                let on_surface = surf.evaluate_point(k, w_uv)?;
                if m.distance(exact) > 0.1 * tol || on_surface.distance(exact) > 0.1 * tol {
                    span_ok = false;
                }
            }
            if !span_ok {
                if let Some(mid_uv) = tr.between_in_domain(a, b, ang_tol, &on_domain)? {
                    off.push((j, mid_uv));
                } else {
                    let span = [*a, *b];
                    repeats = repeats || stuck == Some(span);
                    missed = missed.or(Some(span));
                }
            }
        }
        if off.is_empty() || repeats {
            if missed.is_some() {
                // the next pass would repeat this one, or the span it can't mend
                return Err(SolidError::blend(
                    OP,
                    BlendFailure::PlaneCurveFitCap {
                        stations: st.len(),
                        passes: pass + 1,
                    },
                ));
            }
            return Ok(SurfacePlaneCurves {
                curve_3d: c3d,
                uv_surface,
                uv_plane,
            });
        }
        stuck = missed;
        // insert those middles as stations
        if st.len() + off.len() > MAX_STATIONS {
            return Err(SolidError::blend(
                OP,
                BlendFailure::PlaneCurveFitCap {
                    stations: st.len(),
                    passes: pass + 1,
                },
            ));
        }
        let mut refined = Vec::with_capacity(st.len() + off.len());
        let mut pending = off.iter().peekable();
        for (j, station) in st.iter().enumerate() {
            refined.push(*station);
            if let Some(&&(_, uv)) = pending.peek().filter(|&&&(at, _)| at == j) {
                let x = surf.evaluate_point(k, uv)?;
                let (t, rate) = tr.tangent(uv, station.t)?;
                refined.push(Station { uv, x, t, rate });
                pending.next();
            }
        }
        st = refined;
    }
    Err(SolidError::blend(
        OP,
        BlendFailure::PlaneCurveFitCap {
            stations: st.len(),
            passes: 20,
        },
    ))
}

/// Whether the two end points lie on both surfaces, within `tol`, and the surfaces cross at
/// both: their normals aren't parallel there (the condition of the call in
/// `sm_SrfSrfIntersection`).
///
/// # Errors
///
/// Those of the point drops and evaluations.
pub fn ends_on_both(
    k: &Kernel,
    surfaces: [&Surface; 2],
    ends: [Point3; 2],
    tol: f64,
) -> Result<bool> {
    let mut normals = [[Vec3::new(0.0, 0.0, 0.0); 2]; 2];
    for (surface, row) in surfaces.iter().zip(normals.iter_mut()) {
        let dom = surface.natural_uv_domain_with_nurb(k)?;
        for (&p, normal) in ends.iter().zip(row.iter_mut()) {
            let d = surface.drop_point::<NoObject>(k, p, &dom, &DropPointOptions::default())?;
            if !d.success {
                return Ok(false);
            }
            let on = surface.evaluate_point(k, d.result_uv)?;
            *normal = surface.evaluate_normal(k, d.result_uv, Side::Left, Side::Left)?;
            // Not the fork's: a plane goes on as
            // itself past the face it was made for, so a point is on it by its distance to the
            // plane, not to the plane's domain, which ends at the face's edge (an end past a
            // shallow concave crease lies on the side face's plane continued)
            let off = if matches!(
                surface.kind(),
                crate::surface::surface::p2::SurfaceKind::Plane(_)
            ) && normal.length() > crate::math::EFF_ZERO
            {
                ((p - on).dot(*normal) / normal.length()).abs()
            } else {
                on.distance(p)
            };
            if off > tol {
                return Ok(false);
            }
        }
    }
    let [[a0, a1], [b0, b1]] = normals;
    for (a, b) in [(a0, b0), (a1, b1)] {
        if a.cross(b).length() <= crate::math::EFF_ZERO_SQRT * a.length() * b.length() {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
impl Tracer<'_> {
    fn between(&self, a: &Station, b: &Station, ang_tol: f64) -> Result<Option<Point2>> {
        self.between_in_domain(a, b, ang_tol, &|_| true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::extent2d::Extent2d;
    use crate::geom::vector2d::Vec2;
    use crate::kernel::KernelOptions;
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::math::{CPoint, NOW};
    use crate::surface::plane::Plane;

    /// The blossom of `x^k` in degree `n` at `i` copies of `hi` and `n - i` of `lo`: the
    /// elementary symmetric sum of degree `k` over its arguments, divided by `C(n, k)`.
    fn blossom(n: u32, k: u32, i: u32, lo: f64, hi: f64) -> f64 {
        let choose = |n: u32, k: u32| -> f64 {
            (0..k).fold(1.0, |c, j| c * f64::from(n - j) / f64::from(j + 1))
        };
        let power = |x: f64, e: u32| (0..e).fold(1.0, |p, _| p * x);
        let sum: f64 = (0..=k.min(i))
            .filter(|&r| k - r <= n - i)
            .map(|r| choose(i, r) * choose(n - i, k - r) * power(hi, r) * power(lo, k - r))
            .sum();
        sum / choose(n, k)
    }

    /// The graph `(u, v, f(u, v))` over `[u0, u1] x [v0, v1]` of the polynomial `f`, given as
    /// (coefficient, power of `u`, power of `v`) terms of degrees at most `pu` and `pv`: one
    /// Bézier patch whose control points are the polynomial's blossoms, so it is the polynomial
    /// exactly.
    fn graph(pu: u32, pv: u32, [u0, u1, v0, v1]: [f64; 4], terms: &[(f64, u32, u32)]) -> Surface {
        let net: Vec<Vec<CPoint>> = (0..=pu)
            .map(|i| {
                (0..=pv)
                    .map(|j| {
                        let x = blossom(pu, 1, i, u0, u1);
                        let y = blossom(pv, 1, j, v0, v1);
                        let z = terms
                            .iter()
                            .map(|&(c, p, q)| {
                                c * blossom(pu, p, i, u0, u1) * blossom(pv, q, j, v0, v1)
                            })
                            .sum();
                        CPoint::new(x, y, z, NOW)
                    })
                    .collect()
            })
            .collect();
        let knots = |lo: f64, hi: f64, p: u32| -> Vec<f64> {
            (0..2 * (p + 1))
                .map(|i| if i <= p { lo } else { hi })
                .collect()
        };
        let (n, m) = (usize::try_from(pu).unwrap(), usize::try_from(pv).unwrap());
        let (uk, vk) = (knots(u0, u1, pu), knots(v0, v1, pv));
        Surface::from(
            BSplineSurface::from_data(n, m, n, m, 2 * n + 1, 2 * m + 1, &net, &uk, &vk).unwrap(),
        )
    }

    /// The surface `(u, v, 1e8 (v - u^2) (v - u^2 - 5e-5))` over `[-0.02, 0.02] x
    /// [-2e-4, 4e-4]`. The plane `z = 0` crosses it on two branches, `v = u^2` and
    /// `v = u^2 + 5e-5`.
    fn two_parabolas() -> Surface {
        let (a, d) = (1.0e8, 5.0e-5);
        // f = a (v^2 - 2 u^2 v + u^4 - d v + d u^2)
        graph(
            4,
            2,
            [-0.02, 0.02, -2.0e-4, 4.0e-4],
            &[
                (a, 0, 2),
                (-2.0 * a, 2, 1),
                (a, 4, 0),
                (-a * d, 0, 1),
                (a * d, 2, 0),
            ],
        )
    }

    /// The march's last step turning past a right angle: on `(u, v, v - 100 u^2)` cut by
    /// `z = 0`, along `v = 100 u^2` from `(-0.3, 9)` down the arm to `(0.02, 0.04)` just past the
    /// vertex, its steps growing on the nearly straight arm until one reaches the end across the
    /// vertex, a turn of about 164 degrees under `ang_tol` 1.2. The curve's end tangent points the
    /// way it runs there, up the other arm (+u, +v), not back down the first one.
    #[test]
    fn a_crossing_whose_last_step_turns_past_a_right_angle_ends_on_its_way() {
        let k = Kernel::new(&KernelOptions::default());
        let c = 100.0;
        let surf = graph(2, 1, [-0.4, 0.4, -0.5, 16.0], &[(1.0, 0, 1), (-c, 2, 0)]);
        let domain = Extent2d::from_bounds(-50.0, -50.0, 50.0, 50.0);
        let floor = Surface::from(Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &domain,
        ));
        let on = |u: f64| Point3::new(u, c * u * u, 0.0);
        let r =
            surface_plane_curve(&k, &surf, &floor, on(-0.3), on(0.02), None, 1.0e-4, 1.2).unwrap();
        let ivl = r.curve_3d.natural_interval();
        let pv = r.curve_3d.evaluate(&k, ivl.max(), 1, false, true).unwrap();
        let end = pv[1];
        // the way the crossing runs at u = 0.02: (1, 2 c u, 0)
        let way = Vec3::new(1.0, 2.0 * c * 0.02, 0.0);
        assert!(end.dot(way) > 0.0, "{end:?}");
        assert!(end.angle_between(way).unwrap() < 0.1, "{end:?}");
    }

    /// SolidCraft #26813: an end a rounding error past a parameter value where the surface's
    /// parameter speed jumps. The sheet `z = 0` over `[0, 3] x [0, 1]` has `x = u` up to
    /// `u = 1` and `x = 1 + (u - 1) / 2` past it, `y = v`: one plane, its `u` half as fast
    /// past 1. The plane `x = y` crosses it in the line `u = v` up to `(1, 1, 0)`. Given the
    /// end `(1 + 1e-11, 1, 0)`, within the tolerance of that point, the end's parameters land
    /// past `u = 1`, where the line's `u` runs twice as fast as the curve arrives with. The
    /// curve's uv is the line `u = v` to its end all the same: no hook into the end.
    #[test]
    fn an_end_just_past_a_jump_in_parameter_speed_takes_the_curve_s_side_of_it() {
        let k = Kernel::new(&KernelOptions::default());
        let net: Vec<Vec<CPoint>> = [0.0, 1.0, 2.0]
            .iter()
            .map(|&x| vec![CPoint::new(x, 0.0, 0.0, NOW), CPoint::new(x, 1.0, 0.0, NOW)])
            .collect();
        let surf = Surface::from(
            BSplineSurface::from_data(
                2,
                1,
                1,
                1,
                4,
                3,
                &net,
                &[0.0, 0.0, 1.0, 3.0, 3.0],
                &[0.0, 0.0, 1.0, 1.0],
            )
            .unwrap(),
        );
        let domain = Extent2d::from_bounds(-50.0, -50.0, 50.0, 50.0);
        let half = 0.5_f64.sqrt();
        let cutter = Surface::from(Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(half, half, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec2::new(1.0, 1.0),
            &domain,
        ));
        let r = surface_plane_curve(
            &k,
            &surf,
            &cutter,
            Point3::new(0.2, 0.2, 0.0),
            Point3::new(1.0 + 1.0e-11, 1.0, 0.0),
            None,
            1.0e-4,
            0.1,
        )
        .unwrap();
        let ivl = r.uv_surface.natural_interval();
        let (lo, hi) = (ivl.min(), ivl.max());
        // along the whole curve, and ever nearer its end
        let even = (0..=200).map(|i| lo + (hi - lo) * f64::from(i) / 200.0);
        let near =
            (0..40).flat_map(|j| [0.25, 0.5, 0.75].map(|f| hi - (hi - lo) * f * det::powi(0.5, j)));
        for t in even.chain(near) {
            let uv = r.uv_surface.evaluate_point(&k, t).unwrap();
            assert!((uv.x - uv.y).abs() <= 1.0e-9, "at {t}: {uv:?}");
            assert!(uv.x <= 1.0 + 1.0e-9, "at {t}: {uv:?}");
        }
    }

    /// An end the curve's side of a jump would move further than a thousandth of the
    /// tolerance stays where it was accepted. The sheet of
    /// [`an_end_just_past_a_jump_in_parameter_speed_takes_the_curve_s_side_of_it`] with its
    /// parameters a million further on (the jump at `u = 1e6 + 1`), where the probe's step
    /// is 2e-4, and the end `(1.00001, 1.00001, 0)`, really past the jump by 2e-5 in `u`: the
    /// probe reaches the jump, whose side is 7e-6 from the plane, and the curve ends at the
    /// given point all the same, on the plane.
    #[test]
    fn an_end_really_past_a_jump_in_parameter_speed_stays_where_it_is() {
        let k = Kernel::new(&KernelOptions::default());
        let m = 1.0e6;
        let net: Vec<Vec<CPoint>> = [0.0, 1.0, 2.0]
            .iter()
            .map(|&x| vec![CPoint::new(x, 0.0, 0.0, NOW), CPoint::new(x, 2.0, 0.0, NOW)])
            .collect();
        let surf = Surface::from(
            BSplineSurface::from_data(
                2,
                1,
                1,
                1,
                4,
                3,
                &net,
                &[m, m, m + 1.0, m + 3.0, m + 3.0],
                &[m, m, m + 2.0, m + 2.0],
            )
            .unwrap(),
        );
        let domain = Extent2d::from_bounds(-50.0, -50.0, 50.0, 50.0);
        let half = 0.5_f64.sqrt();
        let cutter = Surface::from(Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(half, half, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec2::new(1.0, 1.0),
            &domain,
        ));
        let end = Point3::new(1.000_01, 1.000_01, 0.0);
        let r = surface_plane_curve(
            &k,
            &surf,
            &cutter,
            Point3::new(0.2, 0.2, 0.0),
            end,
            None,
            1.0e-6,
            0.1,
        )
        .unwrap();
        let ivl = r.curve_3d.natural_interval();
        let last = r.curve_3d.evaluate_point(&k, ivl.max()).unwrap();
        assert!(last.distance(end) <= 1.0e-9, "{last:?}");
        assert!((last.x - last.y).abs() <= 1.0e-9, "{last:?}");
    }

    /// A smooth surface's ends stay where they are accepted, however far from zero its
    /// parameters are. The sheet `(u - 1e6, v, (u - 1e6)^2)` over `u` in `[1e6, 1e6 + 1]`,
    /// cut by `y = 0` from `(0, 0, 0)` to `(1, 0, 1)`: the probe's step is 1e-4 there, over
    /// which the sheet's `u` derivative turns by 2e-4, more than the 1e-4 a jump is read
    /// from. The curve starts and ends at the given points.
    #[test]
    fn a_smooth_surface_s_ends_stay_where_they_are_far_from_the_parameters_zero() {
        let k = Kernel::new(&KernelOptions::default());
        let m = 1.0e6;
        let net: Vec<Vec<CPoint>> = [(0.0, 0.0), (0.5, 0.0), (1.0, 1.0)]
            .iter()
            .map(|&(x, z)| vec![CPoint::new(x, -1.0, z, NOW), CPoint::new(x, 1.0, z, NOW)])
            .collect();
        let surf = Surface::from(
            BSplineSurface::from_data(
                2,
                1,
                2,
                1,
                5,
                3,
                &net,
                &[m, m, m, m + 1.0, m + 1.0, m + 1.0],
                &[-1.0, -1.0, 1.0, 1.0],
            )
            .unwrap(),
        );
        let domain = Extent2d::from_bounds(-50.0, -50.0, 50.0, 50.0);
        let cutter = Surface::from(Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec2::new(1.0, 1.0),
            &domain,
        ));
        let (start, end) = (Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 1.0));
        let r = surface_plane_curve(&k, &surf, &cutter, start, end, None, 1.0e-6, 0.1).unwrap();
        let ivl = r.curve_3d.natural_interval();
        let first = r.curve_3d.evaluate_point(&k, ivl.min()).unwrap();
        let last = r.curve_3d.evaluate_point(&k, ivl.max()).unwrap();
        assert!(first.distance(start) <= 1.0e-9, "{first:?}");
        assert!(last.distance(end) <= 1.0e-9, "{last:?}");
    }

    /// An end's side is the one the curve arrives from, not the one its chord points to. The
    /// sheet `z = x - 1 + y - y^2` over `u` in `[0, 3]`, `v = y` in `[-0.5, 1.5]`, with
    /// `x = u` up to `u = 1` and `x = 1 + (u - 1) / 2` past it, cut by `z = 0`: the curve
    /// `x = 1 - y + y^2`, from `(1.24, 1.2, 0)`, past the jump, back across it at `y = 1` and
    /// on, with `x < 1`, to `(1, 0, 0)` on the jump. Given the end `(1 + 1e-11, 0, 0)` its
    /// parameters land past `u = 1`, the side the chord from the end to the start points to;
    /// the curve arrives from the other, and its uv is `u = 1 - v + v^2` to its end.
    #[test]
    fn an_end_past_a_jump_takes_the_side_the_curve_arrives_from_not_its_chord_s() {
        let k = Kernel::new(&KernelOptions::default());
        // y and y - y^2 over [-0.5, 1.5], as Bezier coefficients
        let across = [(-0.5, -0.75), (0.5, 1.25), (1.5, -0.75)];
        let net: Vec<Vec<CPoint>> = [0.0, 1.0, 2.0]
            .iter()
            .map(|&x| {
                across
                    .iter()
                    .map(|&(y, h)| CPoint::new(x, y, x - 1.0 + h, NOW))
                    .collect()
            })
            .collect();
        let surf = Surface::from(
            BSplineSurface::from_data(
                2,
                2,
                1,
                2,
                4,
                5,
                &net,
                &[0.0, 0.0, 1.0, 3.0, 3.0],
                &[-0.5, -0.5, -0.5, 1.5, 1.5, 1.5],
            )
            .unwrap(),
        );
        let domain = Extent2d::from_bounds(-50.0, -50.0, 50.0, 50.0);
        let cutter = Surface::from(Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &domain,
        ));
        let r = surface_plane_curve(
            &k,
            &surf,
            &cutter,
            Point3::new(1.24, 1.2, 0.0),
            Point3::new(1.0 + 1.0e-11, 0.0, 0.0),
            None,
            1.0e-4,
            0.1,
        )
        .unwrap();
        let ivl = r.uv_surface.natural_interval();
        let (lo, hi) = (ivl.min(), ivl.max());
        // ever nearer the end, from a twentieth of the curve before it
        let near = (0..40)
            .flat_map(|j| [0.25, 0.5, 0.75].map(|f| hi - (hi - lo) * 0.05 * f * det::powi(0.5, j)));
        for t in near.chain([hi]) {
            let uv = r.uv_surface.evaluate_point(&k, t).unwrap();
            let on = 1.0 - uv.y + uv.y * uv.y;
            assert!((uv.x - on).abs() <= 1.0e-6, "at {t}: {uv:?}");
            assert!(uv.x <= 1.0 + 1.0e-9, "at {t}: {uv:?}");
        }
        // the uv tangent at the end is the arriving branch's, du = -dv; past the jump it is
        // du = -2 dv
        let rate = r.uv_surface.evaluate(&k, hi, 1, false, true).unwrap()[1];
        assert!((rate.x / rate.y + 1.0).abs() <= 1.0e-6, "{rate:?}");
    }

    /// A span is split on the branch its stations trace. Stations at `u = -0.01` and `0.01` on
    /// `v = u^2` (a turn of 0.04 rad between them) have their chord's middle at `v = 1e-4`,
    /// above the other branch `v = u^2 + 5e-5`: the crossing's point reached from there lies on
    /// that other branch, 5e-5 off the stations' one, in the middle of the chord and nearer
    /// each station than the other is.
    #[test]
    fn a_span_is_split_on_the_branch_its_stations_trace_not_on_one_passing_between_them() {
        let k = Kernel::new(&KernelOptions::default());
        let surf = two_parabolas();
        let tr = Tracer {
            k: &k,
            surf: &surf,
            origin: Point3::new(0.0, 0.0, 0.0),
            normal: Vec3::new(0.0, 0.0, 1.0),
            plane_u: Vec3::new(1.0, 0.0, 0.0),
            plane_v: Vec3::new(0.0, 1.0, 0.0),
            g11: 1.0,
            g12: 0.0,
            g22: 1.0,
            det_g: 1.0,
            scale: 1.0,
        };
        let station = |u: f64| {
            let mut uv = Point2::new(u, u * u);
            assert!(tr.onto_plane(&mut uv).unwrap());
            assert!((uv.y - uv.x * uv.x).abs() <= 1.0e-12, "{uv:?}");
            let x = surf.evaluate_point(&k, uv).unwrap();
            let (t, rate) = tr.tangent(uv, Vec3::new(1.0, 0.0, 0.0)).unwrap();
            Station { uv, x, t, rate }
        };
        let (a, b) = (station(-0.01), station(0.01));
        let uv = tr.between(&a, &b, 0.1).unwrap().unwrap();
        // on v = u^2, not on v = u^2 + 5e-5
        assert!((uv.y - uv.x * uv.x).abs() <= 1.0e-9, "{uv:?}");
        assert!(uv.x.abs() <= 0.005, "{uv:?}");
    }

    /// A plane `z = 0` whose `u` runs 100 times faster than its `v`, cut by a plane at 45
    /// degrees along a line nearly along `u`, from a start 2e-6 off the crossing. The crossing's
    /// nearest point is about that far away. The least uv step, which is nearly equal in `u`
    /// and `v` here, lands about 1e-4 along the line instead, past the tolerance (#2907).
    #[test]
    fn an_end_off_the_crossing_goes_to_its_nearest_point_with_uneven_parameter_speeds() {
        let k = Kernel::new(&KernelOptions::default());
        let domain = Extent2d::from_bounds(-1.0, -50.0, 1.0, 50.0);
        let surf = Surface::from(Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(100.0, 1.0),
            &domain,
        ));
        // the cutter: y + z + 0.01 x = 0
        let cut = |x: f64, z: f64| Point3::new(x, -z - 0.01 * x, z);
        let along = Vec3::new(1.0, -0.01, 0.0).unitize().unwrap();
        let cutter = Surface::from(Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            along,
            along.cross(Vec3::new(0.01, 1.0, 1.0).unitize().unwrap()),
            Vec2::new(1.0, 1.0),
            &domain,
        ));
        let (start, end) = (cut(10.0, 2.0e-6), cut(20.0, 0.0));
        let c = surface_plane_curve(&k, &surf, &cutter, start, end, None, 4.0e-5, 0.1).unwrap();
        let first = c.curve_3d.evaluate_point(&k, 0.0).unwrap();
        // on the crossing, y = -0.01 x, z = 0, and as near the start as the geometry allows
        assert!(first.z.abs() <= 1.0e-11, "{first:?}");
        assert!((first.y + 0.01 * first.x).abs() <= 1.0e-11, "{first:?}");
        assert!(first.distance(start) <= 3.0e-6, "{}", first.distance(start));
    }

    /// #15767: a curve turning through more than a half turn between its ends. The unit
    /// cylinder about z over 0 to 270 degrees, cut by the plane z = 10 from the arc's start
    /// (1, 0, 10) to its end (0, -1, 10). The chord to the end, (-1, -1, 0), heads against the
    /// arc's start tangent (0, 1, 0), so the heading alone starts the trace out of the domain,
    /// through the 0-degree side. The curve on the surface is the 270-degree arc: every point
    /// lies at distance 1 from the axis on z = 10, and it passes (0, 1, 10) and (-1, 0, 10).
    /// The trace holds the curve to a tenth of `tol` (1e-7) of the exact one, so each sampled
    /// point is within that of the circle; the arc's extreme points are within it too.
    #[test]
    fn a_curve_turning_more_than_a_half_turn_starts_into_the_domain() {
        let k = Kernel::new(&KernelOptions::default());
        let mut cyl = crate::surface::cone::Cone::new_cylinder_bounded(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            1.0,
            0.0,
            270.0,
            20.0,
            false,
            false,
            false,
        );
        cyl.make_nurb(&k).unwrap();
        let surf = Surface::from(cyl);
        let domain = Extent2d::from_bounds(-50.0, -50.0, 50.0, 50.0);
        let cutter = Surface::from(Plane::new(
            Point3::new(0.0, 0.0, 10.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &domain,
        ));
        let (start, end) = (Point3::new(1.0, 0.0, 10.0), Point3::new(0.0, -1.0, 10.0));
        let tol = 1.0e-6;
        let c = surface_plane_curve(&k, &surf, &cutter, start, end, None, tol, 0.1).unwrap();
        let ivl = c.curve_3d.natural_interval();
        let (mut max_y, mut min_x) = (f64::MIN, f64::MAX);
        for i in 0..=400 {
            let p = c
                .curve_3d
                .evaluate_point(
                    &k,
                    ivl.min() + (ivl.max() - ivl.min()) * f64::from(i) / 400.0,
                )
                .unwrap();
            let radial = (p.x * p.x + p.y * p.y).sqrt();
            assert!((radial - 1.0).abs() <= 0.1 * tol, "{i}: {p:?}");
            assert!((p.z - 10.0).abs() <= 0.1 * tol, "{i}: {p:?}");
            max_y = max_y.max(p.y);
            min_x = min_x.min(p.x);
        }
        // the 401 samples of a 270-degree arc are 0.0118 rad apart: the nearest lies within
        // 1 - cos(0.0059) = 1.8e-5 of an extreme point's coordinate
        assert!(max_y >= 1.0 - 2.0e-5, "{max_y}");
        assert!(min_x <= -1.0 + 2.0e-5, "{min_x}");
    }

    /// A start a little inside an open side of the domain, within `tol` of it, is on that side:
    /// the arc of [`a_curve_turning_more_than_a_half_turn_starts_into_the_domain`] started at
    /// 1e-8 rad (1e-8 mm) past its 0-degree side, as a rail's end lands on the side of a
    /// round's section, within `tol` (1e-6) but far past the domain's own padding. The chord
    /// still heads out through that side; the trace takes the arc into the domain.
    #[test]
    fn a_start_within_tol_of_an_open_side_turning_back_starts_into_the_domain() {
        let k = Kernel::new(&KernelOptions::default());
        let mut cyl = crate::surface::cone::Cone::new_cylinder_bounded(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            1.0,
            0.0,
            270.0,
            20.0,
            false,
            false,
            false,
        );
        cyl.make_nurb(&k).unwrap();
        let surf = Surface::from(cyl);
        let domain = Extent2d::from_bounds(-50.0, -50.0, 50.0, 50.0);
        let cutter = Surface::from(Plane::new(
            Point3::new(0.0, 0.0, 10.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &domain,
        ));
        let inside = 1.0e-8_f64;
        let start = Point3::new(det::cos(inside), det::sin(inside), 10.0);
        let end = Point3::new(0.0, -1.0, 10.0);
        let tol = 1.0e-6;
        let c = surface_plane_curve(&k, &surf, &cutter, start, end, None, tol, 0.1).unwrap();
        let ivl = c.curve_3d.natural_interval();
        let mut max_y = f64::MIN;
        for i in 0..=400 {
            let p = c
                .curve_3d
                .evaluate_point(
                    &k,
                    ivl.min() + (ivl.max() - ivl.min()) * f64::from(i) / 400.0,
                )
                .unwrap();
            let radial = (p.x * p.x + p.y * p.y).sqrt();
            assert!((radial - 1.0).abs() <= 0.1 * tol, "{i}: {p:?}");
            max_y = max_y.max(p.y);
        }
        assert!(max_y >= 1.0 - 2.0e-5, "{max_y}");
    }

    /// A plane goes on past the face it was made for: an end on the plane `z = 0` but past its
    /// domain (made for a face 2 wide) is on it, by its distance to the plane. Upstream
    /// dropped the end onto the domain, whose edge
    /// lies 2 from it, and answered `false`, so `sm_SurfacePlaneCurve` was never made for a
    /// corner's side curve running past its side face's edge.
    #[test]
    fn an_end_past_a_planes_domain_is_on_the_plane() {
        let k = Kernel::new(&KernelOptions::default());
        let small = Extent2d::from_bounds(-1.0, -1.0, 1.0, 1.0);
        let large = Extent2d::from_bounds(-50.0, -50.0, 50.0, 50.0);
        let floor = Surface::from(Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &small,
        ));
        // the wall: x = 0
        let wall = Surface::from(Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec2::new(1.0, 1.0),
            &large,
        ));
        let ends = [Point3::new(0.0, 0.5, 0.0), Point3::new(0.0, 3.0, 0.0)];
        assert!(ends_on_both(&k, [&floor, &wall], ends, 4.0e-5).unwrap());
        // an end off the plane is still off it
        let off = [ends[0], Point3::new(0.0, 3.0, 1.0e-3)];
        assert!(!ends_on_both(&k, [&floor, &wall], off, 4.0e-5).unwrap());
    }

    /// The curve's uv on a plane whose domain does not hold (0, 0) (tangency-labs/solidcore#3441:
    /// a chamfer's plane over [40, 120] x [0, 42]). The plane `z = 0` is `P(u, v) = (u, v, 0)`
    /// over [40, 120] x [0, 40], cut by the wall `x = 60` from (60, 10, 0) to (60, 30, 0): the
    /// crossing is the line `u = 60` on it, so its uv there runs from (60, 10) to (60, 30), and
    /// every point of it is the curve's point on the plane.
    #[test]
    fn a_crossing_s_uv_on_a_plane_whose_domain_misses_the_origin_is_its_own() {
        let k = Kernel::new(&KernelOptions::default());
        let floor = Surface::from(Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(40.0, 0.0, 120.0, 40.0),
        ));
        let wall = Surface::from(Plane::new(
            Point3::new(60.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-50.0, -50.0, 50.0, 50.0),
        ));
        let (start, end) = (Point3::new(60.0, 10.0, 0.0), Point3::new(60.0, 30.0, 0.0));
        let tol = 1.0e-6;
        let c = surface_plane_curve(&k, &wall, &floor, start, end, None, tol, 0.1).unwrap();
        let ivl = c.uv_plane.natural_interval();
        for (t, want) in [(ivl.min(), (60.0, 10.0)), (ivl.max(), (60.0, 30.0))] {
            let uv = c.uv_plane.evaluate_point(&k, t).unwrap();
            assert!((uv.x - want.0).abs() <= 0.1 * tol, "{uv:?}");
            assert!((uv.y - want.1).abs() <= 0.1 * tol, "{uv:?}");
        }
        for i in 0..=10 {
            let t = ivl.min() + (ivl.max() - ivl.min()) * f64::from(i) / 10.0;
            let uv = c.uv_plane.evaluate_point(&k, t).unwrap();
            let on = floor.evaluate_point(&k, Point2::new(uv.x, uv.y)).unwrap();
            let p = c.curve_3d.evaluate_point(&k, t).unwrap();
            assert!(on.distance(p) <= 0.1 * tol, "{i}: {on:?} {p:?}");
        }
    }

    /// The same on a curved crossing and a plane with uneven scales: the unit cylinder about
    /// the line x = 100, y = 50 (0 to 270 degrees) cut by the plane z = 10 with
    /// `P(u, v) = (2 u, v / 2, 10)` over [40, 60] x [90, 110], which holds the crossing but not
    /// (0, 0). The curve from (101, 50, 10) to (100, 49, 10) has its uv on the plane at
    /// (50.5, 100) and (50, 98), and the plane at the curve's uv is the curve's point all along
    /// (both are the same stations' cubics, and the plane is affine).
    #[test]
    fn a_curved_crossing_s_uv_on_a_scaled_plane_away_from_the_origin_is_its_own() {
        let k = Kernel::new(&KernelOptions::default());
        let mut cyl = crate::surface::cone::Cone::new_cylinder_bounded(
            Point3::new(100.0, 50.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            1.0,
            0.0,
            270.0,
            20.0,
            false,
            false,
            false,
        );
        cyl.make_nurb(&k).unwrap();
        let surf = Surface::from(cyl);
        let cutter = Surface::from(Plane::new(
            Point3::new(0.0, 0.0, 10.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(2.0, 0.5),
            &Extent2d::from_bounds(40.0, 90.0, 60.0, 110.0),
        ));
        let (start, end) = (
            Point3::new(101.0, 50.0, 10.0),
            Point3::new(100.0, 49.0, 10.0),
        );
        let tol = 1.0e-6;
        let c = surface_plane_curve(&k, &surf, &cutter, start, end, None, tol, 0.1).unwrap();
        let ivl = c.uv_plane.natural_interval();
        for (t, want) in [(ivl.min(), (50.5, 100.0)), (ivl.max(), (50.0, 98.0))] {
            let uv = c.uv_plane.evaluate_point(&k, t).unwrap();
            assert!((uv.x - want.0).abs() <= 0.1 * tol, "{uv:?}");
            assert!((uv.y - want.1).abs() <= 0.1 * tol, "{uv:?}");
        }
        for i in 0..=40 {
            let t = ivl.min() + (ivl.max() - ivl.min()) * f64::from(i) / 40.0;
            let uv = c.uv_plane.evaluate_point(&k, t).unwrap();
            let on = cutter.evaluate_point(&k, Point2::new(uv.x, uv.y)).unwrap();
            let p = c.curve_3d.evaluate_point(&k, t).unwrap();
            assert!(on.distance(p) <= 0.1 * tol, "{i}: {on:?} {p:?}");
        }
    }

    /// An end off the plane: a typed blend failure that keeps the bare `Upstream`'s status
    /// (#13790).
    #[test]
    fn an_end_off_the_plane_is_a_typed_failure() {
        let k = Kernel::new(&KernelOptions::default());
        let domain = Extent2d::from_bounds(-50.0, -50.0, 50.0, 50.0);
        let plane = |o: Point3, u: Vec3, v: Vec3| {
            Surface::from(Plane::new(o, u, v, Vec2::new(1.0, 1.0), &domain))
        };
        let surf = plane(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        // the cutter: x = 0
        let cutter = plane(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        );
        let (start, end) = (Point3::new(5.0, 0.0, 0.0), Point3::new(0.0, 10.0, 0.0));
        let e = surface_plane_curve(&k, &surf, &cutter, start, end, None, 1.0e-6, 0.1).unwrap_err();
        assert!(matches!(
            e.blend_failure(),
            Some(BlendFailure::PlaneCurveEndOff { at_end: false, .. })
        ));
        assert_eq!(e.operation(), OP);
        assert_eq!(e.upstream_status(), Some(crate::error::SM_ERR));
    }

    /// When an accepted endpoint lands slightly past an open side of the surface's natural
    /// domain (within `tol`, as `onto_plane_nearest` produces at a shallow concave mitre
    /// between a planar chamfer and a curved chamfer), the march keeps that endpoint inside
    /// its allowed parameter range instead of reversing away from it or failing with
    /// `PlaneCurveLeavesDomain`.
    #[test]
    fn an_endpoint_slightly_past_an_open_boundary_traces_without_leaving_domain() {
        let k = Kernel::new(&KernelOptions::default());
        // Curved patch (u, v, 0.1 u^2) over [0, 1] x [0, 1] with out-of-bounds evaluation
        // enabled, matching a ProceduralBlend's certified net.
        let mut surf = graph(2, 1, [0.0, 1.0, 0.0, 1.0], &[(0.1, 2, 0)]);
        crate::surface::surface::p3::set_out_of_bounds_enabled(&mut surf, true);

        // Cutting plane x + 1e-5 y = 0: crosses the patch along u = -1e-5 v, starting on the
        // open boundary at (0, 0, 0) and ending slightly behind u_min = 0 at (-1e-5, 1, 1e-11),
        // well within tol = 4e-5 of the domain boundary (0, 1, 0).
        let domain = Extent2d::from_bounds(-10.0, -10.0, 10.0, 10.0);
        let pu = Vec3::new(-1.0e-5, 1.0, 0.0).unitize().unwrap();
        let pv = Vec3::new(0.0, 0.0, 1.0);
        let cutter = Surface::from(Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            pu,
            pv,
            Vec2::new(1.0, 1.0),
            &domain,
        ));
        let start = Point3::new(0.0, 0.0, 0.0);
        let end = Point3::new(-1.0e-5, 1.0, 1.0e-11);
        let tol = 4.0e-5;
        let c = surface_plane_curve(&k, &surf, &cutter, start, end, None, tol, 0.1).unwrap();
        let ivl = c.curve_3d.natural_interval();
        let p0 = c.curve_3d.evaluate_point(&k, ivl.min()).unwrap();
        let p1 = c.curve_3d.evaluate_point(&k, ivl.max()).unwrap();
        assert!(p0.distance(start) <= 1.0e-10, "{p0:?}");
        // `onto_plane_nearest` projects the boundary drop `(0, 1, 0)` orthogonally onto
        // `x + 1e-5 y = 0`, shifting `v` by `-1e-10 / (1 + 1e-10)` (which rounds slightly
        // above `1e-10` in f64 at `y = 1`).
        assert!(p1.distance(end) <= 1.0e-9, "{p1:?}");
        assert!((p1.x + 1.0e-5 * p1.y).abs() <= 1.0e-12, "{p1:?}");
        for i in 0..=20 {
            let t = ivl.min() + (ivl.max() - ivl.min()) * f64::from(i) / 20.0;
            let p = c.curve_3d.evaluate_point(&k, t).unwrap();
            assert!((p.x + 1.0e-5 * p.y).abs() <= 0.1 * tol, "{i}: {p:?}");
            assert!((p.z - 0.1 * p.x * p.x).abs() <= 0.1 * tol, "{i}: {p:?}");
        }
    }

    /// SolidCraft #2797: a rational ruled surface whose rail weights differ 25-fold (`w = 25` at
    /// `v = 0` vs `w = 1` at `v = 1`) has `dv/ds ≈ 25` at `v = 0`, so the march's first linear
    /// UV step (`h = 0.0625 * chord`) predicts `v ≈ 1.57 > 1.0`. Halving `h` keeps the trace
    /// inside `[0, 1]` and produces the exact crossing from `v = 0` to `v = 1`, both with
    /// clamped and out-of-bounds surface evaluation.
    #[test]
    fn a_steep_rational_parametrization_halves_its_step_instead_of_leaving_domain() {
        let k = Kernel::new(&KernelOptions::default());
        // Degree 2 in u, degree 1 in v over [0, 1] x [0, 1]:
        //   v = 0 (w0 = 25): (u, 0, u^2 - 0.25)  -> crosses z = 0 at u = 0.5, P = (0.5, 0, 0)
        //   v = 1 (w1 = 1):  (u, 1, u^2 - 0.36)  -> crosses z = 0 at u = 0.6, P = (0.6, 1, 0)
        let (w0, w1) = (25.0, 1.0);
        let z0 = [
            blossom(2, 2, 0, 0.0, 1.0),
            blossom(2, 2, 1, 0.0, 1.0),
            blossom(2, 2, 2, 0.0, 1.0),
        ];
        let net: Vec<Vec<CPoint>> = (0..=2)
            .map(|i| {
                let u = blossom(2, 1, i, 0.0, 1.0);
                let zu = z0[i as usize];
                vec![
                    CPoint::new(w0 * u, 0.0, w0 * (zu - 0.25), w0),
                    CPoint::new(w1 * u, w1, w1 * (zu - 0.36), w1),
                ]
            })
            .collect();
        let uk = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let vk = [0.0, 0.0, 1.0, 1.0];
        let floor = Surface::from(Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-10.0, -10.0, 10.0, 10.0),
        ));
        let start = Point3::new(0.5, 0.0, 0.0);
        let end = Point3::new(0.6, 1.0, 0.0);
        let tol = 1.0e-5;

        for out_of_bounds in [false, true] {
            let mut surf =
                Surface::from(BSplineSurface::from_data(2, 1, 2, 1, 5, 3, &net, &uk, &vk).unwrap());
            crate::surface::surface::p3::set_out_of_bounds_enabled(&mut surf, out_of_bounds);
            let c = surface_plane_curve(&k, &surf, &floor, start, end, None, tol, 0.1).unwrap();
            let ivl = c.curve_3d.natural_interval();
            assert!(
                c.curve_3d
                    .evaluate_point(&k, ivl.min())
                    .unwrap()
                    .distance(start)
                    <= 1.0e-10,
                "out_of_bounds={out_of_bounds}"
            );
            assert!(
                c.curve_3d
                    .evaluate_point(&k, ivl.max())
                    .unwrap()
                    .distance(end)
                    <= 1.0e-10,
                "out_of_bounds={out_of_bounds}"
            );
            for i in 0..=40 {
                let t = ivl.min() + (ivl.max() - ivl.min()) * f64::from(i) / 40.0;
                let p = c.curve_3d.evaluate_point(&k, t).unwrap();
                let uv = c.uv_surface.evaluate_point(&k, t).unwrap();
                assert!(
                    p.z.abs() <= 0.1 * tol,
                    "out_of_bounds={out_of_bounds} {i}: {p:?}"
                );
                assert!(
                    (-1.0e-9..=1.0 + 1.0e-9).contains(&uv.x)
                        && (-1.0e-9..=1.0 + 1.0e-9).contains(&uv.y),
                    "out_of_bounds={out_of_bounds} {i}: uv={uv:?}"
                );
                let on = surf.evaluate_point(&k, Point2::new(uv.x, uv.y)).unwrap();
                assert!(
                    on.distance(p) <= 0.1 * tol,
                    "out_of_bounds={out_of_bounds} {i}: on={on:?} p={p:?}"
                );
            }
        }
    }

    /// Halving `h` on an out-of-domain predictor step must still report
    /// `BlendFailure::PlaneCurveLeavesDomain` (not `PlaneCurveStepVanished`) when the crossing
    /// genuinely exits an open boundary before reaching the end.
    #[test]
    fn a_crossing_that_leaves_an_open_boundary_still_reports_leaving_domain() {
        let k = Kernel::new(&KernelOptions::default());
        // (u, v, v - 0.5) over [0, 1] x [0, 1], cut by z = 0 along v = 0.5.
        // Starting at (0.5, 0.5, 0) with heading (-1, 0, 0) marches straight through u = 0,
        // away from end = (0.9, 0.5, 0).
        let surf = graph(1, 1, [0.0, 1.0, 0.0, 1.0], &[(1.0, 0, 1), (-0.5, 0, 0)]);
        let floor = Surface::from(Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-10.0, -10.0, 10.0, 10.0),
        ));
        let err = surface_plane_curve(
            &k,
            &surf,
            &floor,
            Point3::new(0.5, 0.5, 0.0),
            Point3::new(0.9, 0.5, 0.0),
            Some(Vec3::new(-1.0, 0.0, 0.0)),
            1.0e-5,
            0.1,
        )
        .unwrap_err();
        assert!(
            matches!(
                err.blend_failure(),
                Some(BlendFailure::PlaneCurveLeavesDomain { u, .. }) if *u < 0.0
            ),
            "{err:?}"
        );
    }

    /// A curve that is traced can be stopped (tangency-labs/solidcraft#46597): on the parabola of
    /// [`a_crossing_whose_last_step_turns_past_a_right_angle_ends_on_its_way`] a cancelled kernel
    /// gives no curve, and one that is not cancelled does.
    #[test]
    fn a_traced_crossing_stops_when_it_is_cancelled() {
        let surf = graph(
            2,
            1,
            [-0.4, 0.4, -0.5, 16.0],
            &[(1.0, 0, 1), (-100.0, 2, 0)],
        );
        let floor = Surface::from(Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-50.0, -50.0, 50.0, 50.0),
        ));
        let on = |u: f64| Point3::new(u, 100.0 * u * u, 0.0);
        let traced = |k: &Kernel| {
            surface_plane_curve(k, &surf, &floor, on(-0.3), on(0.02), None, 1.0e-4, 1.2).map(|_| ())
        };
        let mut k = Kernel::new(&KernelOptions::default());
        traced(&k).unwrap();
        let token = crate::kernel::CancelToken::new();
        token.cancel();
        k.set_cancel_token(token);
        assert!(matches!(traced(&k), Err(SolidError::Cancelled { .. })));
    }
}
