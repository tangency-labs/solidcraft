//! Not upstream (solidcraft#31615): two open edges that touch at a shared end and curve away
//! from each other are one point there, not a shared stretch ([`touches_not_stretches`]).
//!
//! Where a round runs out tangentially into a floor, the wall beside them is bounded by the
//! round's end curve and by the floor's end line. The two are tangent at their common end and
//! part as `|c1 - c2| s^2 / 2`, with `c1` and `c2` their curvatures and `s` the distance from
//! that end. Within the edges' tolerance the curve/B-rep solve may report them as one stretch
//! of length `sqrt(2 tol / |c1 - c2|)`: 5 um for a 0.5 mm round and 2e-5 mm of deviation.
//! Taken as shared, that stretch gives both edges a surplus vertex where they part. The face
//! between the two then has the stretch twice in its boundary, only one copy of which is
//! joined to a neighbour, and the merged shell has edges with one face each. Whether the solve
//! reports the stretch or the end alone depends on rounding, so walls of 2.499 and 2.5 mm
//! failed where 2.501 mm built.
//!
//! A reported stretch is replaced by its touching end when, on the curves themselves
//! ([`only_touch`]):
//!
//! - it starts at an end of both edges and stops inside both;
//! - the distance between the curves where it stops is the one their tangents and curvatures
//!   at the touch predict, and at least half of it comes from the curvatures.
//!
//! Edges that share a true stretch have one curvature along it, so they never qualify.
//!
//! The solve can also report, with that stretch or alone, the point where the
//! curve leaves the tolerance band of a face the other edge bounds: the edge lies on the face, so
//! the curve leaves both bands together. That point is no contact of its own and is dropped.
//!
//! ## A crossing beside the touch
//!
//! Not upstream (tangency-labs/solidcraft#41702): the shared end may itself be a hair off, the
//! two ends lying within the tolerance but not on each other. Where a round wall dips by `g`
//! through the flat wall it stands beside, the bend brings the two edges back across each other
//! `sqrt(2 g / |c1 - c2|)` further on: 0.011 mm for 5e-6 mm at a 12.3 mm round. The solve
//! reports that crossing, exact, as a contact of its own, or a stretch from the shared end to
//! it or to near it. But the edges have not parted there: they are within the tolerance of each
//! other all the way, so all of it is the shared end once more. Taken as a contact, the crossing
//! splits the straight edge of one face only. The neighbour across that edge has the same edge
//! whole, and the merged shell has edges with one face each.
//!
//! A crossing reported with an edge, or with a face at one of its edges, is dropped, and a
//! stretch reported up to it is replaced by its touching end when, on the curves themselves
//! ([`crosses_beside_a_touch`], [`stays_a_touch`]):
//!
//! - the two curves have ends within the tolerance of each other, and the place is inside both;
//! - their distance there is the one their positions, tangents and curvatures at that end
//!   predict, and at least half as much as the ends' distance comes from the curvatures;
//! - for a crossing, the distance those predict on the way is nowhere beyond the tolerance
//!   (over a stretch, the solve has found that).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`touches_not_stretches`] (super) | none (own design) |

use crate::curve::curve::p2::Curve;
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::solution_array::{SolutionArray, SolutionObject, SolutionType};
use crate::intersect::point_class::ClassObject;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO};
use crate::topology::face::p4::edges as face_edges;
use crate::{Brep, EdgeId, EntityRef, FaceId};

use super::p1::IntersectorBrep;

/// How far the predicted distance may be from the measured one, as a part of it. The third
/// derivatives the prediction leaves out are smaller than this over such a short stretch.
const PREDICTION_SLACK: f64 = 0.25;

/// The least distance two curves bend apart to count as bending, as a part of the tolerance.
const LEAST_BEND: f64 = 1e-3;

/// Replaces every stretch `solutions` reports between the edge curve `curve` (over `interval`)
/// and an edge of the other B-rep by its touching end, when the two edges only touch there, and
/// drops the points beside such a touch that are no contact of their own (module docs).
/// `tolerance` is the one the solve ran at.
///
/// # Errors
///
/// Those of the curve evaluations and drops and of the face's edge walk.
pub(super) fn touches_not_stretches<O: ClassObject + SolutionObject>(
    k: &Kernel,
    geometry: &impl IntersectorBrep<O>,
    curve: O,
    interval: &Extent1d,
    tolerance: f64,
    solutions: &mut SolutionArray<O>,
) -> Result<()> {
    let Some(curve) = geometry.curve(curve) else {
        return Ok(());
    };
    let side = (curve, interval);
    let mut index = 0;
    while let Some(solution) = solutions.get_mut(index) {
        index += 1;
        let entity = solution.objects.get(1).copied().flatten();
        match (
            solution.solution_type,
            entity.and_then(|o| geometry.topology_entity(o)),
        ) {
            (SolutionType::RangeOfValues, Some((b, EntityRef::Edge(e)))) => {
                let edge = b.edge(e)?;
                let Some(other) = edge.curve.as_ref() else {
                    continue;
                };
                let sides = [side, (other, &edge.interval)];
                let start = [solution.start.param(0)?, solution.start.param(1)?];
                let end = [solution.end.param(0)?, solution.end.param(1)?];
                if stays_a_touch(k, sides, start, end, tolerance)? {
                    solution.end = solution.start;
                    solution.solution_type = SolutionType::SingleValue;
                } else if stays_a_touch(k, sides, end, start, tolerance)? {
                    solution.start = solution.end;
                    solution.solution_type = SolutionType::SingleValue;
                }
            }
            (SolutionType::RangeOfValues, Some((b, EntityRef::Face(f)))) => {
                let (start, end) = (solution.start.param(0)?, solution.end.param(0)?);
                if at_an_end(k, side, start, tolerance)?
                    && crosses_an_edge(k, b, f, side, end, tolerance)?
                {
                    solution.end = solution.start;
                    solution.solution_type = SolutionType::SingleValue;
                } else if at_an_end(k, side, end, tolerance)?
                    && crosses_an_edge(k, b, f, side, start, tolerance)?
                {
                    solution.start = solution.end;
                    solution.solution_type = SolutionType::SingleValue;
                }
            }
            (SolutionType::SingleValue, Some((b, EntityRef::Edge(e)))) => {
                let at = solution.start.param(0)?;
                if beside_a_shared_end(k, b, e, side, at, None, tolerance)? {
                    index -= 1;
                    solutions.remove_at(index, 1);
                }
            }
            (SolutionType::SingleValue, Some((b, EntityRef::Face(f)))) => {
                let (at, gap) = (solution.start.param(0)?, solution.start.solution_value);
                if beside_a_touch(k, b, f, side, at, gap, tolerance)? {
                    index -= 1;
                    solutions.remove_at(index, 1);
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Whether a stretch the solve reports between two trimmed curves, from the parameters `touch`
/// to `stops`, is only the end they share: they part along it as they bend, or, their ends
/// lying off each other, the bend brings them together along it.
fn stays_a_touch(
    k: &Kernel,
    sides: [(&Curve, &Extent1d); 2],
    touch: [f64; 2],
    stops: [f64; 2],
    tolerance: f64,
) -> Result<bool> {
    if only_touch(k, sides, touch, stops, tolerance)? {
        return Ok(true);
    }
    Ok(parting(k, sides, touch, stops, tolerance)?
        .is_some_and(|p| p.bends_back(tolerance) && 2.0 * p.bent >= p.apart))
}

/// Whether `side`'s curve at `at` is within `tolerance` of one of its ends.
fn at_an_end(k: &Kernel, side: (&Curve, &Extent1d), at: f64, tolerance: f64) -> Result<bool> {
    let (curve, interval) = side;
    let point = curve.evaluate_point(k, at)?;
    Ok(
        curve.evaluate_point(k, interval.min())?.distance(point) <= tolerance
            || curve.evaluate_point(k, interval.max())?.distance(point) <= tolerance,
    )
}

/// Whether `side`'s curve crosses an edge of the face `f` at `at` beside an end the two share
/// ([`beside_a_shared_end`]).
fn crosses_an_edge(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    side: (&Curve, &Extent1d),
    at: f64,
    tolerance: f64,
) -> Result<bool> {
    for e in face_edges(b, f, None, false, None)? {
        if beside_a_shared_end(k, b, e, side, at, None, tolerance)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the point of `side`'s curve at `at`, `gap` from the face `f`, is no contact of its
/// own beside a touch with one of the face's edges ([`beside_a_shared_end`]).
fn beside_a_touch(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    side: (&Curve, &Extent1d),
    at: f64,
    gap: f64,
    tolerance: f64,
) -> Result<bool> {
    for e in face_edges(b, f, None, false, None)? {
        if beside_a_shared_end(k, b, e, side, at, Some(gap), tolerance)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the point of `side`'s curve at `at` belongs to the end the curve shares with the
/// edge `e` (module docs): the curve crosses the edge there, not having parted from it since
/// that end; or, where the point is `gap` from a face at `e`, the curve leaves the face's
/// tolerance band there, as far from the face as from the edge (at least half as far: the face
/// may bend toward the curve).
fn beside_a_shared_end(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    side: (&Curve, &Extent1d),
    at: f64,
    gap: Option<f64>,
    tolerance: f64,
) -> Result<bool> {
    let edge = b.edge(e)?;
    let Some(other) = edge.curve.as_ref() else {
        return Ok(false);
    };
    let (curve, interval) = side;
    let point = curve.evaluate_point(k, at)?;
    let sides = [side, (other, &edge.interval)];
    for t in [interval.min(), interval.max()] {
        let end = curve.evaluate_point(k, t)?;
        if end.distance(point) <= tolerance {
            return Ok(false); // the end itself
        }
        for u in [edge.interval.min(), edge.interval.max()] {
            if end.distance(other.evaluate_point(k, u)?) > tolerance {
                continue;
            }
            let dropped = other.drop_point(
                k,
                &edge.interval,
                point,
                None,
                tolerance,
                None,
                SolverOperation::Minimize,
            )?;
            let stops = [at, dropped.parameter];
            if crosses_beside_a_touch(k, sides, [t, u], stops, tolerance)?
                || gap.is_some_and(|gap| 2.0 * gap >= dropped.distance)
                    && only_touch(k, sides, [t, u], stops, tolerance)?
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether two trimmed curves touch at the parameters `touch`, an end of both, and have parted
/// at `parted` as their tangents and curvatures at `touch` predict (module docs).
fn only_touch(
    k: &Kernel,
    sides: [(&Curve, &Extent1d); 2],
    touch: [f64; 2],
    parted: [f64; 2],
    tolerance: f64,
) -> Result<bool> {
    let Some(p) = parting(k, sides, touch, parted, tolerance)? else {
        return Ok(false);
    };
    Ok(p.at_touch < PREDICTION_SLACK * p.apart
        && 2.0 * p.bent >= p.apart
        && (p.predicted - p.apart).abs() <= PREDICTION_SLACK * p.apart)
}

/// Whether two trimmed curves that share an end at the parameters `touch`, within `tolerance`,
/// cross at `crossing` without having left the tolerance of each other on the way (module docs).
fn crosses_beside_a_touch(
    k: &Kernel,
    sides: [(&Curve, &Extent1d); 2],
    touch: [f64; 2],
    crossing: [f64; 2],
    tolerance: f64,
) -> Result<bool> {
    let Some(p) = parting(k, sides, touch, crossing, tolerance)? else {
        return Ok(false);
    };
    Ok(p.bends_back(tolerance)
        && p.apart <= PREDICTION_SLACK * p.at_touch.max(p.bent)
        && p.at_touch.max(p.midway).max(p.predicted) <= tolerance)
}

/// How two curves that share an end part from it.
struct Parting {
    /// Their distance at the shared end.
    at_touch: f64,
    /// Their distance where the second pair of parameters lies.
    apart: f64,
    /// The length of the middle one of the three control vectors of the quadratic that the
    /// points, tangents and curvatures at the shared end give the way from one curve to the
    /// other between the two places. The way is nowhere longer than the longest of the three:
    /// this one, `at_touch` and `predicted`.
    midway: f64,
    /// The part of the distance `apart` that their curvatures at the shared end make.
    bent: f64,
    /// The distance `apart` as their points, tangents and curvatures at the shared end predict it.
    predicted: f64,
}

impl Parting {
    /// Whether the curves' distance goes on from the one at the shared end as their tangents and
    /// curvatures there predict, the curvatures making at least half as much of it. A bend under
    /// a thousandth of the `tolerance` is none: curves that share a stretch have it by rounding.
    fn bends_back(&self, tolerance: f64) -> bool {
        self.bent > LEAST_BEND * tolerance
            && 2.0 * self.bent >= self.at_touch
            && (self.predicted - self.apart).abs()
                <= PREDICTION_SLACK * self.at_touch.max(self.bent)
    }
}

/// How two trimmed curves part between the parameters `touch`, at an end of both, and `stops`,
/// inside both; `None` where that is not how the parameters lie.
fn parting(
    k: &Kernel,
    sides: [(&Curve, &Extent1d); 2],
    touch: [f64; 2],
    stops: [f64; 2],
    tolerance: f64,
) -> Result<Option<Parting>> {
    let mut leaving = [(Point3::ZERO, Vec3::ZERO, Vec3::ZERO); 2];
    let mut stopped = [Point3::ZERO; 2];
    for ((((curve, interval), (at, to)), leave), stop) in sides
        .into_iter()
        .zip(touch.into_iter().zip(stops))
        .zip(&mut leaving)
        .zip(&mut stopped)
    {
        let ends = [
            curve.evaluate_point(k, interval.min())?,
            curve.evaluate_point(k, interval.max())?,
        ];
        let point = curve.evaluate_point(k, at)?;
        *stop = curve.evaluate_point(k, to)?;
        if ends.iter().all(|end| end.distance(point) > tolerance)
            || ends.iter().any(|end| end.distance(*stop) <= tolerance)
        {
            return Ok(None);
        }
        let derivatives = curve.evaluate(k, at, 2, to < at, false)?;
        let [_, first, second] = derivatives.as_slice() else {
            return Ok(None);
        };
        let speed = first.length();
        if speed <= EFF_ZERO {
            return Ok(None);
        }
        let along = *first / speed;
        let curvature = (*second - along * second.dot(along)) / (speed * speed);
        let away = if to < at { -along } else { along };
        *leave = (point, away, curvature);
    }
    let [(p1, t1, c1), (p2, t2, c2)] = leaving;
    let [q1, q2] = stopped;
    let length = p1.distance(q1);
    let bent = (c1 - c2) * (0.5 * length * length);
    Ok(Some(Parting {
        at_touch: p1.distance(p2),
        apart: q1.distance(q2),
        midway: ((p1 - p2) + (t1 - t2) * (0.5 * length)).length(),
        bent: bent.length(),
        predicted: ((p1 - p2) + (t1 - t2) * length + bent).length(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::arc::ArcDefinition;
    use crate::curve::ellipse::Ellipse;
    use crate::curve::line::Line;

    const TOL: f64 = 1e-5;

    fn segment(from: Point3, to: Point3) -> Curve {
        Curve::from(Line::from_points(from, to, 3))
    }

    /// The line `x = 0` from `y = 0` to 5, and the arc of radius `r` from the point `(-dip, 0)`,
    /// its tangent there along the line, a quarter turn on: it starts `dip` across the line and
    /// bends back over it at `y = sqrt(2 r dip - dip^2)`.
    fn line_and_arc(k: &Kernel, r: f64, dip: f64) -> [Curve; 2] {
        let line = segment(Point3::ZERO, Point3::new(0.0, 5.0, 0.0));
        let arc = ArcDefinition {
            centre: Point3::new(r - dip, 0.0, 0.0),
            axis: -Vec3::Z,
            reference: -Vec3::X,
            radius: r,
            start: 0.0,
            end: 0.5 * std::f64::consts::PI,
        };
        [line, Curve::from(Ellipse::arc(k, &arc).unwrap())]
    }

    /// Whether the two are read as crossing beside their shared end, from the points of both
    /// nearest to `at`.
    fn crosses(k: &Kernel, curves: &[Curve; 2], at: Point3) -> bool {
        let intervals = [0, 1].map(|i: usize| curves[i].natural_interval());
        let drop = |i: usize, p: Point3| {
            curves[i]
                .drop_point(
                    k,
                    &intervals[i],
                    p,
                    None,
                    TOL,
                    None,
                    SolverOperation::Minimize,
                )
                .unwrap()
                .parameter
        };
        let sides = [(&curves[0], &intervals[0]), (&curves[1], &intervals[1])];
        let ends = [drop(0, Point3::ZERO), drop(1, Point3::ZERO)];
        crosses_beside_a_touch(k, sides, ends, [drop(0, at), drop(1, at)], TOL).unwrap()
    }

    /// solidcraft#41702: an arc that starts `dip` across the line it is tangent to crosses it
    /// again `sqrt(2 r dip - dip^2)` on. That is their shared end as long as the two stay within
    /// the tolerance on the way.
    #[test]
    fn a_crossing_beside_a_shared_end_is_that_end() {
        let k = Kernel::default();
        for r in [3.5, 12.3125, 200.0] {
            for dip in [1e-6, 5e-6, 9e-6] {
                let curves = line_and_arc(&k, r, dip);
                let y = (2.0 * r * dip - dip * dip).sqrt();
                assert!(crosses(&k, &curves, Point3::new(0.0, y, 0.0)), "{r} {dip}");
                // twice as far on the two have parted by three times the dip
                let past = Point3::new(0.0, 2.0 * y, 0.0);
                assert!(!crosses(&k, &curves, past), "{r} {dip}");
            }
            // ends farther apart than the tolerance are two ends, and the crossing is one
            let curves = line_and_arc(&k, r, 2.0 * TOL);
            let y = (4.0 * r * TOL).sqrt();
            assert!(!crosses(&k, &curves, Point3::new(0.0, y, 0.0)), "{r}");
        }
    }

    /// Two lines that share an end within the tolerance and cross at a slant do cross: nothing
    /// bends them back.
    #[test]
    fn lines_that_cross_beside_a_shared_end_cross() {
        let k = Kernel::default();
        let from = Point3::new(-5e-6, 0.0, 0.0);
        let to = Point3::new(1e-3, 5.0, 0.0);
        let curves = [
            segment(Point3::ZERO, Point3::new(0.0, 5.0, 0.0)),
            segment(from, to),
        ];
        let y = 5.0 * 5e-6 / (1e-3 + 5e-6);
        assert!(!crosses(&k, &curves, Point3::new(0.0, y, 0.0)));
    }
}
