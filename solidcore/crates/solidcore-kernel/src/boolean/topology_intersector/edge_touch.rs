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
//! **A touch with a dip** (solidcraft#40621). The two ends need only lie within the tolerance of
//! each other, and one edge may start on the far side of the other: a post that stands 5e-6
//! proud of a wall has a foot of radius `r` that starts `d` = 5e-6 past the wall's line and
//! crosses it at `sqrt(2 r d)`, 6 um on. The solve reports that crossing as a point of its own.
//! Split there, the two edges keep a surplus vertex, but only on the faces the merge has by
//! then, so a wall and the face over it no longer share one edge. The point is dropped when the
//! edges are proved within the tolerance of each other from the common end to it
//! ([`certified_parting`]): they do not part before they cross, so they meet there once.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`touches_not_stretches`] (super) | none (own design) |

use crate::boolean::merge::coincident_edges::certified_parting;
use crate::curve::curve::p2::Curve;
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::solution_array::{SolutionArray, SolutionObject, SolutionType};
use crate::intersect::point_class::ClassObject;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO};
use crate::topology::edge;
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
/// `tolerance` is the one the solve ran at, `reach` the tolerances of the edge's two vertices.
///
/// # Errors
///
/// Those of the curve evaluations and drops and of the face's edge walk.
pub(super) fn touches_not_stretches<O: ClassObject + SolutionObject>(
    k: &Kernel,
    geometry: &impl IntersectorBrep<O>,
    curve: O,
    interval: &Extent1d,
    reach: [f64; 2],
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
                if beside_a_shared_end(k, b, e, side, at, None, tolerance)?
                    || crosses_within_a_touch(k, b, &[e], side, reach, at, tolerance)?
                {
                    index -= 1;
                    solutions.remove_at(index, 1);
                }
            }
            (SolutionType::SingleValue, Some((b, EntityRef::Face(f)))) => {
                let (at, gap) = (solution.start.param(0)?, solution.start.solution_value);
                let edges = face_edges(b, f, None, false, None)?;
                if beside_a_touch(k, b, f, side, at, gap, tolerance)?
                    || crosses_within_a_touch(k, b, &edges, side, reach, at, tolerance)?
                {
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

/// Whether the point of `side`'s curve at `at` is where the curve crosses one of `edges` once more
/// within their touch at a common end (module docs): the two are proved within `tolerance` of
/// each other from that end to the point ([`certified_parting`]). The ends are common where they
/// lie within the tolerance of their vertices (`reach` holds the curve's), at least `tolerance`:
/// a touch on a fitted curve can lie off the exact one along both edges by far more than the
/// fit's error, and its vertex says so. The two are then compared from where both have begun,
/// each stretch between the drops of the other's two ends, which have to be that near too. A
/// curve or a drop that fails proves nothing, and the point stays.
fn crosses_within_a_touch(
    k: &Kernel,
    b: &Brep,
    edges: &[EdgeId],
    side: (&Curve, &Extent1d),
    reach: [f64; 2],
    at: f64,
    tolerance: f64,
) -> Result<bool> {
    match crossing_in_touch(k, b, edges, side, reach, at, tolerance) {
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        found => Ok(found.unwrap_or(false)),
    }
}

/// [`crosses_within_a_touch`], with the errors of its evaluations and drops.
fn crossing_in_touch(
    k: &Kernel,
    b: &Brep,
    edges: &[EdgeId],
    side: (&Curve, &Extent1d),
    reach: [f64; 2],
    at: f64,
    tolerance: f64,
) -> Result<bool> {
    let (curve, interval) = side;
    let point = curve.evaluate_point(k, at)?;
    let mut ends = Vec::new();
    for (t, reach) in [interval.min(), interval.max()].into_iter().zip(reach) {
        let (end, reach) = (curve.evaluate_point(k, t)?, reach.max(tolerance));
        if end.distance(point) <= reach {
            return Ok(false); // the end itself
        }
        ends.push((end, reach));
    }
    let drop = |curve: &Curve, over: &Extent1d, point: Point3| {
        let least = SolverOperation::Minimize;
        curve.drop_point(k, over, point, None, tolerance, None, least)
    };
    for &e in edges {
        k.check_cancelled("boolean::topology_intersector::edge_touch")?;
        let edge = b.edge(e)?;
        let Some(other) = edge.curve.as_ref() else {
            continue;
        };
        let (start, end) = edge::start_end_vertices(b, e)?;
        let mut far_ends = Vec::new();
        for (u, v) in [(edge.interval.min(), start), (edge.interval.max(), end)] {
            let own = match v {
                Some(v) => b.vertex(v)?.tolerance,
                None => 0.0,
            };
            far_ends.push((other.evaluate_point(k, u)?, own.max(tolerance)));
        }
        if far_ends
            .iter()
            .any(|(far, own)| far.distance(point) <= *own)
        {
            continue; // a vertex of the other edge
        }
        for &(far, far_reach) in &far_ends {
            for &(end, reach) in &ends {
                let common = reach.max(far_reach);
                if end.distance(far) > common {
                    continue;
                }
                let to = drop(other, &edge.interval, point)?;
                if !(to.success && to.distance <= tolerance) {
                    continue; // the two are apart at the point
                }
                let from = [
                    drop(curve, interval, far)?,
                    drop(other, &edge.interval, end)?,
                ];
                // (a drop onto a later bend of a curve is no beginning of it; and the bound below
                // holds both stretches only where they begin within the tolerance of each other,
                // as they end)
                let begins = [
                    curve.evaluate_point(k, from[0].parameter)?,
                    other.evaluate_point(k, from[1].parameter)?,
                ];
                let begun = from.iter().all(|d| d.success)
                    && begins[0].distance(end) <= common
                    && begins[1].distance(far) <= common
                    && begins[0].distance(begins[1]) <= tolerance;
                if !begun {
                    continue;
                }
                let [mine, theirs] = [(from[0].parameter, at), (from[1].parameter, to.parameter)]
                    .map(|(p, q)| Extent1d::from_min_max(p.min(q), p.max(q)));
                if certified_parting(curve, &mine, other, &theirs)
                    .is_some_and(|parting| parting <= tolerance)
                {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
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
    use crate::primitive::api_curves::{create_arc, create_line_segment};
    use crate::primitive::api_primitives::create_wire;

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

    /// Whether the crossing of `source` with `target` near `met` is within their touch.
    fn crossing(source: &Curve, target: &Curve, met: Point3, reach: f64) -> bool {
        let mut k = Kernel::default();
        let interval = source.natural_interval();
        let least = SolverOperation::Minimize;
        let at = source
            .drop_point(&k, &interval, met, None, 1e-5, None, least)
            .unwrap();
        assert!(at.distance < 1e-9, "{}", at.distance);
        let b = create_wire(&mut k, std::slice::from_ref(target)).unwrap();
        let edges = b.edge_list().to_vec();
        let side = (source, &interval);
        crosses_within_a_touch(&k, &b, &edges, side, [reach; 2], at.parameter, 1e-5).unwrap()
    }

    fn line(from: Point3, to: Point3) -> Curve {
        Curve::from(create_line_segment(from, to).unwrap())
    }

    /// solidcraft#40621: the foot of a post of radius 3.5 whose wall stands `out` past the line
    /// x = 0, tangent to it where both start: they cross once more at sqrt(7 out - out^2).
    /// Within the tolerance that crossing is the touch's, from the arc's side and from the
    /// line's, far from the origin too. Past it, it is a crossing of its own.
    #[test]
    fn a_crossing_within_a_touch_is_the_touch() {
        // the arc starts `ahead` of the line
        let crosses = |out: f64, ahead: f64, reach: f64, from: Point3| {
            let height = ahead + (7.0 * out - out * out).sqrt();
            let line = line(from, from + Point3::Y * 20.0);
            // the same line written as a spline
            let spline = Curve::from(line.b_spline_base().unwrap().clone());
            let centre = from + Point3::new(3.5 - out, ahead, 0.0);
            let arc = Curve::from(create_arc(centre, 3.5, 90.0, 180.0).unwrap());
            let met = from + Point3::Y * height;
            let [a, b, c] = [
                crossing(&arc, &line, met, reach),
                crossing(&line, &arc, met, reach),
                crossing(&arc, &spline, met, reach),
            ];
            assert!(a == b && b == c, "{out:e} {ahead:e}: {a} {b} {c}");
            a
        };
        let far = Point3::new(3e3, -2e3, 1e3);
        for out in [2e-6, 5e-6, 9e-6] {
            assert!(crosses(out, 0.0, 1e-5, Point3::ZERO) && crosses(out, 0.0, 1e-5, far));
            // where the arc starts 5e-5 before the line or after it, the vertices have to say so
            for ahead in [-5e-5, 5e-5] {
                assert!(crosses(out, ahead, 6e-5, Point3::ZERO), "{out:e} {ahead:e}");
                assert!(
                    !crosses(out, ahead, 1e-5, Point3::ZERO),
                    "{out:e} {ahead:e}"
                );
            }
        }
        for out in [2e-5, 1e-3, 0.5] {
            assert!(!crosses(out, 0.0, 1e-5, Point3::ZERO), "{out:e}");
            // nor where the vertices reach that far: the edges part by more than the tolerance
            assert!(!crosses(out, 0.0, 2.0 * out, Point3::ZERO), "{out:e}");
        }
    }

    /// A curve that crosses a face at a point far from an edge it shares a vertex with crosses
    /// the face there, whether that edge leaves square, back or short along the curve, or bends
    /// away from it and comes back.
    #[test]
    fn a_crossing_the_edges_part_before_stays() {
        let along = line(Point3::ZERO, Point3::X * 10.0);
        for across in [Point3::Z * 10.0, Point3::X * -10.0, Point3::X * 1e-3] {
            let seam = line(Point3::ZERO, across);
            assert!(!crossing(&along, &seam, Point3::X * 5.0, 1e-5));
        }
        // the arc from (3.5, 0) to (0, 3.5) and its chord from the same start, run on
        let arc = Curve::from(create_arc(Point3::ZERO, 3.5, 0.0, 120.0).unwrap());
        let (a, z) = (Point3::X * 3.5, Point3::Y * 3.5);
        let chord = line(a, a + (z - a) * 2.0);
        assert!(!crossing(&chord, &arc, z, 1e-5) && !crossing(&arc, &chord, z, 1e-5));
    }

    /// Two lines 21 degrees apart that cross 2.7e-5 on. The one starts `h` over the other, which
    /// began before it: within the tolerance the crossing is their touch, past it it stays,
    /// whichever of the two is asked. The other line's stretch alone is within 0.93 `h`.
    #[test]
    fn both_stretches_begin_within_the_tolerance() {
        let (cos, tan) = (0.932_324, 0.387_874);
        for (h, touch) in [(0.9e-5, true), (1.047e-5, false)] {
            let start = Point3::Y * h;
            let down = line(start, start + Point3::new(1.0, -tan, 0.0) * cos);
            let level = line(Point3::X * -1e-5, Point3::X);
            let met = Point3::X * (h / tan);
            assert_eq!(crossing(&down, &level, met, 2e-5), touch, "{h:e}");
            assert_eq!(crossing(&level, &down, met, 2e-5), touch, "{h:e}");
        }
    }

    /// Two edges that lie on each other over a stretch share it: it is no touch.
    #[test]
    fn a_shared_stretch_is_no_touch() {
        let k = Kernel::default();
        let (long, short) = (
            line(Point3::ZERO, Point3::X * 10.0),
            line(Point3::ZERO, Point3::X * 20.0),
        );
        let sides = [&long, &short].map(|c| (c, c.natural_interval()));
        let at = |x: f64| {
            sides.each_ref().map(|(c, ivl)| {
                let least = SolverOperation::Minimize;
                c.drop_point(&k, ivl, Point3::X * x, None, 1e-5, None, least)
                    .unwrap()
                    .parameter
            })
        };
        let sides = sides.each_ref().map(|(c, ivl)| (*c, ivl));
        assert!(!only_touch(&k, sides, at(0.0), at(5.0), 1e-5).unwrap());
    }
}
