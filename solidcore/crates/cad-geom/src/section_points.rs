//! Points of a section in its own plane, by their coordinates: where a line stands at a height, which
//! way leads out of a corner, whether two points are one. Moved here unchanged from the code that
//! draws the sections, operation for operation, so its results are bit-identical. Differences and
//! middles of points are the operators of [`Vec2`].

use cad_values::Vec2;

use crate::det::DetMath;
use crate::vec_geom::Vec2Geom;

/// The corners of a polygon in the order that runs counter-clockwise, by the sign of the cross
/// products summed from the origin.
#[must_use]
pub fn counter_clockwise(mut points: Vec<Vec2>) -> Vec<Vec2> {
    let next = points.iter().cycle().skip(1);
    let area: f64 = points
        .iter()
        .zip(next)
        .map(|(a, b)| a.x * b.y - a.y * b.x)
        .sum();
    if area < 0.0 {
        points.reverse();
    }
    points
}

/// The signs that turn a section a quarter over, its heights across and its widths up: -1 across
/// where `right` stands lower than `left`, -1 up where `left` stands less far along x than `root`,
/// else 1.
#[must_use]
pub fn quarter_turn_signs(left: Vec2, right: Vec2, root: Vec2) -> [f64; 2] {
    [(right.y - left.y).signum(), (left.x - root.x).signum()]
}

/// How far `low` stands below `high`: negative where it stands above.
#[must_use]
pub fn drop_to(high: Vec2, low: Vec2) -> f64 {
    high.y - low.y
}

/// How far `to` stands along x from `from`: negative where it stands before it.
#[must_use]
pub fn right_of(from: Vec2, to: Vec2) -> f64 {
    to.x - from.x
}

/// How far apart in height `a` and `b` stand.
#[must_use]
pub fn height_between(a: Vec2, b: Vec2) -> f64 {
    (a.y - b.y).abs()
}

/// How far the line through `a` and `b` runs aside for each unit it climbs.
#[must_use]
pub fn aside_per_height(a: Vec2, b: Vec2) -> f64 {
    ((a.x - b.x) / (a.y - b.y)).abs()
}

/// The step from `from` to `to` as numbers in the section's plane, its third 0.
#[must_use]
pub fn step_to(from: Vec2, to: Vec2) -> [f64; 3] {
    [to.x - from.x, to.y - from.y, 0.0]
}

/// The unit way from `from` to `to`. `None` where they are one point.
#[must_use]
pub fn way_to(from: Vec2, to: Vec2) -> Option<Vec2> {
    (to - from).normalized()
}

/// How far `v` reaches along `way`, their dot product.
#[must_use]
pub fn leaning(v: Vec2, way: Vec2) -> f64 {
    v.x * way.x + v.y * way.y
}

/// How far `a` and `b` stand apart along x or along y, the larger.
#[must_use]
pub fn square_gap(a: Vec2, b: Vec2) -> f64 {
    (a.x - b.x).abs().max((a.y - b.y).abs())
}

/// Whether `p` and `q` stand no more than `tol` apart along x, and along y.
#[must_use]
pub fn near(p: Vec2, q: Vec2, tol: f64) -> bool {
    (p.x - q.x).abs() <= tol && (p.y - q.y).abs() <= tol
}

/// Whether `v` and `w` lie as far out from the y axis, on whichever side of it, and as high, each
/// within `tol`.
#[must_use]
pub fn same_mirrored(v: Vec2, w: Vec2, tol: f64) -> bool {
    (v.x.abs() - w.x.abs()).abs() <= tol && (v.y - w.y).abs() <= tol
}

/// The point at the height `y` on the line through `a` and `b`, which stand at two heights.
#[must_use]
pub fn line_at(a: Vec2, b: Vec2, y: f64) -> Vec2 {
    Vec2::new(a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y), y)
}

/// [`line_at`], the heights measured down from `a`: a zero comes out with the other sign.
#[must_use]
pub fn line_down_at(a: Vec2, b: Vec2, y: f64) -> Vec2 {
    Vec2::new(a.x + (b.x - a.x) * (a.y - y) / (a.y - b.y), y)
}

/// [`line_at`] by the share of the way from `a` to `b`, which can differ from it in the last bit:
/// code written with this form keeps it, so its results do not move.
#[must_use]
pub fn line_share_at(a: Vec2, b: Vec2, y: f64) -> Vec2 {
    let k = (y - a.y) / (b.y - a.y);
    Vec2::new(a.x + (b.x - a.x) * k, y)
}

/// Whether the line down from `a` to `b` passes `p`, `a` standing more than `slack` over it and `b` no more than `slack` over it.
#[must_use]
pub fn runs_down_past(a: Vec2, b: Vec2, p: Vec2, slack: f64) -> bool {
    a.y - p.y > slack && p.y - b.y > -slack && (line_share_at(a, b, p.y).x - p.x).abs() <= slack
}

/// How far along `step` from `from`, as a share of it, a point set in by `depth` along `inward`
/// stands at the height `level`.
#[must_use]
pub fn share_to_level(level: f64, from: Vec2, step: Vec2, inward: Vec2, depth: f64) -> f64 {
    (level - from.y - inward.y * depth) / step.y
}

/// The unit way out of the corner at the origin, square to the line from `a` to `b`, a point on each
/// of its sides.
#[must_use]
pub fn out_of_corner(a: Vec2, b: Vec2) -> Vec2 {
    let (x, y) = (b.y - a.y, a.x - b.x);
    let side = if x * a.x + y * a.y < 0.0 { -1.0 } else { 1.0 };
    let long = (x * x + y * y).sqrt() * side;
    Vec2::new(x / long, y / long)
}

/// [`out_of_corner`] by `hypot` and its reciprocal, which can differ from it in the last bit: code
/// written with this form keeps it, so its results do not move.
#[must_use]
pub fn out_by_reciprocal(a: Vec2, b: Vec2) -> Vec2 {
    let out = Vec2::new(a.y - b.y, b.x - a.x);
    let out = if out.x * a.x + out.y * a.y < 0.0 {
        Vec2::new(-out.x, -out.y)
    } else {
        out
    };
    out * (1.0 / out.x.det_hypot(out.y))
}

/// The unit way square to the line from `p` to `q` that leads off from `root`. `None` where `p` is
/// `q`.
#[must_use]
pub fn off_root(p: Vec2, q: Vec2, root: Vec2) -> Option<Vec2> {
    let out = (q - p).normalized()?.perp();
    Some(if (p - root).dot(out) < 0.0 {
        out * -1.0
    } else {
        out
    })
}

/// The point half way along x from `a` to `b`, below `a` by `share` of how far that is.
#[must_use]
pub fn below_middle(a: Vec2, b: Vec2, share: f64) -> Vec2 {
    Vec2::new((a.x + b.x) / 2.0, a.y - share * (b.x - a.x))
}

/// Where two sides of an outline that meet at `at` meet once each is moved out: the one before by
/// `s` along its unit way out `u`, the one after by `t` along `w`. `None` for two sides in one line.
#[must_use]
pub fn moved_corner(at: Vec2, (u, s): (Vec2, f64), (w, t): (Vec2, f64)) -> Option<Vec2> {
    let across = u.x * w.y - u.y * w.x;
    if across.abs() < 1e-6 {
        return None;
    }
    Some(Vec2::new(
        at.x + (s * w.y - t * u.y) / across,
        at.y + (t * u.x - s * w.x) / across,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    fn close(a: Vec2, b: Vec2) -> bool {
        near(a, b, 1e-12)
    }

    #[test]
    fn a_line_runs_down_past_a_point_on_it() {
        // from (0, 4) down to (2, 0): at the height 2 it stands at x = 1
        let past = |p: Vec2| runs_down_past(at(0.0, 4.0), at(2.0, 0.0), p, 0.01);
        assert!(past(at(1.0, 2.0)) && past(at(1.005, 2.0)) && past(at(2.0, 0.0)));
        assert!(!past(at(1.02, 2.0)), "beside it");
        assert!(!past(at(0.0, 4.0)), "at its upper end");
        assert!(!past(at(2.5, -1.0)), "under its lower end");
    }

    #[test]
    fn corners_are_put_counter_clockwise() {
        // 3 wide and 2 high, up first: the cross products are 0, -6, -6 and 0
        let [a, b, c, d] = [at(0.0, 0.0), at(0.0, 2.0), at(3.0, 2.0), at(3.0, 0.0)];
        assert_eq!(counter_clockwise(vec![a, b, c, d]), [d, c, b, a]);
        assert_eq!(counter_clockwise(vec![d, c, b, a]), [d, c, b, a]);
        assert!(counter_clockwise(Vec::new()).is_empty());
    }

    #[test]
    fn a_section_is_turned_a_quarter_by_its_signs() {
        // right is 5 - 2 = 3 higher than left, left 1 - 4 = -3 along x from the root
        let (left, right, root) = (at(1.0, 2.0), at(0.0, 5.0), at(4.0, 0.5));
        assert_eq!(quarter_turn_signs(left, right, root), [1.0, -1.0]);
        assert_eq!(quarter_turn_signs(right, left, at(-1.0, 0.0)), [-1.0, 1.0]);
        // 2 - 0.5, and the other way round
        assert_eq!(drop_to(left, root), 1.5);
        assert_eq!(drop_to(root, left), -1.5);
    }

    #[test]
    fn a_line_is_measured_by_the_step_between_its_ends() {
        // 3 along x and 4 up, 5 long
        let (a, b) = (at(1.0, 2.0), at(4.0, 6.0));
        assert_eq!((right_of(a, b), right_of(b, a)), (3.0, -3.0));
        assert_eq!((height_between(a, b), height_between(b, a)), (4.0, 4.0));
        assert_eq!(aside_per_height(a, b), 0.75);
        assert_eq!(step_to(a, b), [3.0, 4.0, 0.0]);
        assert!(way_to(a, b).is_some_and(|way| close(way, at(0.6, 0.8))));
        assert_eq!(way_to(a, a), None);
    }

    #[test]
    fn points_are_measured_by_their_coordinates() {
        // 3 * 2 less 4 * 1
        assert_eq!(leaning(at(3.0, 4.0), at(2.0, -1.0)), 2.0);
        // 3 apart along x, 2 along y
        assert_eq!(square_gap(at(1.0, 7.0), at(4.0, 5.0)), 3.0);
        // half apart both ways
        assert!(near(at(1.0, 1.0), at(1.5, 0.5), 0.5));
        assert!(!near(at(1.0, 1.0), at(1.5, 0.5), 0.4));
        // mirrored across the y axis is the same, across the x axis is 4 off
        assert!(same_mirrored(at(-3.0, 2.0), at(3.0, 2.0), 0.0));
        assert!(!same_mirrored(at(-3.0, 2.0), at(3.0, -2.0), 1.0));
    }

    #[test]
    fn a_line_is_read_at_a_height() {
        // from (0, 4) to (3, 0), three quarters of the way down: 3 * 3 / 4
        let (a, b, on) = (at(0.0, 4.0), at(3.0, 0.0), at(2.25, 1.0));
        assert_eq!(line_at(a, b, 1.0), on);
        assert_eq!(line_down_at(a, b, 1.0), on);
        assert_eq!(line_share_at(a, b, 1.0), on);
        // from height 1, 2 in along a way that climbs a half: 5 - 1 - 1 = 3 of the 8 up
        let share = share_to_level(5.0, at(0.0, 1.0), at(0.0, 8.0), at(1.0, 0.5), 2.0);
        assert_eq!(share, 0.375);
    }

    #[test]
    fn the_way_out_of_a_corner_is_square_to_its_line() {
        // the line from (0, 4) to (3, 0) is 5 long, square to it is (4, 3) / 5
        let (a, b, out) = (at(0.0, 4.0), at(3.0, 0.0), at(0.8, 0.6));
        for (p, q) in [(a, b), (b, a)] {
            assert!(close(out_of_corner(p, q), out));
            assert!(close(out_by_reciprocal(p, q), out));
            assert!(close(off_root(p, q, Vec2::ZERO).unwrap(), out));
            // the corner across the line
            assert!(close(off_root(p, q, at(3.0, 4.0)).unwrap(), -out));
        }
        assert_eq!(off_root(a, a, Vec2::ZERO), None);
    }

    #[test]
    fn a_point_lies_below_a_middle() {
        // 6 apart: 3 along, and half of 6 down from 10
        let below = below_middle(at(0.0, 10.0), at(6.0, 0.0), 0.5);
        assert_eq!(below, at(3.0, 7.0));
    }

    #[test]
    fn a_corner_moves_with_its_sides() {
        // the side below (10, 0) moved 2 down, the one right of it 3 to the right
        let (down, right) = (at(0.0, -1.0), at(1.0, 0.0));
        let moved = moved_corner(at(10.0, 0.0), (down, 2.0), (right, 3.0));
        assert_eq!(moved, Some(at(13.0, -2.0)));
        let one_line = moved_corner(at(10.0, 0.0), (down, 2.0), (down, 3.0));
        assert_eq!(one_line, None);
    }
}
