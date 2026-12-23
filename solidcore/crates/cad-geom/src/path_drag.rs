//! Moving one point of a path of straight legs while the legs keep their directions: a pipe or
//! cable route edited by dragging one of its corners.

use cad_values::Vec3;

use crate::vec_geom::{EPS, Vec3Geom as _};

/// The least squared sine of the angle between two legs for a point to slide along the second one
/// (about 10 degrees): between legs nearer to one line, the slide would be many times the move.
const LEAST_TURN_SQ: f64 = 0.03;

/// The point a whole number of `step`s from `anchor` towards `at`, nearest `at`; `None` when that
/// is `anchor` itself, or is no point.
#[must_use]
pub fn whole_steps_from(anchor: Vec3, at: Vec3, step: f64) -> Option<Vec3> {
    let along = at - anchor;
    let length = along.len();
    let steps = (length / step).round();
    (steps.is_finite() && steps != 0.0).then(|| anchor + along * (steps * step / length))
}

/// The path `points` with its point `index` moved to `to`, the others following so that the legs
/// keep their directions. `closed` joins the last point to the first (which is not repeated).
///
/// From the moved point outwards, on both sides, each next point takes the move that keeps the leg
/// before it in its direction, sliding along the leg after it where it can; the walk ends where
/// nothing is left to take. So a corner pulled square to its plane lifts the whole run between two
/// risers, and a corner pulled in its plane changes only the corners next to it. A point `held`
/// stays where it is, and the leg to it turns. A closed path that cannot keep its directions this
/// way moves as a whole, when none of its points is held.
#[must_use]
pub fn drag_point(
    points: &[Vec3],
    held: &[bool],
    closed: bool,
    index: usize,
    to: Vec3,
) -> Vec<Vec3> {
    let mut path = points.to_vec();
    let Some(&from) = points.get(index) else {
        return path;
    };
    let count = points.len();
    let is_held = |i: usize| held.get(i).copied().unwrap_or(false);
    let next = |i: usize, forward: bool| match (forward, i) {
        (true, i) if i + 1 < count => Some(i + 1),
        (true, _) => closed.then_some(0),
        (false, 0) => closed.then_some(count - 1),
        (false, i) => Some(i - 1),
    };
    let mut moves: Vec<Option<Vec3>> = vec![None; count];
    if let Some(own) = moves.get_mut(index) {
        *own = Some(to - from);
    }
    // One step of each side in turn, so a closed path's sides meet opposite the moved point.
    let mut sides = [(true, Some(index)), (false, Some(index))];
    while sides.iter().any(|(_, at)| at.is_some()) {
        for (forward, at) in &mut sides {
            let Some(a) = *at else { continue };
            *at = next(a, *forward).filter(|&b| !is_held(b)).and_then(|b| {
                let by = moves.get(a).copied().flatten()?;
                let place = points.get(b).filter(|_| moves.get(b) == Some(&None))?;
                let after = next(b, *forward).and_then(|c| {
                    let moved = moves.get(c).copied().flatten().unwrap_or(Vec3::ZERO);
                    Some((*points.get(c)? - *place, moved))
                });
                let taken = following_move(*place - *points.get(a)?, after, by)?;
                *moves.get_mut(b)? = Some(taken);
                Some(b)
            });
        }
    }
    for (point, by) in path.iter_mut().zip(&moves) {
        if let Some(by) = by {
            *point += *by;
        }
    }
    if let Some(point) = path.get_mut(index) {
        *point = to;
    }
    if closed && !(0..count).any(is_held) && turned(points, &path) {
        return points.iter().map(|p| *p + (to - from)).collect();
    }
    path
}

/// The move of a point whose leg before it is `before`, when the point at the other end of that leg
/// moves `by`. `after` is the leg after it and the move its far end already has. `None` when the
/// point stays: `by` is along `before`, or `before` has no direction to keep.
fn following_move(before: Vec3, after: Option<(Vec3, Vec3)>, by: Vec3) -> Option<Vec3> {
    let len2 = before.len2();
    if before.len() <= EPS {
        return None;
    }
    let square = by - before * (before.dot(by) / len2);
    if square.len() <= EPS {
        return None;
    }
    // Any `by + before * s` keeps the leg before. Of those, the one that leaves the least of the
    // move across the leg after.
    let slide = after.and_then(|(leg, moved)| {
        let along = leg.normalized()?;
        let across = |v: Vec3| v - along * along.dot(v);
        let turn = across(before);
        (turn.len2() > LEAST_TURN_SQ * len2)
            .then(|| by - before * (across(by - moved).dot(turn) / turn.len2()))
    });
    Some(slide.unwrap_or(square))
}

/// Whether a leg of the closed path `old` has another direction in `new`.
fn turned(old: &[Vec3], new: &[Vec3]) -> bool {
    let legs = |path: &[Vec3]| -> Vec<Vec3> {
        path.iter()
            .zip(path.iter().cycle().skip(1))
            .map(|(a, b)| *b - *a)
            .collect()
    };
    legs(old)
        .iter()
        .zip(legs(new))
        .any(|(a, b)| a.cross(b).len() > EPS + 1e-9 * a.len() * b.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn at(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    fn close(a: &[Vec3], b: &[Vec3]) {
        assert_eq!(a.len(), b.len());
        assert!(
            a.iter().zip(b).all(|(a, b)| a.dist(*b) < 1e-9),
            "{a:?} is not {b:?}"
        );
    }

    #[test]
    fn steps_are_whole_and_never_none() {
        let from = at(1.0, 2.0, 3.0);
        assert_eq!(
            whole_steps_from(from, at(504.0, 2.0, 3.0), 10.0),
            Some(at(501.0, 2.0, 3.0))
        );
        assert_eq!(whole_steps_from(from, at(5.0, 2.0, 3.0), 10.0), None);
        assert_eq!(whole_steps_from(from, from, 10.0), None);
        assert_eq!(whole_steps_from(from, at(5.0, 2.0, 3.0), 0.0), None);
    }

    #[test]
    fn a_corner_pulled_up_lifts_the_run_between_two_risers() {
        let path = [
            at(0.0, 0.0, 0.0),
            at(0.0, 0.0, 5.0),
            at(8.0, 0.0, 5.0),
            at(8.0, 9.0, 5.0),
            at(8.0, 9.0, 0.0),
        ];
        let held = [true, false, false, false, true];
        let up = [
            path[0],
            at(0.0, 0.0, 7.0),
            at(8.0, 0.0, 7.0),
            at(8.0, 9.0, 7.0),
            path[4],
        ];
        for corner in 1..4 {
            close(&drag_point(&path, &held, false, corner, up[corner]), &up);
        }
    }

    #[test]
    fn a_held_point_stays_and_a_missing_one_changes_nothing() {
        let path = [at(0.0, 0.0, 0.0), at(5.0, 0.0, 0.0), at(5.0, 5.0, 0.0)];
        let end = at(5.0, 5.0, 3.0);
        close(
            &drag_point(&path, &[true, true, false], false, 2, end),
            &[path[0], path[1], end],
        );
        close(&drag_point(&path, &[false; 3], false, 9, end), &path);
    }

    /// The legs of a loop that is not square, one of a skew one, and a move out of its plane too.
    #[test]
    fn a_loop_keeps_the_directions_of_all_its_legs() {
        let triangle = [at(0.0, 0.0, 0.0), at(4.0, 0.0, 0.0), at(2.0, 3.0, 0.0)];
        let square = [
            at(0.0, 0.0, 0.0),
            at(4.0, 0.0, 0.0),
            at(4.0, 4.0, 0.0),
            at(0.0, 4.0, 0.0),
        ];
        let house = [
            at(0.0, 0.0, 0.0),
            at(6.0, 0.0, 0.0),
            at(7.0, 4.0, 0.0),
            at(3.0, 6.0, 0.0),
            at(-1.0, 4.0, 0.0),
        ];
        let skew = [
            at(0.0, 0.0, 0.0),
            at(4.0, 0.0, 1.0),
            at(5.0, 3.0, 0.0),
            at(1.0, 4.0, 2.0),
        ];
        for path in [&triangle[..], &square, &house, &skew] {
            for index in 0..path.len() {
                for by in [
                    at(0.0, 1.0, 0.0),
                    at(1.0, 0.5, 0.0),
                    at(0.0, 0.0, 2.0),
                    at(0.5, 1.0, 2.0),
                ] {
                    let to = path[index] + by;
                    let moved = drag_point(path, &vec![false; path.len()], true, index, to);
                    assert!(moved[index].dist(to) < 1e-9);
                    assert!(!turned(path, &moved), "{path:?} {index} {by:?}: {moved:?}");
                }
            }
        }
        // In its plane, only the corners next to the dragged one change.
        let wider = drag_point(&square, &[false; 4], true, 0, at(-2.0, -1.0, 0.0));
        close(
            &wider,
            &[
                at(-2.0, -1.0, 0.0),
                at(4.0, -1.0, 0.0),
                square[2],
                at(-2.0, 4.0, 0.0),
            ],
        );
    }
}
