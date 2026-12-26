//! Parallel lines that take over from one another along their length: where walls beside a flat
//! mid-surface sheet meet its plane, a wall thicker over part of its length gives a line that
//! steps aside there. The stretch each wall runs, how far its line stands from another, where one
//! gives way to the next, and the strips that cut the sheet at those places. Also the feet of
//! walls standing on the two sides of a sheet, slightly out of line with one another.

use cad_values::{Loop2, Region2, Vec2};

use crate::vector::{add, cross, distance_along, dot, length_squared, scaled, sub};

/// Whether two unit directions lie along one line, either way round.
#[must_use]
pub fn same_direction(a: [f64; 3], b: [f64; 3]) -> bool {
    length_squared(cross(a, b)) <= 1e-18
}

/// Whether two directions point to the same side of the plane square to either.
#[must_use]
pub fn same_side(a: [f64; 3], b: [f64; 3]) -> bool {
    dot(a, b) > 0.0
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

/// The stretch `points` cover square to the line through `origin` in the unit direction `along`,
/// in a plane that holds the line and has the unit normal `normal`; `None` for no points.
#[must_use]
pub fn span_across_line(
    points: &[[f64; 3]],
    origin: [f64; 3],
    along: [f64; 3],
    normal: [f64; 3],
) -> Option<[f64; 2]> {
    span_on_line(points, origin, cross(normal, along))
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
    add(origin, scaled(along, distance_along(point, origin, along)))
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

/// The foot of a wall standing on a plane: a strip along one of several parallel lines.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Foot {
    /// Which side of the plane the wall stands on.
    pub front: bool,
    /// Where the strip starts and ends square to the lines ([`span_across_line`]).
    pub across: [f64; 2],
    /// Where it starts and ends along them ([`span_on_line`]).
    pub along: [f64; 2],
}

/// For each of `feet` (an index into them) the one that leads its group. Two feet on opposite
/// sides of the plane are in one group when they lie over each other or touch, within
/// `tolerance`: nothing between them is seen from both sides. So are feet joined through others.
/// The longest leads; of those as long within `tolerance` the widest (a narrower one may lie wholly
/// over it), then the first. A foot alone leads itself.
#[must_use]
pub fn leading_feet(feet: &[Foot], tolerance: f64) -> Vec<usize> {
    let met = |a: &Foot, b: &Foot| {
        a.front != b.front
            && spans_overlap(a.along, b.along, tolerance)
            && spans_overlap(a.across, b.across, -tolerance)
    };
    let length = |i: usize| feet.get(i).map_or(0.0, |f| f.along[1] - f.along[0]);
    let width = |i: usize| feet.get(i).map_or(0.0, |f| f.across[1] - f.across[0]);
    let mut leads: Vec<Option<usize>> = vec![None; feet.len()];
    for first in 0..feet.len() {
        if leads.get(first).is_some_and(Option::is_some) {
            continue;
        }
        let mut group = vec![first];
        let mut read = 0;
        while let Some(foot) = group.get(read).and_then(|i| feet.get(*i)) {
            for (i, other) in feet.iter().enumerate() {
                if met(foot, other) && !group.contains(&i) {
                    group.push(i);
                }
            }
            read += 1;
        }
        group.sort_unstable();
        let mut lead = first;
        for i in &group {
            let longer = length(*i) - length(lead);
            if longer > tolerance || (longer >= -tolerance && width(*i) > width(lead) + tolerance) {
                lead = *i;
            }
        }
        for i in group {
            if let Some(slot) = leads.get_mut(i) {
                *slot = Some(lead);
            }
        }
    }
    leads
        .into_iter()
        .enumerate()
        .map(|(i, lead)| lead.unwrap_or(i))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::Seg2Geom;

    const X: [f64; 3] = [1.0, 0.0, 0.0];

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
    fn feet_over_each_other_on_opposite_sides_follow_the_longest() {
        let foot = |front, x: f64, width: f64, height: f64| Foot {
            front,
            across: [x, x + width],
            along: [0.0, height],
        };
        // In front from -1 to 1, 12 high; behind from 0 to 2, 16 high: the higher one leads. As
        // high as each other, the first does.
        let pair = |h| [foot(true, -1.0, 2.0, 12.0), foot(false, 0.0, 2.0, h)];
        assert_eq!(leading_feet(&pair(16.0), 1e-4), vec![1, 1]);
        assert_eq!(leading_feet(&pair(12.0), 1e-4), vec![0, 0]);
        // As high, a foot wholly over a wider one follows it, whichever comes first.
        let within = [foot(true, 0.5, 1.0, 12.0), foot(false, 0.0, 3.0, 12.0)];
        assert_eq!(leading_feet(&within, 1e-4), vec![1, 1]);
        // Touching at x = 1 they follow one, a tenth apart each its own.
        let beside = |x| [foot(true, -1.0, 2.0, 12.0), foot(false, x, 2.0, 16.0)];
        assert_eq!(leading_feet(&beside(1.0), 1e-4), vec![1, 1]);
        assert_eq!(leading_feet(&beside(1.1), 1e-4), vec![0, 1]);
        // On one side of the plane, or one past the other's end along the lines: each its own.
        let mut apart = pair(16.0);
        apart[1].front = true;
        assert_eq!(leading_feet(&apart, 1e-4), vec![0, 1]);
        let mut above = pair(16.0);
        above[1].along = [12.0, 16.0];
        assert_eq!(leading_feet(&above, 1e-4), vec![0, 1]);
        // Three in a row, the first and last joined only through the middle one behind them.
        let row = [
            foot(true, -1.0, 2.0, 12.0),
            foot(true, 2.0, 2.0, 20.0),
            foot(false, 0.5, 2.0, 16.0),
        ];
        assert_eq!(leading_feet(&row, 1e-4), vec![1, 1, 1]);
        assert!(leading_feet(&[], 1e-4).is_empty());
        // Square to a line up through (1, 0, 0) in the plane y = 0: x from there, either way.
        let up = [0.0, 0.0, 1.0];
        let points = [[4.0, 0.0, 9.0], [2.0, 0.0, 3.0]];
        let across = span_across_line(&points, [1.0, 0.0, 0.0], up, [0.0, 1.0, 0.0]);
        assert_eq!(across, Some([1.0, 3.0]));
        assert!(same_side(up, [0.0, 0.6, 0.8]) && !same_side(up, [0.0, 0.0, -1.0]));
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
}
