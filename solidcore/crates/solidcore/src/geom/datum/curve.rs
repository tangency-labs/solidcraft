//! A curve's line or circle, certified within the linear tolerance, and the point a fraction of
//! the way along it by arc length.
//!
//! Upstream: none (not in SMLib).
//!
//! | Rust                             | Upstream |
//! |----------------------------------|----------|
//! | [`line_of`]                      | (none)   |
//! | [`circle_of`]                    | (none)   |
//! | [`point_at_fraction`], [`Along`] | (none)   |
//!
//! Deviations: no upstream counterpart. No recursion.

use super::{unit_or_no_direction, Circle, DatumFailure, Line, Tolerances};
use crate::curve::from_parameters::from_parameters;
use crate::error::{Result, SolidError};
use crate::eval::{Curve as Record, Frame};
use crate::geom::geom_utility::p1::line_point_distance;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::det;
use crate::nurbs::math::gamma;

const OP: &str = "geom::datum::curve";

/// The rounding operations of the closed forms: a line's point is one multiply-add per
/// coordinate, a circle's a sum of products and the angle's sine and cosine. Each is
/// bounded by [`gamma`] of its count of rounded operations.
const LINE_ROUNDED_OPS: usize = 6;
const CIRCLE_ROUNDED_OPS: usize = 10;

/// The share of the linear tolerance the whole curve's length bracket may be wide: its middle
/// is the target, so a fraction of its half-width, at most `tol / (2 LENGTH_SHARES)`, is
/// added to the bound.
const LENGTH_SHARES: f64 = 4.0;

/// The share of the linear tolerance the enclosure of the parameter may use; the rest is the
/// target's slack ([`LENGTH_SHARES`]) and the evaluation's rounding.
const SOLVE_SHARE: f64 = 2.0;

/// The point a fraction of the way along a curve, with its unit tangent in the direction of
/// travel, and how far along the curve the point may lie from the exact one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Along {
    /// The point.
    pub point: Point3,
    /// The unit tangent there, in the direction of travel.
    pub tangent: Vec3,
    /// Bounds how far along the curve the point may be from the exact one. A line or a circle
    /// is exact to its rounding; any other curve's is enclosed, within the linear tolerance,
    /// from the length brackets of [`Curve::length_bound`] (see [`point_at_fraction`]).
    pub bound: f64,
}

/// A refusal of this module.
fn refuse(failure: DatumFailure) -> SolidError {
    SolidError::datum(OP, failure)
}

/// A point with finite coordinates, else `InvalidInput`.
fn finite(p: [f64; 3]) -> Result<Vec3> {
    if p.iter().all(|c| c.is_finite()) {
        Ok(Point3::from_array(p))
    } else {
        Err(SolidError::invalid_input(OP, "a coordinate is not finite"))
    }
}

/// The Euclidean point of a homogeneous `[x w, y w, z w, w]` coefficient, else `InvalidInput`
/// for a weight that is not finite or not positive.
fn euclidean(h: [f64; 4]) -> Result<Vec3> {
    let [x, y, z, w] = h;
    if !(w.is_finite() && w > 0.0) {
        return Err(SolidError::invalid_input(OP, "a weight is not positive"));
    }
    finite([x / w, y / w, z / w])
}

/// The line of points that are all within `tol.linear` of the chord from the first point to the
/// last ([`line_of`] on a spline). The convex hull property of a B-spline (Piegl and Tiller,
/// *The NURBS Book*, §2.2 and §4.2) puts the whole curve inside the hull of its control points,
/// so when every control point is within the tolerance of the chord, the curve is within it.
/// A curve whose control points do not all lie on its chord is refused, even where a
/// sub-interval of it would be straight: that is the conservative side.
///
/// # Errors
///
/// `NotStraight` when the chord is no longer than `tol.linear` (a closed or collapsed curve has
/// no line) or a control point lies farther than `tol.linear` from the chord.
fn straight(points: &[Vec3], tol: &Tolerances) -> Result<Line> {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return Err(refuse(DatumFailure::NotStraight));
    };
    let chord = *last - *first;
    if chord.length() <= tol.linear {
        return Err(refuse(DatumFailure::NotStraight));
    }
    let off_chord = points
        .iter()
        .any(|q| line_point_distance(*first, chord, *q).0 > tol.linear);
    if off_chord {
        return Err(refuse(DatumFailure::NotStraight));
    }
    Ok(Line {
        origin: *first,
        direction: unit_or_no_direction(chord, OP)?,
    })
}

/// The circle of a frame and a radius: centre the origin, normal the unit `x × y`.
///
/// # Errors
///
/// `InvalidInput` for a coordinate not finite, or a radius not finite or not positive.
fn circle_on(frame: &Frame, radius: f64) -> Result<Circle> {
    let centre = finite(frame.origin)?;
    let x = finite(frame.x_axis)?;
    let y = finite(frame.y_axis)?;
    if !(radius.is_finite() && radius > 0.0) {
        return Err(SolidError::invalid_input(
            OP,
            "the radius is not a positive number",
        ));
    }
    Ok(Circle {
        centre,
        axis: unit_or_no_direction(x.cross(y), OP)?,
        radius,
    })
}

/// The line of a curve, certified within the linear tolerance.
///
/// - A line label is its line, from its start: `NoDirection` when its ends coincide within
///   `tol.linear`.
/// - A spline or a rational spline is its line when every control point (a rational one's
///   Euclidean point, `[x/w, y/w, z/w]`) lies within `tol.linear` of the chord from its first
///   point to its last, by the convex hull property (Piegl and Tiller, *The NURBS Book*, §2.2
///   and §4.2). A curve whose control points do not all lie on the chord is refused, even where
///   a sub-interval would be straight.
/// - Every other kind (a circle, an ellipse, a polyline, a traced or an on-surface curve) is
///   refused as not straight: a polyline is not a line here.
///
/// # Errors
///
/// `NoDirection` for a line label with coincident ends; `NotStraight` as above; `InvalidInput`
/// for a number not finite, or a rational weight not positive.
pub fn line_of(c: &Record, tol: &Tolerances) -> Result<Line> {
    match c {
        Record::Line { start, end } => {
            let (a, b) = (finite(*start)?, finite(*end)?);
            let chord = b - a;
            if chord.length() <= tol.linear {
                return Err(refuse(DatumFailure::NoDirection));
            }
            Ok(Line {
                origin: a,
                direction: unit_or_no_direction(chord, OP)?,
            })
        }
        Record::Spline { points, .. } => {
            let points = points
                .iter()
                .map(|p| finite(*p))
                .collect::<Result<Vec<_>>>()?;
            straight(&points, tol)
        }
        Record::RationalSpline { homogeneous, .. } => {
            let points = homogeneous
                .iter()
                .map(|h| euclidean(*h))
                .collect::<Result<Vec<_>>>()?;
            straight(&points, tol)
        }
        _ => Err(refuse(DatumFailure::NotStraight)),
    }
}

/// The circle of a curve.
///
/// - A circle label is its circle, exact: the frame's origin, the normal `x × y` and the radius.
/// - Every other kind is refused as not circular: no certificate that a free-form or ellipse
///   curve is a circle is built, so none is claimed ("not certified").
///
/// # Errors
///
/// `NotCircular` as above; `InvalidInput` for a number not finite, or a radius not positive.
pub fn circle_of(c: &Record) -> Result<Circle> {
    match c {
        Record::Circle { frame, radius } => circle_on(frame, *radius),
        _ => Err(refuse(DatumFailure::NotCircular)),
    }
}

/// The point a fraction of the way along a curve over `interval`, by arc length from
/// `interval[0]`, with its unit tangent in the direction of travel.
///
/// - A line label: `t = lo + fraction (hi - lo)` and the point `start + t (end - start)`, exact
///   to its rounding (`bound` is `gamma(6)` of the coordinates' magnitudes).
/// - A circle label: the angle `a = lo + fraction (hi - lo)` and the point on the circle at `a`,
///   exact to its rounding (`bound` is `gamma(10)` of the origin's magnitude and the radius).
/// - Every other kind (an ellipse, a polyline, a spline, a rational spline) is enclosed from
///   the certified lengths of [`Curve::length_bound`], whose pieces are bracketed between the
///   chord (the shortest path between its ends) and the control polygon's reach (the chord over
///   the cosine of the widest angle between the chord and the tangent cone; Gravesen 1997,
///   *Adaptive subdivision and the length and energy of Bezier curves*). With the budget
///   `a = tol.linear`: the whole length is bracketed to `a / 4`, the target is `fraction` of
///   the bracket's middle (within `fraction` of its half-width of `fraction` of the exact
///   length), and [`Curve::find_parameter_at_arc_length_within`] encloses the parameter of that
///   length to `a / 2` by bisection on the brackets. `bound` is the enclosure's bound plus that
///   half-width share: the arc of the curve the exact point may lie on, and below `a` or the
///   call refuses.
///
/// # Errors
///
/// - `PastEnd { fraction }` for a fraction outside `[0, 1]`;
/// - `LengthBelowFloor` when the tolerance needs the length narrower than it is certified: the
///   brackets of [`Curve::length_bound`] are no narrower than the sum of their pieces' rounding
///   (about 6e-8 for a cubic 40 long, which halving cannot narrow), so a tolerance under four
///   times that is refused, not estimated;
/// - `ArcLengthNotSolved` when no enclosure within the tolerance is reached;
/// - `InvalidInput` for a fraction that is NaN, an interval not finite or not increasing, or a
///   number not finite;
/// - `NoDirection` for a line label with coincident ends, or a curve of length within
///   `tol.linear` (it has no direction to measure along);
/// - those of the kernel's length bracket (a kind it does not enclose) and evaluation.
pub fn point_at_fraction(
    k: &Kernel,
    c: &Record,
    interval: [f64; 2],
    fraction: f64,
    tol: &Tolerances,
) -> Result<Along> {
    if fraction.is_nan() {
        return Err(SolidError::invalid_input(
            OP,
            "the fraction is not a number",
        ));
    }
    if !(0.0..=1.0).contains(&fraction) {
        return Err(refuse(DatumFailure::PastEnd { fraction }));
    }
    let [lo, hi] = interval;
    if !(lo.is_finite() && hi.is_finite() && lo < hi) {
        return Err(SolidError::invalid_input(
            OP,
            "the interval is not finite and increasing",
        ));
    }
    let along = lo + fraction * (hi - lo);
    match c {
        Record::Line { start, end } => {
            let (a, b) = (finite(*start)?, finite(*end)?);
            let chord = b - a;
            if chord.length() <= tol.linear {
                return Err(refuse(DatumFailure::NoDirection));
            }
            let bound = gamma(LINE_ROUNDED_OPS) * (a.max_dimension() + b.max_dimension());
            Ok(Along {
                point: a + chord * along,
                tangent: unit_or_no_direction(chord, OP)?,
                bound,
            })
        }
        Record::Circle { frame, radius } => {
            let circle = circle_on(frame, *radius)?;
            let x = finite(frame.x_axis)?;
            let y = finite(frame.y_axis)?;
            let (sin, cos) = (det::sin(along), det::cos(along));
            let bound = gamma(CIRCLE_ROUNDED_OPS) * (circle.centre.max_dimension() + circle.radius);
            Ok(Along {
                point: circle.centre + (x * cos + y * sin) * circle.radius,
                tangent: unit_or_no_direction(y * cos - x * sin, OP)?,
                bound,
            })
        }
        _ => along_by_arc_length(k, c, interval, fraction, tol),
    }
}

/// The point a fraction of the way along a curve by arc length, enclosed to the linear
/// tolerance (see [`point_at_fraction`]).
fn along_by_arc_length(
    k: &Kernel,
    c: &Record,
    interval: [f64; 2],
    fraction: f64,
    tol: &Tolerances,
) -> Result<Along> {
    let budget = tol.linear;
    let e = from_parameters(k, c, interval)?;
    let whole = e
        .curve
        .length_reached(k, &e.interval, budget / LENGTH_SHARES)?
        .bracket;
    if whole.upper <= budget {
        return Err(refuse(DatumFailure::NoDirection));
    }
    // The target is `fraction` of the bracket's middle: within `fraction` of its half-width of
    // `fraction` of the exact length, which the bound adds.
    let target = fraction * whole.mid();
    let slack = fraction * 0.5 * (whole.upper - whole.lower);
    let (end, enclosure) = e.curve.find_parameter_at_arc_length_within(
        k,
        e.interval.min(),
        target,
        budget / SOLVE_SHARE,
    )?;
    // The brackets are as narrow as the coordinates' rounding lets them be, and no narrower is
    // asked of them: the point is refused only where what they prove is wider than the
    // tolerance.
    let bound = enclosure + slack;
    if bound > budget {
        return Err(refuse(DatumFailure::LengthBelowFloor {
            asked: budget,
            floor: bound,
        }));
    }
    // A target past the end (the middle of the length bracket may exceed the finer bracket's
    // upper end, as at the fraction 1) is the end: the exact point lies before it by at most the
    // overshoot, which is within `slack` of the target (`L - fraction L < target - fraction L`).
    if !end.converged {
        return Err(refuse(DatumFailure::ArcLengthNotSolved));
    }
    let samples = e.curve.evaluate(k, end.end_param, 1, false, false)?;
    let (point, tangent) = match samples.as_slice() {
        [p, d] => (*p, unit_or_no_direction(*d, OP)?),
        _ => {
            return Err(SolidError::invalid_input(
                OP,
                "the evaluation gave no point and tangent",
            ))
        }
    };
    Ok(Along {
        point,
        tangent,
        bound,
    })
}

#[cfg(test)]
mod tests;
