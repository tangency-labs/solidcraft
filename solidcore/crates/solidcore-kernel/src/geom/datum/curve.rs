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
//! | [`point_at_fraction_of_chain`]   | (none)   |
//! | [`section_at_fraction`], [`section_at_fraction_of_chain`], [`Section`] | (none) |
//! | [`beside`], [`Beside`]           | (none)   |
//!
//! Deviations: no upstream counterpart. No recursion.

use super::{unit_or_no_direction, Circle, DatumFailure, Line, Plane, Tolerances};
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

/// How a line or a circle, continued past the ends of the piece of it an edge is, runs beside a
/// point ([`beside`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Beside {
    /// The unit tangent of the whole line or circle at its point nearest the point.
    pub tangent: Vec3,
    /// How far the point is from the whole line or circle.
    pub across: f64,
    /// How far past the end of the piece the point lies: 0 beside the piece itself.
    pub past: f64,
}

/// How the line or the circle a curve is runs beside `p`, taken whole: past the ends of the
/// piece of it that lies `nearest` from `p`. A line is [`line_of`]'s and a circle [`circle_of`]'s.
/// `past` is the leg, beside `across`, of the right triangle whose hypotenuse is `nearest`: exact
/// for a line, and for a circle the straight distance from its point nearest `p` to the piece's
/// end where `p` lies on the circle.
///
/// `None` for a curve that is neither, and for `p` on a circle's axis, where every point of the
/// circle is as near and no tangent is meant.
///
/// # Errors
///
/// `InvalidInput` for a number not finite; those of [`line_of`] and [`circle_of`] but for the
/// refusals that say the curve is no line and no circle.
pub fn beside(c: &Record, p: Point3, nearest: f64, tol: &Tolerances) -> Result<Option<Beside>> {
    let p = finite(p.to_array())?;
    if !nearest.is_finite() {
        return Err(SolidError::invalid_input(OP, "the distance is not finite"));
    }
    let past = |across: f64| ((nearest - across) * (nearest + across)).max(0.0).sqrt();
    match line_of(c, tol) {
        Ok(line) => {
            let across = line_point_distance(line.origin, line.direction, p).0;
            return Ok(Some(Beside {
                tangent: line.direction,
                across,
                past: past(across),
            }));
        }
        Err(e)
            if matches!(
                e.datum_failure(),
                Some(DatumFailure::NotStraight | DatumFailure::NoDirection)
            ) => {}
        Err(e) => return Err(e),
    }
    let circle = match circle_of(c) {
        Ok(circle) => circle,
        Err(e) if e.datum_failure() == Some(&DatumFailure::NotCircular) => return Ok(None),
        Err(e) => return Err(e),
    };
    let from_centre = p - circle.centre;
    let out = from_centre - circle.axis * from_centre.dot(circle.axis);
    if out.length() <= tol.linear {
        return Ok(None);
    }
    let out = unit_or_no_direction(out, OP)?;
    let across = p.distance(circle.centre + out * circle.radius);
    Ok(Some(Beside {
        tangent: circle.axis.cross(out),
        across,
        past: past(across),
    }))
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
    point_within(k, c, interval, fraction, tol.linear, tol)
}

/// [`point_at_fraction`] with the bound held within `budget`, the degeneracies decided by
/// `tol` (a chain asks a piece for what its other terms leave of `tol.linear`).
fn point_within(
    k: &Kernel,
    c: &Record,
    interval: [f64; 2],
    fraction: f64,
    budget: f64,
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
        _ => along_by_arc_length(k, c, interval, fraction, budget, tol),
    }
}

/// The point a fraction of the way along a curve by arc length, enclosed to the linear
/// tolerance (see [`point_at_fraction`]).
fn along_by_arc_length(
    k: &Kernel,
    c: &Record,
    interval: [f64; 2],
    fraction: f64,
    budget: f64,
    tol: &Tolerances,
) -> Result<Along> {
    let found = place_by_arc_length(k, c, interval, fraction, budget, tol)?;
    let samples = found.curve.evaluate(k, found.at, 1, false, false)?;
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
        bound: found.bound,
    })
}

/// A place on a curve found by arc length ([`place_by_arc_length`]).
struct Place {
    /// The curve the parameter is on.
    curve: crate::curve::curve::Curve,
    /// The parameter of the place.
    at: f64,
    /// How far along the curve the place may be from the exact one ([`Along::bound`]).
    bound: f64,
    /// The curve's length over the interval.
    length: f64,
}

/// The parameter a fraction of the way along a curve by arc length, enclosed to the linear
/// tolerance (see [`point_at_fraction`]).
fn place_by_arc_length(
    k: &Kernel,
    c: &Record,
    interval: [f64; 2],
    fraction: f64,
    budget: f64,
    tol: &Tolerances,
) -> Result<Place> {
    let e = from_parameters(k, c, interval)?;
    let whole = e
        .curve
        .length_reached(k, &e.interval, budget / LENGTH_SHARES)?
        .bracket;
    if whole.upper <= tol.linear {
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
    Ok(Place {
        curve: e.curve,
        at: end.end_param,
        bound,
        length: whole.mid(),
    })
}

/// The plane square to a curve at a place on it, turned with the curve, and the curve's centre of
/// curvature there ([`section_at_fraction`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Section {
    /// Normal the unit tangent in the direction of travel, x towards the centre of curvature, y
    /// along the binormal.
    pub plane: Plane,
    /// The centre of the circle that fits the curve there best, on the plane's x axis at the
    /// radius of curvature.
    pub centre: Point3,
}

/// The plane square to a curve a fraction of the way along it by arc length
/// ([`point_at_fraction`]), turned with the curve: its normal is the unit tangent in the
/// direction of travel (`reversed` travels against the curve's own), its x axis the principal
/// normal, towards the centre of curvature, and so its y axis the binormal, tangent × normal.
/// The principal normal is the same whichever way the curve is travelled; the binormal turns
/// over with the tangent.
///
/// A circle label's normal is exact, towards its centre. Any other curve's is the part of its
/// second derivative square to the tangent, and the curve counts as not bending there when an
/// arc of the curvature read, as long as the curve, stands off its chord by no more than
/// `tol.linear` (a sagitta of `curvature length² / 8`): on a straight stretch and at an
/// inflection the direction left is rounding.
///
/// # Errors
///
/// - [`DatumFailure::NoCurvature`] for a line, and where the curve does not bend as above (a
///   polyline bends nowhere between its points);
/// - [`DatumFailure::NoDirection`] where the curve has no tangent (a cusp);
/// - those of [`point_at_fraction`].
pub fn section_at_fraction(
    k: &Kernel,
    c: &Record,
    interval: [f64; 2],
    fraction: f64,
    reversed: bool,
    tol: &Tolerances,
) -> Result<Section> {
    section_within(k, c, interval, fraction, reversed, tol.linear, tol)
}

/// [`section_at_fraction`] with the place's bound held within `budget`, as [`point_within`].
fn section_within(
    k: &Kernel,
    c: &Record,
    interval: [f64; 2],
    fraction: f64,
    reversed: bool,
    budget: f64,
    tol: &Tolerances,
) -> Result<Section> {
    let across = |point: Point3, tangent: Vec3, towards: Vec3, radius: f64| -> Result<Section> {
        let x = unit_or_no_direction(towards - tangent * towards.dot(tangent), OP)?;
        Ok(Section {
            plane: Plane {
                origin: point,
                normal: if reversed { -tangent } else { tangent },
                x,
            },
            centre: point + x * radius,
        })
    };
    match c {
        Record::Line { .. } => {
            point_within(k, c, interval, fraction, budget, tol)?;
            Err(refuse(DatumFailure::NoCurvature))
        }
        Record::Circle { frame, radius } => {
            let along = point_within(k, c, interval, fraction, budget, tol)?;
            let centre = circle_on(frame, *radius)?.centre;
            let found = across(along.point, along.tangent, centre - along.point, *radius)?;
            Ok(Section { centre, ..found })
        }
        _ => {
            // Checks the fraction and the interval, as the point does.
            let along = point_within(k, c, interval, fraction, budget, tol)?;
            let found = place_by_arc_length(k, c, interval, fraction, budget, tol)?;
            let jet = found.curve.evaluate(k, found.at, 2, false, false)?;
            let [_, first, second] = jet.as_slice() else {
                return Err(SolidError::invalid_input(
                    OP,
                    "the evaluation gave no second derivative",
                ));
            };
            let bend = *second - along.tangent * second.dot(along.tangent);
            let curvature = bend.length() / first.dot(*first);
            let sagitta = curvature * found.length * found.length / 8.0;
            if sagitta.is_nan() || sagitta <= tol.linear {
                return Err(refuse(DatumFailure::NoCurvature));
            }
            across(along.point, along.tangent, bend, 1.0 / curvature)
        }
    }
}

/// The point a fraction of the way along a chain of curves, each over its interval, by arc
/// length from the first piece's start, with its unit tangent in the piece's direction and
/// its bound.
///
/// The chain must run head to tail: each piece ends within `tol.linear` of where the next one
/// starts (their evaluated ends), so the chain's length is the sum of its pieces' and it runs
/// one way. A chain that does not is refused, naming the piece.
///
/// Each piece's length is bracketed by [`Curve::length_reached`], asked a width of
/// `tol.linear / (LENGTH_SHARES n)` for n pieces and returned as narrow as its rounding lets
/// it be (wider than asked where that floor is wider). The brackets are summed. The target,
/// `fraction` of the total's middle, falls in the piece `i` where the cumulative middles pass
/// it, at `t` past that piece's start. The point there is that piece's at `t / mid_i` (a line
/// or a circle label in closed form), held within what is left of `tol.linear`. The bound
/// adds:
/// - the pieces before `i`, each its bracket's half-width (where the piece starts);
/// - the target's slack, `fraction` of the total's half-width;
/// - piece `i`'s half-width (`t / mid_i` of its exact length is within that of `t`);
/// - the rounding of the sums, the target and the local fraction, `gamma(n + 6)` of the total;
/// - the piece's own bound.
///
/// Where those leave nothing of the tolerance, the point is refused, not estimated.
///
/// # Errors
///
/// - `PastEnd { fraction }` for a fraction outside `[0, 1]`;
/// - `ChainNotConnected { after }` where piece `after` does not end at piece `after + 1`'s start;
/// - `LengthBelowFloor { asked: tol.linear, .. }` when the bound would pass `tol.linear`;
/// - `NoDirection` for a chain of length within `tol.linear`;
/// - `InvalidInput` for no pieces, a fraction that is NaN, or an interval not finite and
///   increasing;
/// - those of [`point_at_fraction`] and the length brackets.
pub fn point_at_fraction_of_chain(
    k: &Kernel,
    pieces: &[(&Record, [f64; 2])],
    fraction: f64,
    tol: &Tolerances,
) -> Result<Along> {
    let budget = tol.linear;
    let found = piece_of_chain(k, pieces, fraction, tol)?;
    let along = point_within(k, found.curve, found.interval, found.local, found.left, tol)
        .map_err(|e| found.of_chain(e, budget))?;
    let bound = found.carried + along.bound;
    if bound > budget {
        return Err(refuse(DatumFailure::LengthBelowFloor {
            asked: budget,
            floor: bound,
        }));
    }
    Ok(Along { bound, ..along })
}

/// The plane square to a chain of curves a fraction of the way along it, turned with the piece
/// it falls on ([`section_at_fraction`]); where two pieces meet, with the one that ends there.
/// `reversed` travels the chain from its end to its start.
///
/// # Errors
///
/// Those of [`point_at_fraction_of_chain`] and [`section_at_fraction`].
pub fn section_at_fraction_of_chain(
    k: &Kernel,
    pieces: &[(&Record, [f64; 2])],
    fraction: f64,
    reversed: bool,
    tol: &Tolerances,
) -> Result<Section> {
    let f = piece_of_chain(k, pieces, fraction, tol)?;
    section_within(k, f.curve, f.interval, f.local, reversed, f.left, tol)
        .map_err(|e| f.of_chain(e, tol.linear))
}

/// The piece of a chain a place falls on ([`piece_of_chain`]).
struct Piece<'a> {
    curve: &'a Record,
    interval: [f64; 2],
    /// How far along the piece the place is, 0 to 1.
    local: f64,
    /// What the chain's lengths add to the place's bound.
    carried: f64,
    /// What they leave of the linear tolerance for the piece's own.
    left: f64,
}

impl Piece<'_> {
    /// The piece's refusal as the chain's: its floor is reported with what it carries added,
    /// asked the caller's tolerance.
    fn of_chain(&self, e: SolidError, asked: f64) -> SolidError {
        match e.datum_failure() {
            Some(&DatumFailure::LengthBelowFloor { floor, .. }) => {
                refuse(DatumFailure::LengthBelowFloor {
                    asked,
                    floor: self.carried + floor,
                })
            }
            _ => e,
        }
    }
}

/// The piece the place a fraction of the way along a chain falls on
/// ([`point_at_fraction_of_chain`] says how).
fn piece_of_chain<'a>(
    k: &Kernel,
    pieces: &[(&'a Record, [f64; 2])],
    fraction: f64,
    tol: &Tolerances,
) -> Result<Piece<'a>> {
    const OP: &str = "geom::datum::curve::point_at_fraction_of_chain";
    if fraction.is_nan() {
        return Err(SolidError::invalid_input(
            OP,
            "the fraction is not a number",
        ));
    }
    if !(0.0..=1.0).contains(&fraction) {
        return Err(refuse(DatumFailure::PastEnd { fraction }));
    }
    if pieces.is_empty() {
        return Err(SolidError::invalid_input(OP, "a chain of no pieces"));
    }
    let budget = tol.linear;
    let count = pieces.len();
    // the count of pieces as a share of the bracket budget (exact for any count a chain holds)
    #[allow(clippy::cast_precision_loss)]
    let share = budget / (LENGTH_SHARES * count as f64);
    let mut brackets = Vec::new();
    let mut last_end: Option<Point3> = None;
    for (j, (c, interval)) in pieces.iter().enumerate() {
        let [lo, hi] = *interval;
        if !(lo.is_finite() && hi.is_finite() && lo < hi) {
            return Err(SolidError::invalid_input(
                OP,
                "an interval not finite and increasing",
            ));
        }
        let e = from_parameters(k, c, *interval)?;
        let (first, last) = (
            end_point(k, &e.curve, e.interval.min())?,
            end_point(k, &e.curve, e.interval.max())?,
        );
        if let Some(previous) = last_end {
            if (first - previous).length() > budget {
                return Err(refuse(DatumFailure::ChainNotConnected {
                    after: j.saturating_sub(1),
                }));
            }
        }
        last_end = Some(last);
        brackets.push(e.curve.length_reached(k, &e.interval, share)?.bracket);
    }
    let (lower, upper) = brackets
        .iter()
        .fold((0.0, 0.0), |(l, u), b| (l + b.lower, u + b.upper));
    if upper <= budget {
        return Err(refuse(DatumFailure::NoDirection));
    }
    let target = fraction * 0.5 * (lower + upper);
    let slack = fraction * 0.5 * (upper - lower);
    // the n-term sums, the cumulative middles, the target and the local fraction: each a few
    // rounded operations on lengths at most the total
    let rounding = gamma(count.saturating_add(6)) * upper;
    // the piece the target falls in: the first whose cumulative middle reaches it, else the
    // last (a target past the cumulative middles, as at the fraction 1)
    let mut before = 0.0;
    let mut prior = 0.0;
    let mut found = None;
    for (j, ((c, interval), b)) in pieces.iter().zip(&brackets).enumerate() {
        let (mid, half) = (b.mid(), 0.5 * (b.upper - b.lower));
        found = Some((c, interval, mid, half));
        if target <= before + mid || j + 1 == count {
            break;
        }
        before += mid;
        prior += half;
    }
    let Some((c, interval, mid, half)) = found else {
        return Err(SolidError::invalid_input(OP, "a chain of no pieces"));
    };
    let t = (target - before).max(0.0).min(mid);
    let local = if mid > 0.0 { t / mid } else { 0.0 };
    let carried = prior + slack + half + rounding;
    let left = budget - carried;
    if left <= 0.0 {
        return Err(refuse(DatumFailure::LengthBelowFloor {
            asked: budget,
            floor: carried,
        }));
    }
    Ok(Piece {
        curve: c,
        interval: *interval,
        local,
        carried,
        left,
    })
}

/// The point of an evaluated curve at parameter `t`.
fn end_point(k: &Kernel, c: &crate::curve::curve::Curve, t: f64) -> Result<Point3> {
    let samples = c.evaluate(k, t, 0, false, false)?;
    samples
        .first()
        .copied()
        .ok_or_else(|| SolidError::invalid_input(OP, "the evaluation gave no point"))
}

#[cfg(test)]
mod tests;
