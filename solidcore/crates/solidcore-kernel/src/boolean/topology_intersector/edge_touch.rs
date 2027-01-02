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
//! - the two curves have ends within the tolerance of each other, or of their vertices, and the
//!   place is inside both;
//! - their distance there is the one their positions, tangents and curvatures at that end
//!   predict, and at least half as much as the ends' distance comes from the curvatures;
//! - for a crossing, the distance those predict on the way is nowhere beyond the tolerance
//!   (over a stretch, the solve has found that).
//!
//! A point the solve gives on a face, not on its edge, is dropped as well where the curve is still
//! within the tolerance of that edge all the way from the end, or, having dipped through it,
//! leaves the tolerance band of the face there as in the section above.
//!
//! Where one edge begins a little further along than the other (solidcraft#40621), their ends'
//! distance is no gap between them: a touch found on a fitted curve can lie off the other edge's
//! end along both of them by far more than the fit's error. Such ends are shared where they lie
//! within their vertices' tolerances of each other, and the two edges are also compared from where
//! both have begun.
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
                    && crosses_an_edge(k, b, f, side, reach, end, tolerance)?
                {
                    solution.end = solution.start;
                    solution.solution_type = SolutionType::SingleValue;
                } else if at_an_end(k, side, end, tolerance)?
                    && crosses_an_edge(k, b, f, side, reach, start, tolerance)?
                {
                    solution.start = solution.end;
                    solution.solution_type = SolutionType::SingleValue;
                }
            }
            (SolutionType::SingleValue, Some((b, EntityRef::Edge(e)))) => {
                let at = solution.start.param(0)?;
                if beside_a_shared_end(k, b, e, side, reach, at, None, tolerance)? {
                    index -= 1;
                    solutions.remove_at(index, 1);
                }
            }
            (SolutionType::SingleValue, Some((b, EntityRef::Face(f)))) => {
                let (at, gap) = (solution.start.param(0)?, solution.start.solution_value);
                if beside_a_touch(k, b, f, side, reach, at, gap, tolerance)? {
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
    Ok(parting(k, sides, touch, stops, tolerance, tolerance)?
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
    reach: [f64; 2],
    at: f64,
    tolerance: f64,
) -> Result<bool> {
    for e in face_edges(b, f, None, false, None)? {
        if beside_a_shared_end(k, b, e, side, reach, at, None, tolerance)? {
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
    reach: [f64; 2],
    at: f64,
    gap: f64,
    tolerance: f64,
) -> Result<bool> {
    for e in face_edges(b, f, None, false, None)? {
        if beside_a_shared_end(k, b, e, side, reach, at, Some(gap), tolerance)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the point of `side`'s curve at `at` belongs to the end the curve shares with the
/// edge `e` (module docs): the curve crosses the edge there, not having parted from it since
/// that end (`reach` holds the tolerances of the curve's vertices); or, where the point is `gap`
/// from a face at `e`, the curve has stayed within the tolerance of the edge up to there, or
/// leaves the face's tolerance band there, as far from the face as from the edge (at least half as
/// far: the face may bend toward the curve).
fn beside_a_shared_end(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    side: (&Curve, &Extent1d),
    reach: [f64; 2],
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
    let drop = |(curve, over): (&Curve, &Extent1d), point: Point3| {
        let least = SolverOperation::Minimize;
        curve.drop_point(k, over, point, None, tolerance, None, least)
    };
    let (first, last) = edge::start_end_vertices(b, e)?;
    let mut far_ends = Vec::new();
    for (u, vertex) in [(edge.interval.min(), first), (edge.interval.max(), last)] {
        let own = match vertex {
            Some(v) => b.vertex(v)?.tolerance,
            None => 0.0,
        };
        far_ends.push((u, other.evaluate_point(k, u)?, own));
    }
    for (t, reach) in [interval.min(), interval.max()].into_iter().zip(reach) {
        let end = curve.evaluate_point(k, t)?;
        if end.distance(point) <= tolerance {
            return Ok(false); // the end itself
        }
        for &(u, far, own) in &far_ends {
            let apart = end.distance(far);
            let reach = tolerance.max(reach).max(own);
            let mut touches = Vec::new();
            if apart <= tolerance {
                touches.push([t, u]);
            }
            if apart > LEAST_BEND * tolerance && apart <= reach {
                // (where a drop fails, the two are not seen to begin together)
                match (drop(sides[0], far), drop(sides[1], end)) {
                    (Err(e), _) | (_, Err(e)) if e.is_unported_or_cancelled() => return Err(e),
                    (Ok(a), Ok(b)) if a.success && b.success => {
                        touches.push([a.parameter, b.parameter]);
                    }
                    _ => {}
                }
            }
            if touches.is_empty() {
                continue;
            }
            let dropped = drop(sides[1], point)?;
            let stops = [at, dropped.parameter];
            for touch in touches {
                if crosses_beside_a_touch(k, sides, touch, stops, reach, tolerance)?
                    || gap.is_some_and(|gap| 2.0 * gap >= dropped.distance)
                        && only_touch(k, sides, touch, stops, tolerance)?
                {
                    return Ok(true);
                }
                let (Some(gap), Some(way)) =
                    (gap, parting(k, sides, touch, stops, reach, tolerance)?)
                else {
                    continue;
                };
                let leaves = 2.0 * gap >= dropped.distance && 2.0 * way.bent >= way.apart;
                if way.bends_back(tolerance) && (leaves || way.within(tolerance)) {
                    return Ok(true);
                }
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
    let Some(p) = parting(k, sides, touch, parted, tolerance, tolerance)? else {
        return Ok(false);
    };
    Ok(p.at_touch < PREDICTION_SLACK * p.apart
        && 2.0 * p.bent >= p.apart
        && (p.predicted - p.apart).abs() <= PREDICTION_SLACK * p.apart)
}

/// Whether two trimmed curves that share an end at the parameters `touch`, within `tolerance`,
/// cross at `crossing` without having left the tolerance of each other on the way (module docs).
/// `reach` is how far from those parameters the curves' own ends may lie.
fn crosses_beside_a_touch(
    k: &Kernel,
    sides: [(&Curve, &Extent1d); 2],
    touch: [f64; 2],
    crossing: [f64; 2],
    reach: f64,
    tolerance: f64,
) -> Result<bool> {
    let Some(p) = parting(k, sides, touch, crossing, reach, tolerance)? else {
        return Ok(false);
    };
    Ok(p.bends_back(tolerance)
        && p.apart <= PREDICTION_SLACK * p.at_touch.max(p.bent)
        && p.within(tolerance))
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

    /// Whether the curves are nowhere farther apart than `tolerance` between the two places.
    fn within(&self, tolerance: f64) -> bool {
        let ends = self.at_touch.max(self.apart);
        ends.max(self.midway).max(self.predicted) <= tolerance
    }
}

/// How two trimmed curves part between the parameters `touch`, within `reach` of an end of both,
/// and `stops`, inside both; `None` where that is not how the parameters lie.
fn parting(
    k: &Kernel,
    sides: [(&Curve, &Extent1d); 2],
    touch: [f64; 2],
    stops: [f64; 2],
    reach: f64,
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
        if ends.iter().all(|end| end.distance(point) > reach)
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
        crosses_beside_a_touch(k, sides, ends, [drop(0, at), drop(1, at)], TOL, TOL).unwrap()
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

    /// Whether the crossing of `source` with `target` near `met` belongs to the end they share, as
    /// the solve of a body with the edge `target` asks it. The vertices of `source` reach `reach`.
    fn belongs(source: &Curve, target: &Curve, met: Point3, reach: f64) -> bool {
        let mut k = Kernel::default();
        let interval = source.natural_interval();
        let least = SolverOperation::Minimize;
        let at = source
            .drop_point(&k, &interval, met, None, TOL, None, least)
            .unwrap();
        assert!(at.distance < 1e-9, "{}", at.distance);
        let b = create_wire(&mut k, std::slice::from_ref(target)).unwrap();
        let side = (source, &interval);
        let mut edges = b.edge_list().iter();
        edges.any(|&e| {
            beside_a_shared_end(&k, &b, e, side, [reach; 2], at.parameter, None, TOL).unwrap()
        })
    }

    /// solidcraft#40621: the foot of a post of radius 3.5 whose wall stands `out` past the line
    /// x = 0, tangent to it where both start: they cross once more at sqrt(7 out - out^2).
    /// Within the tolerance that crossing is the touch's, from the arc's side and from the
    /// line's, the line written as a spline or not, far from the origin too. Past it, it is a
    /// crossing of its own.
    #[test]
    fn a_crossing_within_a_touch_is_the_touch() {
        // the arc starts `ahead` of the line
        let crosses = |out: f64, ahead: f64, reach: f64, from: Point3| {
            let height = ahead + (7.0 * out - out * out).sqrt();
            let line = create_line_segment(from, from + Point3::Y * 20.0).unwrap();
            let line = Curve::from(line);
            let spline = Curve::from(line.b_spline_base().unwrap().clone());
            let centre = from + Point3::new(3.5 - out, ahead, 0.0);
            let arc = Curve::from(create_arc(centre, 3.5, 90.0, 180.0).unwrap());
            let met = from + Point3::Y * height;
            let [a, b, c] = [(&arc, &line), (&line, &arc), (&arc, &spline)]
                .map(|(source, target)| belongs(source, target, met, reach));
            assert!(a == b && b == c, "{out:e} {ahead:e}: {a} {b} {c}");
            a
        };
        let far = Point3::new(3e3, -2e3, 1e3);
        for out in [2e-6, 5e-6, 9e-6] {
            assert!(crosses(out, 0.0, TOL, Point3::ZERO) && crosses(out, 0.0, TOL, far));
            // where the arc starts 5e-5 before the line or after it, the vertices have to say so
            for ahead in [-5e-5, 5e-5] {
                assert!(crosses(out, ahead, 6e-5, Point3::ZERO), "{out:e} {ahead:e}");
                assert!(!crosses(out, ahead, TOL, Point3::ZERO), "{out:e} {ahead:e}");
            }
        }
        for out in [2e-5, 1e-3, 0.5] {
            assert!(!crosses(out, 0.0, TOL, Point3::ZERO), "{out:e}");
            // nor where the vertices reach that far: the edges part by more than the tolerance
            assert!(!crosses(out, 0.0, 2.0 * out, Point3::ZERO), "{out:e}");
        }
    }

    /// A curve that crosses another far from the end they share crosses it there, whether the
    /// other leaves that end square, back or short along the curve, or bends away from it and
    /// comes back.
    #[test]
    fn a_crossing_the_edges_part_before_stays() {
        let along = segment(Point3::ZERO, Point3::X * 10.0);
        for across in [Point3::Z * 10.0, Point3::X * -10.0, Point3::X * 1e-3] {
            let seam = segment(Point3::ZERO, across);
            assert!(!belongs(&along, &seam, Point3::X * 5.0, TOL));
        }
        // the arc from (3.5, 0) to (0, 3.5) and its chord from the same start, run on
        let arc = Curve::from(create_arc(Point3::ZERO, 3.5, 0.0, 120.0).unwrap());
        let (a, z) = (Point3::X * 3.5, Point3::Y * 3.5);
        let chord = segment(a, a + (z - a) * 2.0);
        assert!(!belongs(&chord, &arc, z, TOL) && !belongs(&arc, &chord, z, TOL));
    }

    /// Two lines 21 degrees apart that cross 2.8e-5 on, the one starting `h` over the other, which
    /// began before it: nothing bends them back, so that is a crossing of its own whichever of the
    /// two is asked, also where the vertices reach past both starts.
    #[test]
    fn lines_the_vertices_hold_together_cross() {
        let (cos, tan) = (0.932_324, 0.387_874);
        for h in [0.9e-5, 1.047e-5] {
            let start = Point3::Y * h;
            let down = segment(start, start + Point3::new(1.0, -tan, 0.0) * cos);
            let level = segment(Point3::X * -1e-5, Point3::X);
            let met = Point3::X * (h / tan);
            assert!(!belongs(&down, &level, met, 2e-5), "{h:e}");
            assert!(!belongs(&level, &down, met, 2e-5), "{h:e}");
        }
    }

    /// Two edges that lie on each other over a stretch share it: it is no touch.
    #[test]
    fn a_shared_stretch_is_no_touch() {
        let k = Kernel::default();
        let curves = [10.0, 20.0].map(|x| segment(Point3::ZERO, Point3::X * x));
        let sides = curves.each_ref().map(|c| (c, c.natural_interval()));
        let at = |x: f64| {
            sides.each_ref().map(|(c, ivl)| {
                let least = SolverOperation::Minimize;
                c.drop_point(&k, ivl, Point3::X * x, None, TOL, None, least)
                    .unwrap()
                    .parameter
            })
        };
        let sides = sides.each_ref().map(|(c, ivl)| (*c, ivl));
        assert!(!stays_a_touch(&k, sides, at(0.0), at(5.0), TOL).unwrap());
    }
}
