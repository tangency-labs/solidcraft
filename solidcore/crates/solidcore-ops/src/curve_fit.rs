//! Curves fitted to points: through points (edit points), closed, rebuilt to a degree and span
//! count or to a degree and a tolerance, and a body's edge as a free curve. The curve is the
//! record's ([`Curve`]); the knots, the fits, the edge's trimmed curve and the bound are the
//! kernel's ([`interp`]: global interpolation, The NURBS Book's §9.2.1; [`periodic_uniform`];
//! [`approx_knots`]: least squares at given parameters, §9.4.1;
//! [`refit_within_on_unit`]: least squares with the fewest spans a halving search finds within a
//! tolerance;
//! [`create_trimmed_nurbs_curve`]; [`certified_distance`] and [`interpolation_bound`]). Ops
//! checks the inputs and converts; every fit comes with the kernel's certified bound of how far
//! it is from what it fits. A fit made elsewhere, as cubic pieces through its points, gets the
//! same bounds ([`fit_spline_bounds`]).

use solidcore::curve::from_parameters::{from_parameters, record_of as kernel_record, EdgeCurve};
use solidcore::error::nurbs::NurbsFailure;
use solidcore::geom::tol::{context_zone_tol_3d, SmallTopoType};
use solidcore::kernel::Kernel;
use solidcore::nurbs::crv_deviation::{
    certified_distance, interpolation_bound, onto_unit_interval,
};
use solidcore::nurbs::crv_fit::end_directions::{interp_end_directions, square_to_plane};
use solidcore::nurbs::crv_fit::p1::{approx_knots, param_values, DerivEnd, ParamMethod};
use solidcore::nurbs::crv_fit::p2::interp;
use solidcore::nurbs::crv_fit::p3::{approx_closed_conditions, interp_high_derivs};
use solidcore::nurbs::crv_fit::within::{
    closed_curvature_continuous, own_end_directions, refit_to_count, refit_within_on_unit,
    WithinFit,
};
use solidcore::nurbs::geom::Interval;
use solidcore::nurbs::knots::{clamped_uniform, periodic_uniform, KnotVector, Side, MAX_DEGREE};
use solidcore::topology::edge::create_trimmed_nurbs_curve;
use solidcore::{SolidError, Vec3};
use solidcore_record::brep::{check_curve, Budget, Curve, Invalid, Natural, MAX_SPLINE_DEGREE};

use crate::body::Body;
use crate::curve_knots::{nurb_of, record_of};
use crate::order::{self, Order};
use crate::session::{read_body, run, Answer};
use crate::sweep::{coord_ok, CURVE_MAX_POINTS};
use crate::{Error, Result};

/// Test a centre-relative point against a circle's radius and plane within `tol`.
/// `axes` is an orthonormal frame with the circle's normal last.
#[must_use]
pub fn point_on_circle(q: [f64; 3], axes: [[f64; 3]; 3], radius: f64, tol: f64) -> bool {
    solidcore::eval::sphere::point_on_circle(q, axes, radius, tol)
}

/// Refine a circle fitted on one knot span with a wider fit certified over the trimmed arc.
#[must_use]
pub fn refine_circle(
    knots: &[f64],
    homogeneous: &[[f64; 4]],
    single: [f64; 2],
    trim: [f64; 2],
    fit: Option<([f64; 3], f64, [f64; 3])>,
) -> Option<([f64; 3], f64, [f64; 3])> {
    solidcore::eval::sphere::refine_circle(knots, homogeneous, single, trim, fit)
}

/// The clamped B-spline of `degree` through `points` in order, on `[0, 1]`, each point at its
/// share of the polygon's length (chord-length parameters) and the knots their averages (The
/// NURBS Book, eq. 9.8), and the kernel's certified bound of how far the curve misses a point
/// at its parameter ([`interpolation_bound`]): interpolation in floating point is not exact.
///
/// # Errors
/// [`Error::Argument`] for fewer than two points, more than [`CURVE_MAX_POINTS`] (or than a
/// record holds), a coordinate that is not finite or past the coordinate bound, a point
/// repeating the one before it (a chord of no length), or a degree of 0, not below the number
/// of points, or past the kernel's most; the kernel's status otherwise (points so close the fit
/// is singular).
pub fn ep_curve(points: &[[f64; 3]], degree: usize) -> Result<(Curve, f64)> {
    if points.len() < 2 || points.len() > CURVE_MAX_POINTS || !points.iter().all(|p| coord_ok(p)) {
        return Err(Error::Argument);
    }
    if points.windows(2).any(|w| w.first() == w.get(1)) {
        return Err(Error::Argument);
    }
    if degree == 0 || degree >= points.len() || degree > MAX_DEGREE {
        return Err(Error::Argument);
    }
    let data: Vec<Vec3> = points.iter().map(|&[x, y, z]| Vec3::new(x, y, z)).collect();
    run("curve_fit::ep_curve", |_| {
        let params = param_values(&data, ParamMethod::ChordLength)?;
        let fit = interp(&data, degree, ParamMethod::ChordLength)?;
        let bound = interpolation_bound(&fit, &params, &data)?;
        Ok(record_of(&fit).map(|c| (c, bound)))
    })?
}

/// As [`ep_curve`], the points taken at evenly spaced parameters instead of by their chord
/// lengths: for points sampled evenly along a smooth parameter of their own (a curve's image
/// under a smooth map), which a fit on that spacing follows with far fewer points where the
/// image turns sharply.
///
/// # Errors
/// As [`ep_curve`].
pub fn ep_curve_uniform(points: &[[f64; 3]], degree: usize) -> Result<(Curve, f64)> {
    if points.len() < 2 || points.len() > CURVE_MAX_POINTS || !points.iter().all(|p| coord_ok(p)) {
        return Err(Error::Argument);
    }
    if points.windows(2).any(|w| w.first() == w.get(1)) {
        return Err(Error::Argument);
    }
    if degree == 0 || degree >= points.len() || degree > MAX_DEGREE {
        return Err(Error::Argument);
    }
    let data: Vec<Vec3> = points.iter().map(|&[x, y, z]| Vec3::new(x, y, z)).collect();
    run("curve_fit::ep_curve_uniform", |_| {
        let params = param_values(&data, ParamMethod::Uniform)?;
        let fit = interp(&data, degree, ParamMethod::Uniform)?;
        let bound = interpolation_bound(&fit, &params, &data)?;
        Ok(record_of(&fit).map(|c| (c, bound)))
    })?
}

/// As [`ep_curve`], with the tangent at the start along `start` and at the end along `end`
/// where they are given (the kernel's [`interp_end_directions`]: each direction taken as the end
/// derivative, scaled to the points' polygon length): a half section whose end at a mirror
/// plane runs square to it joins its mirror smoothly. With neither given it is [`ep_curve`].
///
/// # Errors
/// As [`ep_curve`]; [`Error::Argument`] also for a direction with a coordinate that is not
/// finite or of no length, or one given on a curve of degree below 2.
pub fn ep_curve_with_ends(
    points: &[[f64; 3]],
    degree: usize,
    start: Option<[f64; 3]>,
    end: Option<[f64; 3]>,
) -> Result<(Curve, f64)> {
    if start.is_none() && end.is_none() {
        return ep_curve(points, degree);
    }
    if points.len() < 2 || points.len() > CURVE_MAX_POINTS || !points.iter().all(|p| coord_ok(p)) {
        return Err(Error::Argument);
    }
    if points.windows(2).any(|w| w.first() == w.get(1)) {
        return Err(Error::Argument);
    }
    if !(2..=MAX_DEGREE).contains(&degree) {
        return Err(Error::Argument);
    }
    let direction = |d: Option<[f64; 3]>| -> Result<Option<Vec3>> {
        match d {
            Some([x, y, z]) if [x, y, z].iter().all(|c| c.is_finite()) => {
                Ok(Some(Vec3::new(x, y, z)))
            }
            Some(_) => Err(Error::Argument),
            None => Ok(None),
        }
    };
    let (start, end) = (direction(start)?, direction(end)?);
    let data: Vec<Vec3> = points.iter().map(|&[x, y, z]| Vec3::new(x, y, z)).collect();
    run("curve_fit::ep_curve_with_ends", |_| {
        let params = param_values(&data, ParamMethod::ChordLength)?;
        let fit = match interp_end_directions(&data, degree, start, end, ParamMethod::ChordLength) {
            Ok(fit) => fit,
            Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
            Err(e) => return Err(e),
        };
        let bound = interpolation_bound(&fit, &params, &data)?;
        Ok(record_of(&fit).map(|c| (c, bound)))
    })?
}

/// As [`ep_curve_with_ends`], taking each given vector as the exact end first derivative with
/// respect to the chord-length parameter on `[0, 1]` — both its direction and its length are
/// preserved ([`interp_high_derivs`]). With neither given it is [`ep_curve`].
///
/// # Errors
/// As [`ep_curve`]; [`Error::Argument`] also for a derivative with a non-finite coordinate,
/// a degree below 2 when a derivative is given, a degree above `(points.len() - 1)` plus the
/// number of given end derivatives, or a resulting control polygon past the record's bounds.
pub fn ep_curve_with_end_derivatives(
    points: &[[f64; 3]],
    degree: usize,
    start: Option<[f64; 3]>,
    end: Option<[f64; 3]>,
) -> Result<(Curve, f64)> {
    if start.is_none() && end.is_none() {
        return ep_curve(points, degree);
    }
    if points.len() < 2 || points.len() > CURVE_MAX_POINTS || !points.iter().all(|p| coord_ok(p)) {
        return Err(Error::Argument);
    }
    if points.windows(2).any(|w| w.first() == w.get(1)) {
        return Err(Error::Argument);
    }
    let given = usize::from(start.is_some()) + usize::from(end.is_some());
    if !(2..=MAX_DEGREE).contains(&degree) || degree > (points.len() - 1) + given {
        return Err(Error::Argument);
    }
    let deriv_vec = |d: Option<[f64; 3]>| -> Result<Vec<Vec3>> {
        match d {
            Some([x, y, z]) if [x, y, z].iter().all(|c| c.is_finite()) => {
                Ok(vec![Vec3::new(x, y, z)])
            }
            Some(_) => Err(Error::Argument),
            None => Ok(Vec::new()),
        }
    };
    let (ds, de) = (deriv_vec(start)?, deriv_vec(end)?);
    let data: Vec<Vec3> = points.iter().map(|&[x, y, z]| Vec3::new(x, y, z)).collect();
    run("curve_fit::ep_curve_with_end_derivatives", |_| {
        let params = param_values(&data, ParamMethod::ChordLength)?;
        let fit = match interp_high_derivs(&data, degree, &ds, &de, ParamMethod::ChordLength) {
            Ok(fit) => fit,
            Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
            Err(e) if matches!(e.nurbs_failure(), Some(NurbsFailure::Input)) => {
                return Ok(Err(Error::Argument));
            }
            Err(e) => return Err(e),
        };
        let bound = interpolation_bound(&fit, &params, &data)?;
        Ok(record_of(&fit).map(|c| (c, bound)))
    })?
}

/// The clamped closed B-spline of `degree` through `points` in cyclic order (closing from the
/// last point back to the first), on `[0, 1]` with chord-length parameters, joining smoothly
/// with continuity `degree - 1` across the seam ([`approx_closed_conditions`] for `degree >= 2`,
/// [`interp`] for `degree == 1`), and the kernel's certified bound of how far the curve misses a
/// point at its parameter ([`interpolation_bound`]).
///
/// Unlike [`closed_cv_curve`], which builds an unclamped periodic control-polygon spline, this
/// returns a clamped closed spline on `[0, 1]` so clamped-only operations such as [`rebuild`]
/// and [`refit_within_on_unit`] accept it directly.
///
/// # Errors
/// [`Error::Argument`] for fewer than three points, more than `CURVE_MAX_POINTS - 1` points
/// (or a fitted polygon past the record's cap), a coordinate that is not finite or past the
/// coordinate bound, any equal adjacent pair (including last back to first), or a degree of 0,
/// above `points.len()`, or past the kernel's most; the kernel's status otherwise.
pub fn closed_ep_curve(points: &[[f64; 3]], degree: usize) -> Result<(Curve, f64)> {
    if points.len() < 3 || points.len() >= CURVE_MAX_POINTS || !points.iter().all(|p| coord_ok(p)) {
        return Err(Error::Argument);
    }
    if points.windows(2).any(|w| w.first() == w.get(1)) || points.first() == points.last() {
        return Err(Error::Argument);
    }
    if degree == 0 || degree > points.len() || degree > MAX_DEGREE {
        return Err(Error::Argument);
    }
    let mut data: Vec<Vec3> = points.iter().map(|&[x, y, z]| Vec3::new(x, y, z)).collect();
    if let Some(&first) = data.first() {
        data.push(first);
    }
    run("curve_fit::closed_ep_curve", |_| {
        let params = param_values(&data, ParamMethod::ChordLength)?;
        let fit_res = if degree == 1 {
            interp(&data, 1, ParamMethod::ChordLength)
        } else {
            approx_closed_conditions(&data, degree, None, degree - 1, ParamMethod::ChordLength)
        };
        let fit = match fit_res {
            Ok(fit) => fit,
            Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
            Err(e) if matches!(e.nurbs_failure(), Some(NurbsFailure::Input)) => {
                return Ok(Err(Error::Argument));
            }
            Err(e) => return Err(e),
        };
        let bound = interpolation_bound(&fit, &params, &data)?;
        Ok(record_of(&fit).map(|c| (c, bound)))
    })?
}

/// What an end of a curve through edit points is held to ([`ep_curve_with_end_conditions`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum EndCondition {
    /// Free: the interpolation's own end.
    Free,
    /// Square to the plane of this normal. Asked, the normal is in either sense and of any
    /// length; answered, it is the unit tangent there, in the sense the curve runs.
    SquareTo([f64; 3]),
}

/// A curve through edit points, the kernel's bound of how far it misses them, and the condition
/// each end got ([`ep_curve_with_end_conditions`]).
#[derive(Clone, Debug, PartialEq)]
pub struct EpCurve {
    /// The curve.
    pub curve: Curve,
    /// How far, at most, the curve misses a point at its parameter.
    pub bound: f64,
    /// The condition the start got.
    pub start: EndCondition,
    /// The condition the end got.
    pub end: EndCondition,
}

/// As [`ep_curve_with_ends`], with each end asked a condition instead of given a direction;
/// the fit decides which it can hold and says what each end got. An end square to a plane
/// leaves or reaches its point along the plane's normal, in the sense the points take from
/// that end (the kernel's [`square_to_plane`]: the side they first leave the plane through the
/// end to, more than the model's zone tolerance off it). An end square to a plane that every
/// point lies in, within that tolerance, is left free and answered [`EndCondition::Free`]: the
/// curve could not leave the plane square to it without hooking out of it and back. With both
/// ends free it is [`ep_curve`].
///
/// # Errors
/// As [`ep_curve_with_ends`]; [`Error::Argument`] also for a normal with a coordinate that is
/// not finite or past the coordinate bound, or of no length.
pub fn ep_curve_with_end_conditions(
    points: &[[f64; 3]],
    degree: usize,
    start: EndCondition,
    end: EndCondition,
) -> Result<EpCurve> {
    if points.len() < 2 || points.len() > CURVE_MAX_POINTS || !points.iter().all(|p| coord_ok(p)) {
        return Err(Error::Argument);
    }
    let normal_ok = |c: EndCondition| match c {
        EndCondition::Free => true,
        EndCondition::SquareTo(n) => coord_ok(&n),
    };
    if !normal_ok(start) || !normal_ok(end) {
        return Err(Error::Argument);
    }
    let data: Vec<Vec3> = points.iter().map(|&[x, y, z]| Vec3::new(x, y, z)).collect();
    let (start, end) = run("curve_fit::ep_curve_with_end_conditions", |k| {
        let tol = context_zone_tol_3d(k, None, SmallTopoType::NormalSize);
        let held = |c: EndCondition, at: DerivEnd| match c {
            EndCondition::Free => Ok(None),
            EndCondition::SquareTo([x, y, z]) => {
                square_to_plane(&data, Vec3::new(x, y, z), at, tol)
            }
        };
        match (held(start, DerivEnd::Start), held(end, DerivEnd::End)) {
            (Ok(s), Ok(e)) => Ok(Ok((s, e))),
            (Err(SolidError::InvalidInput { .. }), _)
            | (_, Err(SolidError::InvalidInput { .. })) => Ok(Err(Error::Argument)),
            (Err(e), _) | (_, Err(e)) => Err(e),
        }
    })??;
    let array = |d: Option<Vec3>| d.map(|v| [v.x, v.y, v.z]);
    let (start, end) = (array(start), array(end));
    let (curve, bound) = ep_curve_with_ends(points, degree, start, end)?;
    let got = |d: Option<[f64; 3]>| d.map_or(EndCondition::Free, EndCondition::SquareTo);
    Ok(EpCurve {
        curve,
        bound,
        start: got(start),
        end: got(end),
    })
}

/// The closed B-spline of `degree` (below the number of points) with `points`
/// as its control polygon, closing from the last back to the first, on `[0, 1]`: periodic,
/// so it joins itself smoothly (continuity `degree - 1`) and passes through none of its
/// points. The record holds it as a spline whose polygon repeats its first `degree` points
/// after its last, on the kernel's unclamped uniform knots ([`periodic_uniform`]);
/// [`crate::curve::move_cv`] moves a repeated point with its copy.
///
/// # Errors
/// [`Error::Argument`] for fewer than three points, more than [`CURVE_MAX_POINTS`] (or than a
/// record holds), a coordinate that is not finite or past the coordinate bound, or a degree
/// of 0, not below the number of points, or past the kernel's most.
pub fn closed_cv_curve(points: &[[f64; 3]], degree: usize) -> Result<Curve> {
    if points.len() < 3 || points.len() > CURVE_MAX_POINTS || !points.iter().all(|p| coord_ok(p)) {
        return Err(Error::Argument);
    }
    if degree == 0 || degree >= points.len() || degree > MAX_DEGREE {
        return Err(Error::Argument);
    }
    let knots = periodic_uniform(points.len(), degree).map_err(|_| Error::Argument)?;
    let mut wrapped = points.to_vec();
    wrapped.extend_from_slice(points.get(..degree).ok_or(Error::Argument)?);
    let curve = Curve::Spline {
        knots,
        points: wrapped,
    };
    check_curve(&curve, &mut Budget::input()).map_err(|_| Error::Argument)?;
    Ok(curve)
}

/// `curve` refitted as a clamped spline of `degree` with `spans` uniform spans on `[0, 1]`,
/// and the kernel's certified bound of how far it is from `curve` at every parameter
/// ([`certified_distance`]): `curve` is sampled at even steps of its parameter (mapped onto
/// `[0, 1]`), four per control point, and the samples fitted by least squares at those
/// parameters through its two ends ([`approx_knots`]).
///
/// # Errors
/// [`Error::Argument`] for a curve that is not a valid clamped spline (a rational spline,
/// whose bound the kernel does not certify yet, and a closed periodic one are refused), a
/// degree of 0 or past the record's most ([`MAX_SPLINE_DEGREE`]), no spans, fewer than three
/// control points (`spans + degree`) or more than a record holds; the kernel's status
/// otherwise.
pub fn rebuild(curve: &Curve, degree: usize, spans: usize) -> Result<(Curve, f64)> {
    let nurb = nurb_of(curve)?;
    if !matches!(curve, Curve::Spline { .. })
        || degree == 0
        || degree > MAX_SPLINE_DEGREE
        || spans == 0
    {
        return Err(Error::Argument);
    }
    let count = spans.checked_add(degree).ok_or(Error::Argument)?;
    if !(3..=4096).contains(&count) {
        return Err(Error::Argument);
    }
    let samples = count
        .checked_mul(4)
        .and_then(|s| s.checked_add(1))
        .ok_or(Error::Argument)?;
    // even steps on [0, 1]: the distinct knots of a polyline of that many points
    let steps = clamped_uniform(samples, 1).map_err(|_| Error::Argument)?;
    let params = steps.get(1..=samples).ok_or(Error::Argument)?.to_vec();
    let knots = clamped_uniform(count, degree).map_err(|_| Error::Argument)?;
    run("curve_fit::rebuild", |_| {
        let mut unit = nurb.clone();
        unit.reparam_to_interval(Interval { ul: 0.0, ur: 1.0 })?;
        let data = params
            .iter()
            .map(|&t| unit.eval(t, Side::Left))
            .collect::<solidcore::Result<Vec<Vec3>>>()?;
        let fit = approx_knots(
            &data,
            &params,
            &KnotVector::from_slice(&knots)?,
            count - 1,
            degree,
        )?;
        let bound = certified_distance(&unit, &fit)?;
        Ok(record_of(&fit).map(|c| (c, bound)))
    })?
}

/// How far apart the spline curves `a` and `b` are at the same parameter, at most, over their
/// common domain: the kernel's certified bound ([`certified_distance`]), every rounding
/// counted, so no point `a(t)` is farther than it from `b(t)`. For a caller that fits a curve
/// of its own and must know it lies within a tolerance of what it fits (laid on the fit's
/// parameters). It is the bound [`rebuild`] and [`rebuild_within`] already report; asking it
/// adds no proof to them.
///
/// # Errors
/// [`Error::Argument`] for a curve that is not a valid spline; the kernel's status otherwise
/// (curves on different domains, a rational spline it does not certify yet).
pub fn curve_distance(a: &Curve, b: &Curve) -> Result<f64> {
    let (na, nb) = (nurb_of(a)?, nurb_of(b)?);
    run("curve_fit::curve_distance", |_| {
        Ok(Ok(certified_distance(&na, &nb)?))
    })?
}

/// `curve` refitted as a clamped spline of `degree` on `[0, 1]` within `tolerance` of it at
/// every parameter (mapped onto `[0, 1]`), through its two ends, the start leaving along
/// `start` and the end reached along `end` where they are given, and the kernel's certified
/// bound of how far it is from `curve` ([`refit_within_on_unit`]: least squares on simple knots,
/// the span with the largest bound halved until every span is within the tolerance, at most 4096
/// control points, as many as [`rebuild`] takes).
///
/// The fit is made on the curve's own domain, so the bound is against the curve as it is
/// given, every span of it; the rebuilt curve is then mapped onto `[0, 1]`. An end that is
/// given a direction leaves along it to within the kernel's numeric zero for angles
/// (`EFF_ZERO_RAD`, a ten-thousandth of a degree): two curves rebuilt with one direction at
/// a point they share meet there within twice that.
///
/// # Errors
/// [`Error::Argument`] for a curve that is not a valid clamped spline (a rational spline and a
/// closed periodic one are refused, as by [`rebuild`]), a degree of 0 or past the record's most
/// ([`MAX_SPLINE_DEGREE`]), a direction given on a degree below 2, a direction with a
/// coordinate that is not finite, of no length, or against the curve's own tangent at that
/// end, or a tolerance not finite or not positive; [`Error::PastTolerance`] with the bound
/// reached when 4096 control points (or the floating-point room of the parameter) do not
/// reach the tolerance, or the tolerance is below what the rounding of the curve's own
/// coordinates allows any bound to be; [`Error::Unsupported`] when they reach it but an end
/// does not leave along its direction (a direction square to the curve's own there, or an end
/// leg only a few roundings of its coordinates long, as on a small curve far from the
/// origin), or when the rebuilt curve has knots that `[0, 1]` cannot keep apart; the
/// kernel's status otherwise.
pub fn rebuild_within(
    curve: &Curve,
    degree: usize,
    tolerance: f64,
    start: Option<[f64; 3]>,
    end: Option<[f64; 3]>,
) -> Result<(Curve, f64)> {
    let nurb = nurb_of(curve)?;
    if !matches!(curve, Curve::Spline { .. })
        || degree == 0
        || degree > MAX_SPLINE_DEGREE
        || !tolerance.is_finite()
        || tolerance <= 0.0
    {
        return Err(Error::Argument);
    }
    if (start.is_some() || end.is_some()) && degree < 2 {
        return Err(Error::Argument);
    }
    let direction = |d: Option<[f64; 3]>| -> Result<Option<Vec3>> {
        match d {
            Some([x, y, z]) if [x, y, z].iter().all(|c| c.is_finite()) => {
                Ok(Some(Vec3::new(x, y, z)))
            }
            Some(_) => Err(Error::Argument),
            None => Ok(None),
        }
    };
    let (start, end) = (direction(start)?, direction(end)?);
    run("curve_fit::rebuild_within", |_| {
        // The fit is made on the curve's own domain, so its bound is against the curve as it
        // was given: mapped onto [0, 1] first, two knots the mapping rounds together would
        // lose the span between them, and the bound would be against another curve.
        rebuilt(
            refit_within_on_unit(&nurb, degree, tolerance, start, end, 4096),
            Some(tolerance),
            "an end the fit cannot bring to leave along its direction",
        )
    })?
}

/// A refit search's answer as [`rebuild_within`] and [`rebuild_spline`] give it: refused with
/// its bound when past `tolerance`, refused (`unheld`) when within it but an end does not leave
/// along its direction (the search stopped at its limit before the end's reach was positive,
/// or the end's leg is too short against the rounding of its coordinates to lie along the
/// direction), else the fit mapped onto `[0, 1]` as every curve of this module, refused when
/// two of its knots round together there (a span of it lost), with the bound of the mapped
/// curve, the rounding of its knots included ([`onto_unit_interval`]), which is held to the
/// tolerance too.
fn rebuilt(
    searched: solidcore::Result<WithinFit>,
    tolerance: Option<f64>,
    unheld: &'static str,
) -> solidcore::Result<Result<(Curve, f64)>> {
    let fit = match searched {
        Ok(fit) => fit,
        Err(SolidError::InvalidInput { .. }) => return Ok(Err(Error::Argument)),
        Err(e) => return Err(e),
    };
    let past = |bound: f64| tolerance.is_some_and(|t| bound > t);
    if past(fit.bound) {
        return Ok(Err(Error::PastTolerance { bound: fit.bound }));
    }
    if !fit.ends_held() {
        return Ok(Err(Error::Unsupported(unheld)));
    }
    let Some((unit, bound)) = onto_unit_interval(&fit.curve, fit.bound)? else {
        return Ok(Err(Error::Unsupported(
            "a rebuilt curve whose knots cannot be kept apart on [0, 1]",
        )));
    };
    if past(bound) {
        return Ok(Err(Error::PastTolerance { bound }));
    }
    Ok(record_of(&unit).map(|c| (c, bound)))
}

/// `curve` (a clamped spline) rebuilt as a clamped spline of `degree` on `[0, 1]` with the
/// fewest control points the halving search needs to keep it within `tolerance` of `curve` at
/// every parameter, at most `most`;
/// or, with no tolerance, with `most` control points; and the kernel's certified bound of how
/// far it is from `curve`. The kernel's halving search makes both ([`refit_within_on_unit`],
/// [`refit_to_count`]): least squares on simple knots through `curve`'s two ends, the span with
/// the largest bound halved, so a smaller count's knots are the first a larger one takes. From
/// degree 2 each end leaves (or is reached) along `curve`'s own tangent there, where it has
/// one: a rebuilt curve joined tangent to another stays tangent, and a closed curve (its ends
/// one point, its end tangents one direction) closes tangent. As [`rebuild_within`], the fit is
/// made on `curve`'s own domain and then mapped onto `[0, 1]`.
///
/// # Errors
/// [`Error::Argument`] for a curve that is not a valid clamped spline, a degree of 0 or past
/// the record's most ([`MAX_SPLINE_DEGREE`]), a tolerance not finite or not positive, or `most`
/// below the first fit's control points or past 4096; [`Error::Unsupported`] for a rational
/// spline (its refit has no certified bound yet), a closed curve curvature-continuous at its
/// seam (the rebuild holds the seam's tangent, not its curvature: refused rather than
/// lowered), an end the fit cannot bring to leave along its tangent, a count the search
/// cannot reach, or knots that `[0, 1]` cannot keep apart; [`Error::PastTolerance`] with the
/// bound the search reaches with `most` control points when that is past the tolerance (the
/// search's ladder of knots, not every placement of `most` points); the kernel's status
/// otherwise.
pub fn rebuild_spline(
    curve: &Curve,
    degree: usize,
    tolerance: Option<f64>,
    most: usize,
) -> Result<(Curve, f64)> {
    if matches!(curve, Curve::RationalSpline { .. }) {
        return Err(Error::Unsupported(
            "a rational spline, whose refit has no certified bound yet",
        ));
    }
    let nurb = nurb_of(curve)?;
    if !matches!(curve, Curve::Spline { .. })
        || degree == 0
        || degree > MAX_SPLINE_DEGREE
        || most > 4096
        || tolerance.is_some_and(|t| !t.is_finite() || t <= 0.0)
    {
        return Err(Error::Argument);
    }
    run("curve_fit::rebuild_spline", |_| {
        let (Some(&lo), Some(&hi)) = (nurb.knots().first(), nurb.knots().last()) else {
            return Ok(Err(Error::Argument));
        };
        // Each end's position and first two derivatives, for the seam test (the kernel
        // evaluates no derivative past its MAX_DERIVATIVE, 4, so not up to a degree past it).
        let order = nurb.degree().min(2);
        let (at_lo, at_hi) = (
            nurb.derivs(lo, Side::Right, order)?,
            nurb.derivs(hi, Side::Left, order)?,
        );
        if closed_curvature_continuous(&at_lo, &at_hi) {
            return Ok(Err(Error::Unsupported(
                "a closed curve curvature-continuous at its seam; the rebuild would keep it only tangent-continuous there",
            )));
        }
        // The curve's own direction at each end, from degree 2: the limiting direction where
        // control points repeat at the end (`own_end_directions`).
        let (start, end) = if degree < 2 {
            (None, None)
        } else {
            own_end_directions(&nurb)
        };
        let searched = match tolerance {
            Some(t) => refit_within_on_unit(&nurb, degree, t, start, end, most),
            None => refit_to_count(&nurb, degree, most, start, end),
        };
        // a count the search stops short of (its spans have no floating-point room for more
        // samples) is refused, not given as fewer points
        if tolerance.is_none()
            && searched
                .as_ref()
                .is_ok_and(|fit| fit.curve.cpts().len() != most)
        {
            return Ok(Err(Error::Unsupported(
                "a count of control points the search cannot reach: its spans have no floating-point room for more",
            )));
        }
        rebuilt(
            searched,
            tolerance,
            "an end the fit cannot bring to leave along the curve's own tangent",
        )
    })?
}

pub use solidcore_record::curve_query::FitSplineBounds;

impl Answer for FitSplineBounds {}

/// The kernel's bounds for a cubic spline fitted elsewhere through points (a sketch's fit
/// point spline): `pieces` are its spans in order, each as four Bezier control points, the last
/// point of one the first of the next, so its fit points are the pieces' ends. `near` lists
/// points that stand for a fit point without being it (points merged into it), each with the
/// fit point's index (0 to the number of pieces).
///
/// The spline is the clamped cubic B-spline with those control points and every interior
/// break three times, the polygon the degree 1 spline through the fit points on the same
/// breaks (even steps on `[0, 1]`: the bounds compare span with span, so they do not depend
/// on where the breaks are).
///
/// # Errors
/// [`Error::Argument`] without pieces, for more control points than [`CURVE_MAX_POINTS`] (or
/// than a record holds), a coordinate that is not finite or past the coordinate bound, a piece
/// that does not start where the one before it ends, or an index past the fit points; the
/// kernel's status otherwise.
pub fn fit_spline_bounds(
    pieces: &[[[f64; 3]; 4]],
    near: &[(usize, [f64; 3])],
) -> Result<FitSplineBounds> {
    let first = pieces.first().ok_or(Error::Argument)?;
    let fit_points = pieces.len().checked_add(1).ok_or(Error::Argument)?;
    let count = pieces
        .len()
        .checked_mul(3)
        .and_then(|c| c.checked_add(1))
        .ok_or(Error::Argument)?;
    if count > CURVE_MAX_POINTS
        || !pieces.iter().flatten().all(|p| coord_ok(p))
        || !near.iter().all(|(i, p)| *i < fit_points && coord_ok(p))
        || pieces.windows(2).any(|w| match w {
            [a, b] => a[3] != b[0],
            _ => true,
        })
    {
        return Err(Error::Argument);
    }
    // the fit points' parameters: the distinct knots of the polygon through them
    let polygon_knots = clamped_uniform(fit_points, 1).map_err(|_| Error::Argument)?;
    let breaks = polygon_knots.get(1..=fit_points).ok_or(Error::Argument)?;
    let (start, end) = match (breaks.first(), breaks.last()) {
        (Some(s), Some(e)) => (*s, *e),
        _ => return Err(Error::Argument),
    };
    let interior = breaks.get(1..pieces.len()).ok_or(Error::Argument)?;
    let mut spline_knots = vec![start; 4];
    spline_knots.extend(interior.iter().flat_map(|t| [*t; 3]));
    spline_knots.extend([end; 4]);
    let mut spline_points = vec![first[0]];
    let mut polygon_points = vec![first[0]];
    for [_, b, c, d] in pieces {
        spline_points.extend([*b, *c, *d]);
        polygon_points.push(*d);
    }
    let spline = nurb_of(&Curve::Spline {
        knots: spline_knots,
        points: spline_points,
    })?;
    let polygon = nurb_of(&Curve::Spline {
        knots: polygon_knots.clone(),
        points: polygon_points,
    })?;
    let params = near
        .iter()
        .map(|(i, _)| breaks.get(*i).copied().ok_or(Error::Argument))
        .collect::<Result<Vec<f64>>>()?;
    let data: Vec<Vec3> = near
        .iter()
        .map(|&(_, [x, y, z])| Vec3::new(x, y, z))
        .collect();
    run("curve_fit::fit_spline_bounds", |_| {
        let bulge = certified_distance(&spline, &polygon)?;
        let deviation = if data.is_empty() {
            0.0
        } else {
            interpolation_bound(&spline, &params, &data)?
        };
        Ok(FitSplineBounds { deviation, bulge })
    })
}

/// Record edge `edge` of `body` (through `order`, its record's [`Order`]) as a free curve: the
/// edge's curve trimmed to the edge ([`create_trimmed_nurbs_curve`]: its B-spline over the
/// edge's interval, a trimmed or intersection edge's included) as a clamped spline of `degree`
/// (2 or 3) with at most `spans` spans on `[0, 1]`, running the way the edge's curve runs, and
/// the largest distance in mm between it and the edge, kept when within `tol`.
///
/// A trimmed curve that already fits (its degree at most `degree`, its spans at most `spans`:
/// a skin's section edge on the section's own knots) is the edge itself: raised to `degree`
/// exactly ([`crate::curve_knots::set_degree`]) and put on `[0, 1]`, its bound the kernel's
/// certified rounding. Any other is refitted with `spans` uniform spans ([`rebuild`]), and the
/// distance is measured. The distance is between the shapes, whatever their parameters: the
/// kernel's sampled closest-point maximum taken both ways
/// ([`solidcore::curve::curve::Curve::curve_max_distance_between`], its samples by the knot
/// counts and the largest gap refined by a local maximisation). It is measured, not certified:
/// a gap narrower than the kernel's sampling can be missed. The span count is used as given:
/// a refit past `tol` is refused, and more spans fit closer.
///
/// # Errors
/// [`Error::Argument`] for an index past the record's edges, a degree outside `2..=3`, no
/// spans, or a `tol` not finite or negative; [`Error::Unsupported`] for an edge whose curve has
/// no B-spline form, or a rational one (a circle's, an ellipse's: the refit takes polynomial
/// splines); [`Error::PastTolerance`] with the distance when it is past `tol`;
/// [`Error::Record`] for an edge curve the record cannot hold; the kernel's status otherwise.
pub fn edge_as_curve(
    body: &Body,
    order: &Order,
    edge: usize,
    degree: usize,
    spans: usize,
    tol: f64,
) -> Result<(Curve, f64)> {
    if !(2..=3).contains(&degree) || spans == 0 || !tol.is_finite() || tol < 0.0 {
        return Err(Error::Argument);
    }
    let e = order::edge(order, edge)?;
    let trimmed = read_body("curve_fit::edge_as_curve", body, |k, b| {
        let Some(curve) = create_trimmed_nurbs_curve(k, b, e)? else {
            return Ok(Err(Error::Unsupported(
                "an edge whose curve has no B-spline form",
            )));
        };
        let made = kernel_record(k, &curve, &curve.natural_interval())?;
        Ok(match solidcore_convert::record_curve(made.curve) {
            Ok(curve) => Ok(curve),
            Err(Invalid(why)) => Err(Error::Record(why.to_owned())),
        })
    })??;
    if !matches!(trimmed, Curve::Spline { .. }) {
        return Err(Error::Unsupported(
            "a rational edge: the refit takes polynomial splines (its fit's certified bound)",
        ));
    }
    if let Some((own, bound)) = as_itself(&trimmed, degree, spans, tol)? {
        return if bound <= tol {
            Ok((own, bound))
        } else {
            Err(Error::PastTolerance { bound })
        };
    }
    // rebuild's own bound compares the two at one parameter; the edge's parameter is not the
    // refit's spacing, so that bound can stand far above the gap between the shapes
    let (fit, _) = rebuild(&trimmed, degree, spans)?;
    let bound = run("curve_fit::edge_as_curve", |k| {
        let (Some(edge), Some(refit)) = (kernel_curve(k, &trimmed)?, kernel_curve(k, &fit)?) else {
            return Ok(Err(Error::Argument));
        };
        // each curve's samples dropped onto the other, the largest gap refined (0 samples:
        // the kernel's count from the knots, then its local maximisation)
        let there = refit.curve.curve_max_distance_between(
            k,
            &refit.interval,
            &edge.curve,
            edge.interval.min(),
            edge.interval.max(),
            0,
            None,
        )?;
        let back = edge.curve.curve_max_distance_between(
            k,
            &edge.interval,
            &refit.curve,
            refit.interval.min(),
            refit.interval.max(),
            0,
            None,
        )?;
        Ok(Ok(there.distance.max(back.distance)))
    })??;
    if bound <= tol {
        Ok((fit, bound))
    } else {
        Err(Error::PastTolerance { bound })
    }
}

/// The polynomial spline `curve` as itself when it fits `degree` and `spans` (its degree and
/// its span count at most those): raised to `degree` (exact, with the kernel's certified bound
/// of the rounding) and its parameter mapped onto `[0, 1]`; `None` when it does not fit.
fn as_itself(curve: &Curve, degree: usize, spans: usize, tol: f64) -> Result<Option<(Curve, f64)>> {
    let Curve::Spline { knots, .. } = curve else {
        return Ok(None);
    };
    let own_spans = knots
        .windows(2)
        .filter(|w| matches!(w, [a, b] if b > a))
        .count();
    if nurb_of(curve)?.degree() > degree || own_spans > spans {
        return Ok(None);
    }
    let (raised, bound) = crate::curve_knots::set_degree(curve, degree, tol)?;
    let bound = bound.ok_or(Error::Argument)?;
    let mut unit = nurb_of(&raised)?;
    run("curve_fit::edge_as_curve", |_| {
        unit.reparam_to_interval(Interval { ul: 0.0, ur: 1.0 })?;
        Ok(record_of(&unit).map(|c| Some((c, bound))))
    })?
}

/// The kernel's curve of the record spline `curve` over its whole domain; `None` for a curve
/// the conversion refuses.
fn kernel_curve(k: &Kernel, curve: &Curve) -> solidcore::Result<Option<EdgeCurve>> {
    let (Ok(record), Natural::Range(lo, hi)) = (solidcore_convert::curve(curve), curve.natural())
    else {
        return Ok(None);
    };
    from_parameters(k, &record, [lo, hi]).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::{curve_comb, cv_curve};
    use solidcore::nurbs::crv_basic::Curve as NurbCurve;
    use solidcore::nurbs::math::{CPoint, NOW};

    /// The point of `c` at `t`, by the kernel's evaluator.
    fn at(c: &Curve, t: f64) -> [f64; 3] {
        let p = nurb_of(c).unwrap().eval(t, Side::Left).unwrap();
        [p.x, p.y, p.z]
    }

    fn passes_through(c: &Curve, points: &[[f64; 3]], params: &[f64]) {
        for (p, t) in points.iter().zip(params) {
            let q = at(c, *t);
            assert!(
                p.iter().zip(q).all(|(a, b)| (a - b).abs() < 1e-12),
                "at {t}: {q:?}, not {p:?}"
            );
        }
    }

    #[test]
    fn a_cubic_passes_through_its_points_at_their_share_of_the_length() {
        // Chords of 5, 12 and 5: the points at 0, 5/22, 17/22 and 1 (uniform parameters would
        // put the second at 1/3).
        let points = [
            [0.0, 0.0, 0.0],
            [3.0, 4.0, 0.0],
            [3.0, 4.0, 12.0],
            [6.0, 8.0, 12.0],
        ];
        let (c, bound) = ep_curve(&points, 3).unwrap();
        assert!(bound < 1e-12, "{bound}");
        let Curve::Spline { knots, points: cvs } = &c else {
            panic!("a spline: {c:?}")
        };
        assert_eq!(knots, &vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]);
        assert_eq!(cvs.len(), 4);
        passes_through(&c, &points, &[0.0, 5.0 / 22.0, 17.0 / 22.0, 1.0]);
    }

    #[test]
    fn more_points_than_the_degree_make_interior_knots() {
        // Six points with chords of 5: parameters i / 5, interior knots the averages of three.
        let points = [
            [0.0, 0.0, 0.0],
            [3.0, 4.0, 0.0],
            [6.0, 0.0, 0.0],
            [9.0, 4.0, 0.0],
            [12.0, 0.0, 0.0],
            [15.0, 4.0, 0.0],
        ];
        let params: Vec<f64> = (0..6).map(|i| f64::from(i) / 5.0).collect();
        let (c, bound) = ep_curve(&points, 3).unwrap();
        assert!(bound < 1e-12, "{bound}");
        let Curve::Spline { knots, points: cvs } = &c else {
            panic!("a spline: {c:?}")
        };
        assert_eq!(cvs.len(), 6);
        assert_eq!(knots.len(), 10);
        for (k, want) in knots[4..6].iter().zip([0.4, 0.6]) {
            assert!((k - want).abs() < 1e-12, "{knots:?}");
        }
        passes_through(&c, &points, &params);

        let (quadratic, _) = ep_curve(&points, 2).unwrap();
        passes_through(&quadratic, &points, &params);
    }

    #[test]
    fn two_points_make_a_line() {
        let ends = [[1.0, 2.0, 3.0], [4.0, 6.0, 3.0]];
        let (line, bound) = ep_curve(&ends, 1).unwrap();
        assert_eq!(
            line,
            Curve::Spline {
                knots: vec![0.0, 0.0, 1.0, 1.0],
                points: ends.to_vec(),
            }
        );
        assert!(bound < 1e-12, "{bound}");
    }

    #[test]
    fn bad_points_are_refused() {
        let ends = [[0.0; 3], [1.0, 0.0, 0.0]];
        assert_eq!(ep_curve(&ends[..1], 3), Err(Error::Argument));
        assert_eq!(
            ep_curve(&[[0.0; 3], [f64::NAN, 0.0, 0.0]], 1),
            Err(Error::Argument)
        );
        assert_eq!(
            ep_curve(&[[0.0; 3], [1.0, 0.0, 0.0], [1.0, 0.0, 0.0]], 2),
            Err(Error::Argument)
        );
        assert_eq!(ep_curve(&ends, 0), Err(Error::Argument));
        // a degree not below the number of points is refused, not lowered
        assert_eq!(ep_curve(&ends, 2), Err(Error::Argument));
        assert_eq!(ep_curve(&ends[..], 3), Err(Error::Argument));
        assert_eq!(ep_curve(&ends, MAX_DEGREE + 1), Err(Error::Argument));
    }

    const SQUARE: [[f64; 3]; 4] = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
    ];

    /// The kernel's curve of a spline record as it is, clamped or not.
    fn unclamped(c: &Curve) -> NurbCurve {
        let Curve::Spline { knots, points } = c else {
            panic!("a spline: {c:?}")
        };
        let pw = points
            .iter()
            .map(|&[x, y, z]| CPoint::new(x, y, z, NOW))
            .collect();
        NurbCurve::new(pw, knots.len() - points.len() - 1, knots.clone()).unwrap()
    }

    #[test]
    fn a_closed_curve_joins_itself_smoothly() {
        let c = closed_cv_curve(&SQUARE, 3).unwrap();
        let Curve::Spline { knots, points } = &c else {
            panic!("a spline: {c:?}")
        };
        assert_eq!(points.len(), 7);
        assert_eq!(&points[4..], &SQUARE[..3]);
        assert_eq!(knots.len(), 11);
        assert_eq!((knots[3], knots[7]), (0.0, 1.0));
        let k = unclamped(&c);
        // the uniform cubic starts at (P0 + 4 P1 + P2) / 6 (the basis at a knot of a uniform
        // cubic is 1/6, 4/6, 1/6), and ends there: read through `derivs`, the general basis
        // (the NLib `eval` keeps upstream's clamped reading of the domain's ends)
        let start = k.derivs(0.0, Side::Right, 0).unwrap()[0];
        let end = k.derivs(1.0, Side::Left, 0).unwrap()[0];
        assert!((start.x - 50.0 / 6.0).abs() < 1e-12 && (start.y - 10.0 / 6.0).abs() < 1e-12);
        assert!((end.x - 50.0 / 6.0).abs() < 1e-12 && (end.y - 10.0 / 6.0).abs() < 1e-12);
        // position, first and second derivatives meet across the seam
        let (a, b) = (
            k.derivs(0.0, Side::Right, 2).unwrap(),
            k.derivs(1.0, Side::Left, 2).unwrap(),
        );
        for (x, y) in a.iter().zip(&b) {
            assert!(
                (x.x - y.x).abs() < 1e-9 && (x.y - y.y).abs() < 1e-9 && (x.z - y.z).abs() < 1e-9,
                "{a:?} and {b:?}"
            );
        }
        // the kernel takes it as an edge's curve: its comb's end teeth stand on one point
        let comb = curve_comb(&c, [0.0, 1.0], 9).unwrap();
        let (first, last) = (comb.first().unwrap(), comb.last().unwrap());
        assert!(
            first
                .at
                .iter()
                .zip(last.at)
                .all(|(x, y)| (x - y).abs() < 1e-9),
            "{:?} and {:?}",
            first.at,
            last.at
        );
        // a degree not below the number of points is refused, not lowered; two points make no
        // closed curve
        let Curve::Spline { knots, points } = closed_cv_curve(&SQUARE[..3], 2).unwrap() else {
            panic!()
        };
        assert_eq!(knots.len() - points.len() - 1, 2);
        assert_eq!(closed_cv_curve(&SQUARE[..3], 3), Err(Error::Argument));
        assert_eq!(closed_cv_curve(&SQUARE[..2], 1), Err(Error::Argument));
        assert_eq!(closed_cv_curve(&SQUARE, 0), Err(Error::Argument));
    }

    #[test]
    fn a_closed_curve_of_degree_p_is_c_p_minus_1_across_its_seam() {
        let hexagon = [
            [10.0, 0.0, 0.0],
            [5.0, 8.0, 1.0],
            [-5.0, 8.0, 0.0],
            [-10.0, 0.0, -1.0],
            [-5.0, -8.0, 0.0],
            [5.0, -8.0, 2.0],
        ];
        for p in 1..=5 {
            let k = unclamped(&closed_cv_curve(&hexagon, p).unwrap());
            // every derivative of order below p meets across the seam
            let (a, b) = (
                k.derivs(0.0, Side::Right, p - 1).unwrap(),
                k.derivs(1.0, Side::Left, p - 1).unwrap(),
            );
            assert_eq!(a.len(), p);
            for (order, (x, y)) in a.iter().zip(&b).enumerate() {
                for (u, v) in [(x.x, y.x), (x.y, y.y), (x.z, y.z)] {
                    assert!(
                        (u - v).abs() <= 1e-9 * (1.0 + u.abs()),
                        "degree {p}, derivative {order}: {x:?} and {y:?}"
                    );
                }
            }
        }
    }

    const WAVE: [[f64; 3]; 6] = [
        [0.0, 0.0, 0.0],
        [1.0, 2.0, 0.0],
        [2.0, -1.0, 0.0],
        [3.0, 3.0, 0.0],
        [4.0, 0.0, 1.0],
        [5.0, 1.0, 0.0],
    ];

    #[test]
    fn a_curve_rebuilt_in_its_own_space_is_itself() {
        let c = cv_curve(&WAVE, 3).unwrap();
        let (r, bound) = rebuild(&c, 3, 3).unwrap();
        assert!(bound < 1e-9, "{bound}");
        let (Curve::Spline { knots: k0, .. }, Curve::Spline { knots: k1, .. }) = (&c, &r) else {
            panic!("splines")
        };
        assert_eq!(k0, k1);
    }

    #[test]
    fn a_rebuilt_curves_bound_holds_its_gap_everywhere() {
        let c = cv_curve(&WAVE, 3).unwrap();
        let (r, bound) = rebuild(&c, 3, 1).unwrap();
        let Curve::Spline { knots, points } = &r else {
            panic!("a spline: {r:?}")
        };
        assert_eq!(points.len(), 4);
        assert_eq!(knots, &vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]);
        assert!(bound > 0.0);
        let mut largest = 0.0_f64;
        for i in 0..=400 {
            let t = f64::from(i) / 400.0;
            let (p, q) = (at(&c, t), at(&r, t));
            let gap2: f64 = p.iter().zip(q).map(|(a, b)| (a - b) * (a - b)).sum();
            largest = largest.max(gap2);
        }
        assert!(largest <= bound * bound, "{largest} past {bound}²");
        // the ends stay put
        for (t, end) in [(0.0, WAVE[0]), (1.0, WAVE[5])] {
            let p = at(&r, t);
            assert!(
                p.iter().zip(end).all(|(a, b)| (a - b).abs() < 1e-12),
                "{p:?}"
            );
        }
    }

    #[test]
    fn a_curve_on_another_domain_is_rebuilt_on_zero_to_one() {
        let c = Curve::Spline {
            knots: vec![0.0, 0.0, 0.0, 0.0, 2.0, 2.0, 2.0, 2.0],
            points: WAVE[..4].to_vec(),
        };
        let (r, bound) = rebuild(&c, 3, 1).unwrap();
        assert!(bound < 1e-9, "{bound}");
        assert_eq!(r.natural(), Natural::Range(0.0, 1.0));
    }

    #[test]
    fn a_rebuild_with_bad_arguments_is_refused() {
        let c = cv_curve(&WAVE, 3).unwrap();
        assert_eq!(rebuild(&c, 0, 3), Err(Error::Argument));
        assert_eq!(rebuild(&c, 3, 0), Err(Error::Argument));
        assert_eq!(rebuild(&c, 1, 1), Err(Error::Argument));
        assert_eq!(rebuild(&c, MAX_SPLINE_DEGREE + 1, 1), Err(Error::Argument));
        let closed = closed_cv_curve(&SQUARE, 3).unwrap();
        assert_eq!(rebuild(&closed, 3, 3), Err(Error::Argument));
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let arc = Curve::RationalSpline {
            knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            homogeneous: vec![
                [10.0, 0.0, 0.0, 1.0],
                [10.0 * w, 10.0 * w, 0.0, w],
                [0.0, 10.0, 0.0, 1.0],
            ],
        };
        assert_eq!(rebuild(&arc, 3, 2), Err(Error::Argument));
    }

    /// One arch over the x axis, y = 3 s (1 - s) at x = 3 s: against its chord the control
    /// points differ by (0, 1), which bounds the bulge (the arch itself rises 0.75). A point
    /// standing for a fit point is bounded by its distance from it; without one the deviation
    /// is 0.
    #[test]
    fn a_fit_spline_is_bounded_against_its_polygon_and_its_merged_points() {
        let arch = [[[0., 0., 0.], [1., 1., 0.], [2., 1., 0.], [3., 0., 0.]]];
        let b = fit_spline_bounds(&arch, &[]).unwrap();
        assert_eq!(b.deviation, 0.0);
        assert!(b.bulge >= 1.0 && b.bulge < 1.0 + 1e-9, "{b:?}");
        let b = fit_spline_bounds(&arch, &[(1, [3., 0.5, 0.]), (0, [0.25, 0., 0.])]).unwrap();
        assert!(b.deviation >= 0.5 && b.deviation < 0.5 + 1e-9, "{b:?}");
        // Two spans: a straight one adds nothing, and the second fit point is the join.
        let two = [
            [[0., 0., 0.], [1., 1., 0.], [2., 1., 0.], [3., 0., 0.]],
            [[3., 0., 0.], [4., 0., 0.], [5., 0., 0.], [6., 0., 0.]],
        ];
        let b = fit_spline_bounds(&two, &[(1, [3., 0., 0.125])]).unwrap();
        assert!(b.bulge >= 1.0 && b.bulge < 1.0 + 1e-9, "{b:?}");
        assert!(b.deviation >= 0.125 && b.deviation < 0.125 + 1e-9, "{b:?}");
        let straight = [two[1]];
        let b = fit_spline_bounds(&straight, &[]).unwrap();
        assert!(b.bulge < 1e-9, "{b:?}");
    }

    #[test]
    fn bad_fit_spline_pieces_are_refused() {
        let arch = [[0., 0., 0.], [1., 1., 0.], [2., 1., 0.], [3., 0., 0.]];
        assert_eq!(fit_spline_bounds(&[], &[]), Err(Error::Argument));
        let apart = [
            arch,
            [[3., 1., 0.], [4., 0., 0.], [5., 0., 0.], [6., 0., 0.]],
        ];
        assert_eq!(fit_spline_bounds(&apart, &[]), Err(Error::Argument));
        let mut nan = arch;
        nan[1][1] = f64::NAN;
        assert_eq!(fit_spline_bounds(&[nan], &[]), Err(Error::Argument));
        assert_eq!(
            fit_spline_bounds(&[arch], &[(2, [0., 0., 0.])]),
            Err(Error::Argument)
        );
        assert_eq!(
            fit_spline_bounds(&[arch], &[(0, [f64::INFINITY, 0., 0.])]),
            Err(Error::Argument)
        );
    }

    /// Whether `a` and `b` are within `tol` of each other in every coordinate.
    fn near(a: [f64; 3], b: [f64; 3], tol: f64) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() <= tol)
    }

    #[test]
    fn a_box_edge_is_its_line() {
        let b = crate::make_box([0.0; 3], [30.0, 20.0, 10.0]).unwrap();
        let (rec, order) = b.to_record().unwrap();
        assert_eq!(rec.edges.len(), 12);
        for (i, e) in rec.edges.iter().enumerate() {
            assert!(matches!(e.curve, Curve::Line { .. }), "{:?}", e.curve);
            // a straight edge, refitted at one span: no distance but the rounding
            let refit = edge_as_curve(&b, &order, i, 3, 1, 1e-9);
            let Ok((fit, bound)) = &refit else {
                panic!("edge {i} refused: {refit:?}")
            };
            assert!(*bound < 1e-10, "{bound}");
            let Curve::Spline { knots, points } = fit else {
                panic!("a spline: {fit:?}")
            };
            assert_eq!(knots, &vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]);
            let [v0, v1] = e.vertices.map(|v| rec.vertices[v as usize].point);
            let (first, last) = (points[0], points[3]);
            assert!(
                (near(first, v0, 1e-10) && near(last, v1, 1e-10))
                    || (near(first, v1, 1e-10) && near(last, v0, 1e-10)),
                "edge {i}: {points:?} between {v0:?} and {v1:?}"
            );
            // every control point on the edge's line: (p - v0) x (v1 - v0) = 0
            let d = [v1[0] - v0[0], v1[1] - v0[1], v1[2] - v0[2]];
            for p in points {
                let q = [p[0] - v0[0], p[1] - v0[1], p[2] - v0[2]];
                let cross = [
                    q[1] * d[2] - q[2] * d[1],
                    q[2] * d[0] - q[0] * d[2],
                    q[0] * d[1] - q[1] * d[0],
                ];
                assert!(near(cross, [0.0; 3], 1e-9), "edge {i}: {p:?} off the line");
            }
        }
    }

    /// The cubic Bézier wave drawn at z = 5 across the sheet [0, 20]^2: control points evenly
    /// spaced in x from -5 to 25 (x = -5 + 30 s), y from the Bernstein polynomial of
    /// 10, 14, 6, 10.
    const CUTTER: [[f64; 3]; 4] = [
        [-5.0, 10.0, 5.0],
        [5.0, 14.0, 5.0],
        [15.0, 6.0, 5.0],
        [25.0, 10.0, 5.0],
    ];

    /// The wave's y at x.
    fn wave_y(x: f64) -> f64 {
        let s = (x + 5.0) / 30.0;
        let r = 1.0 - s;
        10.0 * r * r * r + 3.0 * 14.0 * s * r * r + 3.0 * 6.0 * s * s * r + 10.0 * s * s * s
    }

    /// The sheet [0, 20]^2 at z = 0 cut in two along the wave projected onto it, and the record
    /// index of the cut's edge (the one spline edge; the rest are the square's lines).
    fn cut_sheet() -> (Body, Order, usize) {
        use crate::sweep::{planar_faces, project_curves, Curve as Path};
        let corners = [
            [0.0, 0.0, 0.0],
            [20.0, 0.0, 0.0],
            [20.0, 20.0, 0.0],
            [0.0, 20.0, 0.0],
        ];
        let square: Vec<Path> = (0..4)
            .map(|i| Path::Line {
                start: corners[i],
                end: corners[(i + 1) % 4],
            })
            .collect();
        let sheet = planar_faces(&square).unwrap();
        let (_, o) = sheet.to_record().unwrap();
        let wave = Path::Nurbs {
            degree: 3,
            points: CUTTER.iter().map(|&[x, y, z]| [x, y, z, 1.0]).collect(),
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        };
        let projected: Vec<Path> = project_curves(&sheet, &o, 0, &[wave], [0.0, 0.0, -1.0], 1e-6)
            .unwrap()
            .into_iter()
            .map(|(c, _)| c)
            .collect();
        let (cut, _) = crate::trim::split_face_by_curves(&sheet, &o, 0, &projected, 1e-6).unwrap();
        let (rec, order) = cut.to_record().unwrap();
        let splines: Vec<usize> = (0..rec.edges.len())
            .filter(|&i| matches!(rec.edges[i].curve, Curve::Spline { .. }))
            .collect();
        assert_eq!(splines.len(), 1, "{:?}", rec.edges);
        (cut, order, splines[0])
    }

    #[test]
    fn a_trimmed_edge_is_refitted_on_it_within_its_bound() {
        // A cubic of four spans: CI measured the certified bound of the refit against the edge
        // at one parameter (rebuild's) at 4.998e-4, an upper bound of the distance between the
        // shapes, so the measured distance is within the pinned 5e-4.
        const REACHED: f64 = 5e-4;
        let (cut, order, edge) = cut_sheet();
        let refit = edge_as_curve(&cut, &order, edge, 3, 4, REACHED);
        let Ok((fit, bound)) = &refit else {
            panic!("refused: {refit:?}")
        };
        assert!((0.0..=REACHED).contains(bound), "{bound}");
        let Curve::Spline { knots, points } = fit else {
            panic!("a spline: {fit:?}")
        };
        assert_eq!((points.len(), knots.len()), (7, 11));
        // within REACHED of the edge, the edge within the projection's 1e-6 of the wave: a gap
        // along y is at most the distance times 1 + |dy/dx| (at most 0.4 on the wave)
        let allowed = (REACHED + 1e-6) * 1.4;
        for i in 0..=200 {
            let p = at(fit, f64::from(i) / 200.0);
            assert!(p[2].abs() <= allowed, "{p:?} off the sheet");
            assert!(
                (-allowed..=20.0 + allowed).contains(&p[0]),
                "{p:?} past the sheet"
            );
            assert!((p[1] - wave_y(p[0])).abs() <= allowed, "{p:?} off the wave");
        }
        // from one side of the sheet to the other
        let (a, b) = (at(fit, 0.0)[0], at(fit, 1.0)[0]);
        let (lo, hi) = (a.min(b), a.max(b));
        assert!(
            lo.abs() <= allowed && (hi - 20.0).abs() <= allowed,
            "{a} {b}"
        );
        // too few spans: a quadratic of one span has no inflection, the wave has one at x = 10
        assert!(matches!(
            edge_as_curve(&cut, &order, edge, 2, 1, 1e-6),
            Err(Error::PastTolerance { bound }) if bound > 1e-6
        ));
    }

    #[test]
    fn a_circular_edge_waits_and_bad_asks_are_refused() {
        let cylinder = crate::make_cylinder([0.0; 3], 5.0, 10.0).unwrap();
        let (rec, order) = cylinder.to_record().unwrap();
        let circle = rec
            .edges
            .iter()
            .position(|e| matches!(e.curve, Curve::Circle { .. }))
            .unwrap();
        assert!(matches!(
            edge_as_curve(&cylinder, &order, circle, 3, 4, 1e-3),
            Err(Error::Unsupported(_))
        ));

        let b = crate::make_box([0.0; 3], [30.0, 20.0, 10.0]).unwrap();
        let (rec, order) = b.to_record().unwrap();
        let past = rec.edges.len();
        for (edge, degree, spans, tol) in [
            (0, 1, 1, 1e-6),
            (0, 4, 1, 1e-6),
            (0, 3, 0, 1e-6),
            (0, 3, 1, f64::NAN),
            (0, 3, 1, -1.0),
            (past, 3, 1, 1e-6),
        ] {
            assert_eq!(
                edge_as_curve(&b, &order, edge, degree, spans, tol),
                Err(Error::Argument),
                "{edge} {degree} {spans} {tol}"
            );
        }
    }

    #[test]
    fn ep_curve_with_end_derivatives_preserves_direction_and_length() {
        let pts = [
            [0.0, 0.0, 0.0],
            [4.0, 1.0, 0.0],
            [6.0, 4.0, 0.0],
            [3.0, 7.0, 0.0],
            [0.0, 5.0, 0.0],
        ];
        let ds = [2.0, 0.0, 0.0];
        let de = [0.0, -7.0, 0.0];
        let (c, bound) = ep_curve_with_end_derivatives(&pts, 3, Some(ds), Some(de)).unwrap();
        assert!(bound < 1e-11, "bound {bound}");
        let k = nurb_of(&c).unwrap();
        let d0 = k.derivs(0.0, Side::Right, 1).unwrap();
        let d1 = k.derivs(1.0, Side::Left, 1).unwrap();
        assert!(near([d0[0].x, d0[0].y, d0[0].z], pts[0], 1e-12));
        assert!(near([d1[0].x, d1[0].y, d1[0].z], pts[4], 1e-12));
        assert!(near([d0[1].x, d0[1].y, d0[1].z], ds, 1e-11), "{:?}", d0[1]);
        assert!(near([d1[1].x, d1[1].y, d1[1].z], de, 1e-11), "{:?}", d1[1]);

        // Scaling the end derivative length changes the exact end derivative proportionally.
        let ds_long = [8.0, 0.0, 0.0];
        let (c_long, bound_long) =
            ep_curve_with_end_derivatives(&pts, 3, Some(ds_long), Some(de)).unwrap();
        assert!(bound_long < 1e-11, "bound_long {bound_long}");
        let k_long = nurb_of(&c_long).unwrap();
        let d0_long = k_long.derivs(0.0, Side::Right, 1).unwrap()[1];
        assert!(
            near([d0_long.x, d0_long.y, d0_long.z], ds_long, 1e-11),
            "{d0_long:?}"
        );
        assert!(!near(at(&c, 0.1), at(&c_long, 0.1), 1e-3));

        // Start-only, end-only, and neither (matching `ep_curve`).
        let (c_start, b_s) = ep_curve_with_end_derivatives(&pts, 3, Some(ds), None).unwrap();
        assert!(b_s < 1e-11);
        let d_s = nurb_of(&c_start)
            .unwrap()
            .derivs(0.0, Side::Right, 1)
            .unwrap()[1];
        assert!(near([d_s.x, d_s.y, d_s.z], ds, 1e-11));

        let (c_end, b_e) = ep_curve_with_end_derivatives(&pts, 3, None, Some(de)).unwrap();
        assert!(b_e < 1e-11);
        let d_e = nurb_of(&c_end).unwrap().derivs(1.0, Side::Left, 1).unwrap()[1];
        assert!(near([d_e.x, d_e.y, d_e.z], de, 1e-11));

        assert_eq!(
            ep_curve_with_end_derivatives(&pts, 3, None, None).unwrap(),
            ep_curve(&pts, 3).unwrap()
        );

        // Two-point cubic Hermite curve: exact analytical cubic on [0, 1].
        let seg = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]];
        let (hermite, hb) =
            ep_curve_with_end_derivatives(&seg, 3, Some([0.0, 6.0, 0.0]), Some([0.0, -6.0, 0.0]))
                .unwrap();
        assert!(hb < 1e-12);
        // At t = 0.5: x = 10*(3*0.25 - 2*0.125) = 5, y = 6*(0.5*0.25) - (-6)*(0.25*0.5) = 1.5
        assert!(near(at(&hermite, 0.5), [5.0, 1.5, 0.0], 1e-12));

        // Invalid inputs refused with Error::Argument.
        assert_eq!(
            ep_curve_with_end_derivatives(&pts, 1, Some(ds), None),
            Err(Error::Argument)
        );
        assert_eq!(
            ep_curve_with_end_derivatives(&seg, 3, Some(ds), None),
            Err(Error::Argument)
        );
        assert_eq!(
            ep_curve_with_end_derivatives(&pts, 3, Some([f64::NAN, 0.0, 0.0]), None),
            Err(Error::Argument)
        );
        assert_eq!(
            ep_curve_with_end_derivatives(&pts[..1], 3, Some(ds), Some(de)),
            Err(Error::Argument)
        );
    }

    #[test]
    fn closed_ep_curve_interpolates_points_with_c_p_minus_1_join() {
        let pts = [
            [0.0, 0.0, 0.0],
            [4.0, 1.0, 0.0],
            [6.0, 4.0, 0.0],
            [3.0, 7.0, 0.0],
            [0.0, 5.0, 0.0],
        ];
        let (c, bound) = closed_ep_curve(&pts, 3).unwrap();
        assert!(bound < 1e-11, "bound {bound}");
        let k = nurb_of(&c).unwrap();
        let (a, b) = (
            k.derivs(0.0, Side::Right, 2).unwrap(),
            k.derivs(1.0, Side::Left, 2).unwrap(),
        );
        for (order, (x, y)) in a.iter().zip(&b).enumerate() {
            assert!(
                near([x.x, x.y, x.z], [y.x, y.y, y.z], 1e-10),
                "deriv {order}: {x:?} vs {y:?}"
            );
        }
        // Check interpolation at chord-length parameters.
        let mut closed_v: Vec<Vec3> = pts.iter().map(|&[x, y, z]| Vec3::new(x, y, z)).collect();
        closed_v.push(closed_v[0]);
        let params = param_values(&closed_v, ParamMethod::ChordLength).unwrap();
        for (&t, &want) in params
            .iter()
            .zip(pts.iter().chain(std::iter::once(&pts[0])))
        {
            assert!(near(at(&c, t), want, bound + 1e-12), "at {t}: {want:?}");
        }
        // Clamped closed spline works directly with `rebuild`.
        let (_, rbound) = rebuild(&c, 3, 16).unwrap();
        assert!(rbound < 1e-2, "rebuild bound {rbound}");

        // Degrees 1..=5 on 3D hexagon and degree 3 on 3-point triangle.
        let hexagon = [
            [10.0, 0.0, 0.0],
            [5.0, 8.0, 1.0],
            [-5.0, 8.0, 0.0],
            [-10.0, 0.0, -1.0],
            [-5.0, -8.0, 0.0],
            [5.0, -8.0, 2.0],
        ];
        for p in 1..=5 {
            let (hc, hb) = closed_ep_curve(&hexagon, p).unwrap();
            assert!(hb < 1e-9, "degree {p}: bound {hb}");
            let hk = nurb_of(&hc).unwrap();
            let (ha, hb_d) = (
                hk.derivs(0.0, Side::Right, p - 1).unwrap(),
                hk.derivs(1.0, Side::Left, p - 1).unwrap(),
            );
            for (order, (x, y)) in ha.iter().zip(&hb_d).enumerate() {
                for (u, v) in [(x.x, y.x), (x.y, y.y), (x.z, y.z)] {
                    assert!(
                        (u - v).abs() <= 1e-8 * (1.0 + u.abs()),
                        "degree {p}, deriv {order}: {x:?} vs {y:?}"
                    );
                }
            }
        }
        let tri = [[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [5.0, 8.0, 0.0]];
        let (_, tb) = closed_ep_curve(&tri, 3).unwrap();
        assert!(tb < 1e-11, "triangle cubic bound {tb}");

        // Invalid inputs refused with Error::Argument.
        assert_eq!(closed_ep_curve(&tri[..2], 2), Err(Error::Argument));
        assert_eq!(closed_ep_curve(&tri, 0), Err(Error::Argument));
        assert_eq!(closed_ep_curve(&tri, 4), Err(Error::Argument));
        let repeated_close = [tri[0], tri[1], tri[2], tri[0]];
        assert_eq!(closed_ep_curve(&repeated_close, 3), Err(Error::Argument));
        let dup_adj = [tri[0], tri[0], tri[1], tri[2]];
        assert_eq!(closed_ep_curve(&dup_adj, 3), Err(Error::Argument));
    }
}
