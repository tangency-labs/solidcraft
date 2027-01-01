//! Where a dimension drawn over the model puts its marks: the line in the model, and its handle
//! and grips on the screen. Points in the model are `[x, y, z]`; points on the screen `[x, y]`.

use cad_values::Vec2;

use crate::polyline::point_segment_distance;
use crate::vec_geom::Vec2Geom;
use crate::vector::{EFF_ZERO_SQ, cross, dot, non_negative_sqrt, scaled, sub, unit};

/// The unit direction from `inner` out to `outer`, across the plane whose normal is `normal`
/// (unit): the way a dimension line stands off a profile. `None` when the two are one point
/// across that plane.
#[must_use]
pub fn outward(inner: [f64; 3], outer: [f64; 3], normal: [f64; 3]) -> Option<[f64; 3]> {
    let out = sub(outer, inner);
    unit(sub(out, scaled(normal, dot(out, normal))))
}

/// The unit direction, square to `axis` (unit), to the outline of a round solid about that axis
/// as it is seen along `sight` (unit): where the arrow of its diameter stands. Of the outline's
/// two sides it is the one toward `toward`. Seen along the axis the whole rim is the outline, and
/// the direction is `toward` itself, across the axis. `None` when that lies along the axis too, or
/// a value is not finite.
#[must_use]
pub fn outline_side(axis: [f64; 3], sight: [f64; 3], toward: [f64; 3]) -> Option<[f64; 3]> {
    let given = axis.iter().chain(&sight).chain(&toward);
    if !given.copied().all(f64::is_finite) {
        return None;
    }
    let across = cross(axis, sight);
    // Within a thousandth of a radian of the axis the side would spin with every small turn.
    let side = if dot(across, across) > 1e-6 {
        let side = unit(across)?;
        if dot(side, toward) < 0.0 {
            scaled(side, -1.0)
        } else {
            side
        }
    } else {
        outward([0.0; 3], toward, axis)?
    };
    side.iter().all(|c| c.is_finite()).then_some(side)
}

/// The distance between two screen points.
#[must_use]
pub fn screen_distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    let (x, y) = (b[0] - a[0], b[1] - a[1]);
    non_negative_sqrt(x * x + y * y)
}

/// `v` on the screen made unit; `None` for no length or a value that is not finite.
#[must_use]
pub fn screen_unit(v: [f64; 2]) -> Option<[f64; 2]> {
    let len_sq = v[0] * v[0] + v[1] * v[1];
    if !len_sq.is_finite() || len_sq < EFF_ZERO_SQ {
        return None;
    }
    let len = non_negative_sqrt(len_sq);
    Some([v[0] / len, v[1] / len])
}

/// The end of a dimension's handle on the screen: `end` when it lies at least `least` from
/// `start`, else `least` from `start` along `toward` (unit), so a short dimension still has a
/// handle to grab.
#[must_use]
pub fn handle_end(start: [f64; 2], end: [f64; 2], toward: [f64; 2], least: f64) -> [f64; 2] {
    if screen_distance(start, end) >= least {
        end
    } else {
        [start[0] + toward[0] * least, start[1] + toward[1] * least]
    }
}

/// The point `back` before `tip` against `toward` (unit): where an arrowhead at `tip` is grabbed,
/// or where its back lies.
#[must_use]
pub fn behind(tip: [f64; 2], toward: [f64; 2], back: f64) -> [f64; 2] {
    [tip[0] - toward[0] * back, tip[1] - toward[1] * back]
}

/// Of `points`, the one nearest `at` within `radius`, by its place in the list.
#[must_use]
pub fn nearest_within(
    points: impl IntoIterator<Item = [f64; 2]>,
    at: [f64; 2],
    radius: f64,
) -> Option<usize> {
    points
        .into_iter()
        .enumerate()
        .map(|(i, p)| (i, screen_distance(p, at)))
        .filter(|(_, d)| *d <= radius)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// Whether `crossing`, where two lines of an angle meet, lies on one of them. `ends` holds the
/// ends of the first line, then those of the second.
#[must_use]
pub fn crosses_on_a_line(crossing: Vec2, ends: [Vec2; 4]) -> bool {
    let [a0, a1, b0, b1] = ends;
    [(a0, a1), (b0, b1)]
        .into_iter()
        .any(|(p, q)| point_segment_distance(crossing, p, q) <= 1e-6 * p.dist(q))
}

/// Where a label at `at` beside two lines stands once their ends went from `was` to `now`: it
/// moves as the end that moved least, so it stays while one line turns and goes along when both
/// move.
#[must_use]
pub fn label_beside(at: Vec2, was: [Vec2; 4], now: [Vec2; 4]) -> Vec2 {
    let moves = was.into_iter().zip(now).map(|(was, now)| now - was);
    let least = moves.min_by(|p, q| p.len2().total_cmp(&q.len2()));
    at + least.unwrap_or(Vec2::ZERO)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_beside_two_lines_moves_as_the_end_that_moved_least() {
        let v = Vec2::new;
        let was = [v(0.0, 0.0), v(0.0, 60.0), v(20.0, 0.0), v(30.0, 60.0)];
        let at = v(8.0, -12.0);
        let turned = [was[0], was[1], was[2], v(21.0, 61.0)];
        assert_eq!(label_beside(at, was, turned), at, "one line turned");
        let along = was.map(|p| p + v(100.0, 7.0));
        assert_eq!(label_beside(at, was, along), v(108.0, -5.0));
    }

    #[test]
    fn a_crossing_is_on_a_line_only_within_its_ends() {
        let v = Vec2::new;
        let ends = [v(0.0, 0.0), v(0.0, 60.0), v(20.0, 0.0), v(30.0, 60.0)];
        assert!(!crosses_on_a_line(v(0.0, -120.0), ends));
        assert!(crosses_on_a_line(v(0.0, 0.0), ends), "an end is on it");
        assert!(crosses_on_a_line(v(25.0, 30.0), ends));
    }

    #[test]
    fn outward_drops_the_normal() {
        let out = outward([0.0; 3], [3.0, 0.0, 9.0], [0.0, 0.0, 1.0]);
        assert_eq!(out, Some([1.0, 0.0, 0.0]));
        assert_eq!(
            outward([0.0; 3], [0.0, 0.0, 5.0], [0.0, 0.0, 1.0]),
            None,
            "straight up: no way across"
        );
    }

    #[test]
    fn the_outline_side_is_square_to_the_axis_and_the_sight() {
        let (z, right) = ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        // Upright, seen from the front: the right side of the outline, whichever way it is seen.
        assert_eq!(outline_side(z, [0.0, 1.0, 0.0], right), Some(right));
        assert_eq!(outline_side(z, [0.0, -1.0, 0.0], right), Some(right));
        // Seen along the axis, or nearly: the asked direction, across the axis.
        assert_eq!(outline_side(z, [0.0, 0.0, -1.0], right), Some(right));
        assert_eq!(
            outline_side(z, [0.0, 1e-4, -1.0], [3.0, 0.0, 4.0]),
            Some(right)
        );
        // Tilted: square to both.
        let (axis, sight) = ([0.6, 0.0, 0.8], [0.0, 0.6, -0.8]);
        let side = outline_side(axis, sight, right).expect("a side");
        assert!(dot(side, axis).abs() < 1e-12 && dot(side, sight).abs() < 1e-12);
        assert!((dot(side, side) - 1.0).abs() < 1e-12 && side[0] > 0.0);
    }

    #[test]
    fn no_outline_side_without_a_direction() {
        let z = [0.0, 0.0, 1.0];
        assert_eq!(
            outline_side(z, z, z),
            None,
            "asked along the axis it is seen along"
        );
        // A value that is not finite gives no side, though the way asked for would.
        let right = [1.0, 0.0, 0.0];
        for bad in [f64::NAN, f64::INFINITY] {
            assert_eq!(outline_side(z, [bad, 0.0, 1.0], right), None);
            assert_eq!(outline_side(z, z, [1.0, bad, 0.0]), None);
            assert_eq!(outline_side([bad, 0.0, 1.0], z, right), None);
        }
    }

    #[test]
    fn a_short_handle_still_reaches_its_least_length() {
        assert_eq!(
            handle_end([0.0, 0.0], [0.0, 40.0], [0.0, 1.0], 30.0),
            [0.0, 40.0]
        );
        assert_eq!(
            handle_end([0.0, 0.0], [0.0, 10.0], [0.0, 1.0], 30.0),
            [0.0, 30.0]
        );
        assert_eq!(behind([0.0, 30.0], [0.0, 1.0], 9.0), [0.0, 21.0]);
    }

    #[test]
    fn the_nearest_grip_within_reach_is_taken() {
        let grips = [[0.0, 0.0], [10.0, 0.0], [4.0, 0.0]];
        assert_eq!(nearest_within(grips, [5.0, 0.0], 3.0), Some(2));
        assert_eq!(nearest_within(grips, [50.0, 0.0], 3.0), None);
        assert_eq!(screen_unit([3.0, 4.0]), Some([0.6, 0.8]));
        assert_eq!(screen_unit([0.0, 0.0]), None);
        assert!((screen_distance([0.0, 0.0], [3.0, 4.0]) - 5.0).abs() < 1e-12);
    }
}
