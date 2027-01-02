//! Parallel lines that take over from one another along their length: where walls beside a flat
//! mid-surface sheet meet its plane, a wall thicker over part of its length gives a line that
//! steps aside there. The stretch each wall runs, how far its line stands from another, where one
//! gives way to the next, and the strips that cut the sheet at those places. And the other way
//! round: which parts of one side of a sheet run along the walls it meets ([`part_of_side`],
//! [`joined_parts`]).

use cad_values::{Loop2, Region2, Vec2};

use crate::vector::{
    add, cross, distance_along, length, length_and_unit, length_squared, scaled, sub, unit,
};

/// Whether two unit directions lie along one line, either way round.
#[must_use]
pub fn same_direction(a: [f64; 3], b: [f64; 3]) -> bool {
    length_squared(cross(a, b)) <= 1e-18
}

/// The point one `direction` on from `point`.
#[must_use]
pub fn ahead(point: [f64; 3], direction: [f64; 3]) -> [f64; 3] {
    add(point, direction)
}

/// The stretch `points` cover along the line through `origin` in the unit direction `along`,
/// as distances from `origin`; `None` for no points.
#[must_use]
pub fn span_on_line(points: &[[f64; 3]], origin: [f64; 3], along: [f64; 3]) -> Option<[f64; 2]> {
    points
        .iter()
        .map(|p| distance_along(*p, origin, along))
        .fold(None, |span, t| {
            let [lo, hi] = span.unwrap_or([t, t]);
            Some([lo.min(t), hi.max(t)])
        })
}

/// The part of `point - origin` square to the unit direction `along`: how far, and which way,
/// the line through `point` in that direction stands from the one through `origin`.
#[must_use]
pub fn offset_from_line(point: [f64; 3], origin: [f64; 3], along: [f64; 3]) -> [f64; 3] {
    let v = sub(point, origin);
    sub(v, scaled(along, distance_along(point, origin, along)))
}

/// The point of the line through `origin` in the unit direction `along` nearest `point`.
#[must_use]
pub fn nearest_on_line(point: [f64; 3], origin: [f64; 3], along: [f64; 3]) -> [f64; 3] {
    point_on_line(origin, along, distance_along(point, origin, along))
}

/// The point `distance` along the unit direction `along` from `origin`.
#[must_use]
pub fn point_on_line(origin: [f64; 3], along: [f64; 3], distance: f64) -> [f64; 3] {
    add(origin, scaled(along, distance))
}

/// Whether curves with the control points `points` run along one straight line, or stay at one
/// point: whether every control point is within `tolerance` of the line from the first to the one
/// farthest from it. A curve lies in the hull of its control points (a B-spline, or a rational one
/// of positive weights), and the points within a distance of a line are convex, so this holds for
/// all of each curve and not for samples of it. It is a proof: the rounding of the distances, some
/// units of the largest coordinate, counts against it, and `false` says only that it is not sure.
/// No points, or one that is not finite, is `false`.
#[must_use]
pub fn hulls_along_one_line(points: &[[f64; 3]], tolerance: f64) -> bool {
    let Some(&first) = points.first() else {
        return false;
    };
    if !points.iter().flatten().all(|x| x.is_finite()) {
        return false;
    }
    let largest = points.iter().map(|p| length(*p)).fold(0.0, f64::max);
    let allowed = tolerance - 64.0 * f64::EPSILON * largest;
    let away = |p: &[f64; 3]| length(sub(*p, first));
    let Some(far) = points
        .iter()
        .max_by(|a, b| away(a).total_cmp(&away(b)))
        .filter(|p| away(p) > allowed)
    else {
        return allowed >= 0.0;
    };
    let Some(along) = unit(sub(*far, first)) else {
        return false;
    };
    points
        .iter()
        .all(|p| length(offset_from_line(*p, first, along)) <= allowed)
}

/// Whether a point moved along a line from `from` to `to` starts on one of `cuts` or passes one,
/// each within `tolerance`. Ending on a cut is not passing it, and a point that moves no more
/// than `tolerance` passes none.
#[must_use]
pub fn cut_in_the_way(from: f64, to: f64, cuts: &[f64], tolerance: f64) -> bool {
    let length = (to - from).abs();
    length > tolerance
        && cuts.iter().any(|cut| {
            let gone = if to > from { cut - from } else { from - cut };
            gone >= -tolerance && gone < length - tolerance
        })
}

/// Whether two stretches share more than `tolerance` of their length.
#[must_use]
pub fn spans_overlap(a: [f64; 2], b: [f64; 2], tolerance: f64) -> bool {
    a[1].min(b[1]) - a[0].max(b[0]) > tolerance
}

/// A stretch of one of several parallel lines.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stretch {
    /// Where it starts and ends along the lines.
    pub span: [f64; 2],
    /// Where its line stands, square to them ([`offset_from_line`]).
    pub offset: [f64; 3],
}

/// Where, along the lines, one line gives way to another: halfway between the end of the stretch
/// reaching farthest so far and the start of the next one on another line (more than
/// `tolerance` off), the stretches taken in the order they start. Empty when all are on one
/// line. `None` when a stretch on another line starts more than `tolerance` before that end:
/// the two run side by side, and neither gives way.
#[must_use]
pub fn line_changes(stretches: &[Stretch], tolerance: f64) -> Option<Vec<f64>> {
    let mut sorted = stretches.to_vec();
    sorted.sort_by(|a, b| {
        a.span[0]
            .total_cmp(&b.span[0])
            .then(a.span[1].total_cmp(&b.span[1]))
    });
    let mut changes = Vec::new();
    // The stretch reaching farthest so far.
    let mut last: Option<Stretch> = None;
    for next in sorted {
        if let Some(held) = last
            && length_squared(sub(next.offset, held.offset)) > tolerance * tolerance
        {
            if next.span[0] < held.span[1] - tolerance {
                return None;
            }
            changes.push((held.span[1] + next.span[0]) * 0.5);
        }
        if last.is_none_or(|held| next.span[1] > held.span[1]) {
            last = Some(next);
        }
    }
    Some(changes)
}

/// Strips of a plane between the `cuts`, which are distances from `origin` toward `toward` (one
/// unit from it): each runs `far` to either side of that line, and the first and last reach `far`
/// past the outer cuts. None for no cuts.
#[must_use]
pub fn cut_strips(origin: Vec2, toward: Vec2, cuts: &[f64], far: f64) -> Vec<Region2> {
    let (Some(first), Some(last)) = (cuts.first(), cuts.last()) else {
        return Vec::new();
    };
    let (u, v) = (toward.x - origin.x, toward.y - origin.y);
    let at = |t: f64, s: f64| Vec2::new(origin.x + u * t - v * s, origin.y + v * t + u * s);
    let mut marks = vec![first - far];
    marks.extend_from_slice(cuts);
    marks.push(last + far);
    marks
        .iter()
        .zip(marks.iter().skip(1))
        .map(|(a, b)| Region2 {
            outer: Loop2::polygon(&[at(*a, -far), at(*b, -far), at(*b, far), at(*a, far)]),
            holes: Vec::new(),
        })
        .collect()
}

/// The part of a side that runs along an edge on the same line ([`part_of_side`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    /// Where it starts and ends, from the side's first corner.
    pub span: [f64; 2],
    /// Which of the edge's two ends it starts and ends at; `None` where it runs to the side's
    /// own end.
    pub ends: [Option<usize>; 2],
}

impl Part {
    /// Whether the edge runs along the whole side.
    #[must_use]
    pub fn is_whole(&self) -> bool {
        self.ends == [None, None]
    }
}

/// The part of `side` that runs along `edge`, the two on one line, whichever way each runs. An
/// edge that ends within `tolerance` of the side's end, or past it, runs to that end. `None` for
/// a part no longer than `tolerance`.
#[must_use]
pub fn part_of_side(side: [[f64; 3]; 2], edge: [[f64; 3]; 2], tolerance: f64) -> Option<Part> {
    let (length, along) = length_and_unit(sub(side[1], side[0]))?;
    let [t0, t1] = edge.map(|p| distance_along(p, side[0], along));
    let ((lo, first), (hi, second)) = if t0 <= t1 {
        ((t0, 0), (t1, 1))
    } else {
        ((t1, 1), (t0, 0))
    };
    let (starts, stops) = (lo > tolerance, hi < length - tolerance);
    let span = [
        if starts { lo } else { 0.0 },
        if stops { hi } else { length },
    ];
    (span[1] - span[0] > tolerance).then_some(Part {
        span,
        ends: [starts.then_some(first), stops.then_some(second)],
    })
}

/// Parts of a side that together leave no gap ([`joined_parts`]), by their indices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JoinedParts {
    /// The part they start at.
    pub first: usize,
    /// The part they end at.
    pub last: usize,
}

/// The `parts` of one side, each with where the line it goes to stands from a common one
/// ([`offset_from_line`]), put together where one starts within `tolerance` of another's end or
/// before it, in order along the side. `None` when two that touch go to lines more than
/// `tolerance` apart: the side is asked onto both there.
#[must_use]
pub fn joined_parts(parts: &[(Part, [f64; 3])], tolerance: f64) -> Option<Vec<JoinedParts>> {
    let mut sorted: Vec<(usize, Part, [f64; 3])> = parts
        .iter()
        .enumerate()
        .map(|(i, (part, offset))| (i, *part, *offset))
        .collect();
    sorted.sort_by(|a, b| a.1.span[0].total_cmp(&b.1.span[0]).then(a.0.cmp(&b.0)));
    let mut out: Vec<JoinedParts> = Vec::new();
    // Where the parts put together so far end, and where their line stands.
    let mut held: Option<(f64, [f64; 3])> = None;
    for (i, part, offset) in sorted {
        match (held, out.last_mut()) {
            (Some((end, line)), Some(joined)) if part.span[0] <= end + tolerance => {
                if length_squared(sub(offset, line)) > tolerance * tolerance {
                    return None;
                }
                if part.span[1] > end {
                    joined.last = i;
                    held = Some((part.span[1], line));
                }
            }
            _ => {
                out.push(JoinedParts { first: i, last: i });
                held = Some((part.span[1], offset));
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::Seg2Geom;

    const X: [f64; 3] = [1.0, 0.0, 0.0];

    /// Control points within the tolerance of one line, or of one point, and the same with one a
    /// little further off; far from the origin the rounding of the distances counts against it.
    #[test]
    fn curves_along_one_line_are_told_from_those_beside_it() {
        let tol = 1e-5;
        // Out along (3, 4, 0) and back, the middle one aside along z.
        let bent = |aside: f64| [[0.0; 3], [3.0, 4.0, aside], [6.0, 8.0, 0.0], [0.0; 3]];
        assert!(hulls_along_one_line(&bent(0.0), tol));
        assert!(hulls_along_one_line(&bent(0.999 * tol), tol));
        assert!(!hulls_along_one_line(&bent(1.001 * tol), tol));
        // All within the tolerance of the first point: no direction to measure.
        let small = |size: f64| [[7.0, 0.0, 0.0], [7.0, size, 0.0], [7.0, 0.0, size]];
        assert!(hulls_along_one_line(&small(0.9 * tol), tol));
        assert!(hulls_along_one_line(&[[7.0; 3]; 2], tol));
        // A right angle with sides of 3 tolerances: one end is 3 off the other side's line.
        assert!(!hulls_along_one_line(&small(3.0 * tol), tol));
        // 2²⁰ out, 64 units of rounding are 1.5e-8: enough to doubt 0.999 of the tolerance, not
        // half of it.
        let out = 1_048_576.0;
        let far = |aside: f64| {
            [
                [out, 0.0, 0.0],
                [out + 5.0, 0.0, aside],
                [out + 9.0, 0.0, 0.0],
            ]
        };
        assert!(hulls_along_one_line(&far(0.5 * tol), tol));
        assert!(!hulls_along_one_line(&far(0.999 * tol), tol));
        assert!(!hulls_along_one_line(&[], tol));
        assert!(!hulls_along_one_line(&[[f64::NAN, 0.0, 0.0]], tol));
    }

    fn stretch(from: f64, to: f64, aside: f64) -> Stretch {
        Stretch {
            span: [from, to],
            offset: [0.0, aside, 0.0],
        }
    }

    #[test]
    fn lines_change_between_stretches_on_different_ones() {
        // A wall on one line from 0 to 40 and 80 to 120, and 3.5 aside from 40 to 80.
        let wall = [
            stretch(80.0, 120.0, 0.0),
            stretch(0.0, 40.0, 0.0),
            stretch(40.0, 80.0, 3.5),
        ];
        assert_eq!(line_changes(&wall, 1e-4), Some(vec![40.0, 80.0]));
        // A gap from 30 to 50: the change is halfway across it, at 40.
        let apart = [stretch(0.0, 30.0, 0.0), stretch(50.0, 80.0, 3.5)];
        assert_eq!(line_changes(&apart, 1e-4), Some(vec![40.0]));
        // One line, overlapping or not: no change.
        let one = [stretch(0.0, 50.0, 1.0), stretch(40.0, 80.0, 1.0)];
        assert_eq!(line_changes(&one, 1e-4), Some(Vec::new()));
        // Side by side from 40 to 50 on two lines: neither gives way.
        let beside = [stretch(0.0, 50.0, 0.0), stretch(40.0, 80.0, 3.5)];
        assert_eq!(line_changes(&beside, 1e-4), None);
    }

    #[test]
    fn a_stretch_and_an_offset_are_read_along_and_across_the_line() {
        let points = [[10.0, 5.0, 0.0], [4.0, 9.0, 0.0], [7.0, 0.0, 2.0]];
        assert_eq!(span_on_line(&points, [1.0, 0.0, 0.0], X), Some([3.0, 9.0]));
        assert_eq!(span_on_line(&[], [0.0; 3], X), None);
        let off = offset_from_line([7.0, 3.5, 2.0], [1.0, 0.0, 2.0], X);
        assert_eq!(off, [0.0, 3.5, 0.0]);
        assert!(same_direction(X, [-1.0, 0.0, 0.0]));
        assert!(!same_direction(X, [0.0, 1.0, 0.0]));
        assert_eq!(ahead([1.0, 2.0, 3.0], X), [2.0, 2.0, 3.0]);
        assert!(spans_overlap([0.0, 41.0], [40.0, 80.0], 1e-4));
        assert!(!spans_overlap([0.0, 40.0], [40.0, 80.0], 1e-4));
    }

    #[test]
    fn a_move_passes_a_cut_it_starts_on_or_crosses_not_one_it_ends_on() {
        // A cut at 60. A rib from 59 to 62 is halfway at 60.5: its side at 59 passes the cut, the
        // one at 62 stops short of it.
        let passes = |from, to| cut_in_the_way(from, to, &[20.0, 60.0], 1e-4);
        assert!(passes(59.0, 60.5));
        assert!(!passes(62.0, 60.5));
        // A rib from 60 to 63, and one from 57 to 60: the side on the cut leaves it.
        assert!(passes(60.0, 61.5) && passes(60.0, 58.5));
        // A rib from 58.5 to 61.5: both sides end on the cut.
        assert!(!passes(58.5, 60.0) && !passes(61.5, 60.0));
        // A side that does not move along the cuts' line, on a cut or not.
        assert!(!passes(60.0, 60.0) && !passes(30.0, 30.0));
        assert_eq!(
            nearest_on_line([7.0, 3.5, 2.0], [1.0, 0.0, 0.0], X),
            [7.0, 0.0, 0.0]
        );
    }

    #[test]
    fn strips_run_either_side_of_the_line_between_the_cuts() {
        // Along +y from (2, 0), cut 4 along, 10 to either side: y from -6 to 4 and 4 to 14.
        let strips = cut_strips(Vec2::new(2.0, 0.0), Vec2::new(2.0, 1.0), &[4.0], 10.0);
        let corners: Vec<Vec<Vec2>> = strips
            .iter()
            .map(|r| r.outer.segs.iter().map(Seg2Geom::start).collect())
            .collect();
        let box_of = |lo: f64, hi: f64| {
            vec![
                Vec2::new(12.0, lo),
                Vec2::new(12.0, hi),
                Vec2::new(-8.0, hi),
                Vec2::new(-8.0, lo),
            ]
        };
        assert_eq!(corners, vec![box_of(-6.0, 4.0), box_of(4.0, 14.0)]);
        assert!(cut_strips(Vec2::new(0.0, 0.0), Vec2::new(1.0, 0.0), &[], 10.0).is_empty());
    }

    #[test]
    fn a_point_on_a_line_is_its_distance_along_it() {
        let (origin, along) = ([1.0, 2.0, 3.0], [0.0, -1.0, 0.0]);
        let at = point_on_line(origin, along, 5.0);
        assert_eq!(at, [1.0, -3.0, 3.0]);
        assert_eq!(nearest_on_line([9.0, -3.0, 4.0], origin, along), at);
    }

    #[test]
    fn the_part_of_a_side_along_an_edge_says_which_ends_are_its_own() {
        let side = [[-10.0, 0.0, 4.0], [100.0, 0.0, 4.0]];
        let edge = |a: f64, b: f64| [[a, 0.0, 4.0], [b, 0.0, 4.0]];
        // A side 110 long over an edge from 0 to 90, given either way round.
        let part = part_of_side(side, edge(0.0, 90.0), 1e-6);
        assert_eq!(
            part,
            Some(Part {
                span: [10.0, 100.0],
                ends: [Some(0), Some(1)]
            })
        );
        let part = part_of_side(side, edge(90.0, 0.0), 1e-6);
        assert_eq!(part.map(|p| p.ends), Some([Some(1), Some(0)]));
        // One that reaches the side's end, one past both, and one that only touches it.
        let part = part_of_side(side, edge(-10.0, 90.0), 1e-6);
        assert_eq!(part.map(|p| p.ends), Some([None, Some(1)]));
        assert!(part_of_side(side, edge(-20.0, 120.0), 1e-6).is_some_and(|p| p.is_whole()));
        assert_eq!(part_of_side(side, edge(100.0, 120.0), 1e-6), None);
        assert_eq!(part_of_side([[0.0; 3]; 2], edge(0.0, 1.0), 1e-6), None);
    }

    #[test]
    fn parts_that_touch_are_one_and_on_two_lines_they_are_refused() {
        let part = |a: f64, b: f64| Part {
            span: [a, b],
            ends: [Some(0), Some(1)],
        };
        let (low, lower) = ([0.0, 0.0, -2.0], [0.0, 0.0, -3.0]);
        // 40..90 and 0..50 overlap, 100..110 stands apart, 10..20 lies inside the second.
        let parts = [
            (part(40.0, 90.0), low),
            (part(0.0, 50.0), low),
            (part(100.0, 110.0), lower),
            (part(10.0, 20.0), low),
        ];
        let joined = |first, last| JoinedParts { first, last };
        assert_eq!(
            joined_parts(&parts, 1e-6),
            Some(vec![joined(1, 0), joined(2, 2)])
        );
        let clash = [(part(0.0, 50.0), low), (part(50.0, 90.0), lower)];
        assert_eq!(joined_parts(&clash, 1e-6), None);
        assert_eq!(joined_parts(&[], 1e-6), Some(Vec::new()));
    }
}
