//! The 2D arithmetic of a sketch's arc snaps, on plain `[f64; 2]` points and directions: the
//! circle through three points, the arc a typed radius or sweep gives, the tangent arc, the
//! perpendicular bisector's centre and the direction a curve leaves a point in, the side of a
//! sketch curve a profile lies on, the circle a curve drawn as short lines lies on, the
//! shorter piece of a circle another circle crosses, a closed loop's area terms, whether two
//! segments meet, the regular polygon on an edge and whether a corner faces its direction. The
//! numbers are the kernel's (`solidcore::math`, `*_2d`); ops passes them on, so an application
//! computes none.

use solidcore::math;

/// The distance between two points (an arc's radius, from its centre and an end).
#[must_use]
pub fn distance(a: [f64; 2], b: [f64; 2]) -> f64 {
    math::distance_2d(a, b)
}

/// Whether the region on the left of the piece from `a` to `b` of a counter-clockwise loop
/// lies left of the line from `p` to `q` (`Some(true)`) or right of it (`Some(false)`); `None`
/// when the piece is not on that line, within `tol` times its size.
#[must_use]
pub fn left_side_along_line(
    a: [f64; 2],
    b: [f64; 2],
    p: [f64; 2],
    q: [f64; 2],
    tol: f64,
) -> Option<bool> {
    math::left_side_along_line_2d(a, b, p, q, tol)
}

/// Whether the region on the left of an arc piece of a counter-clockwise loop (about `centre`
/// with `radius`, sweeping `sweep` radians) lies inside the circle about `c` of radius `r`
/// (`Some(true)`) or outside it (`Some(false)`); `None` when the piece is not on that circle,
/// within `tol` times its size.
#[must_use]
pub fn left_side_inside_circle(
    centre: [f64; 2],
    radius: f64,
    sweep: f64,
    c: [f64; 2],
    r: f64,
    tol: f64,
) -> Option<bool> {
    math::left_side_inside_circle_2d(centre, radius, sweep, c, r, tol)
}

/// The middle of the shorter piece the circle about `c` of radius `r` is cut into by a crossing `x`
/// and its mirror image across the line from `c` towards `toward`: the piece that faces `toward`
/// when the crossings lie within a right angle of it, else the one facing away. Where two circles
/// cross, the piece of one inside the other faces the other's centre. `None` where `toward` is on
/// `c`.
#[must_use]
pub fn shorter_piece_middle(
    c: [f64; 2],
    r: f64,
    toward: [f64; 2],
    x: [f64; 2],
) -> Option<[f64; 2]> {
    math::shorter_piece_middle_2d(c, r, toward, x)
}

/// The unit direction from `from` to `to`; `None` where they coincide or are not finite.
#[must_use]
pub fn unit_between(from: [f64; 2], to: [f64; 2]) -> Option<[f64; 2]> {
    math::unit_between_2d(from, to)
}

/// The unit direction from `from` to `to` turned a quarter turn counter-clockwise; `None`
/// where they coincide or are not finite.
#[must_use]
pub fn left_normal_between(from: [f64; 2], to: [f64; 2]) -> Option<[f64; 2]> {
    math::left_normal_between_2d(from, to)
}

/// The centre and radius of the circle through `from` and `other` that touches the unit
/// direction `dir` at `from`; `None` where the points coincide or `dir` runs along their chord.
#[must_use]
pub fn tangent_arc_centre(
    from: [f64; 2],
    other: [f64; 2],
    dir: [f64; 2],
) -> Option<([f64; 2], f64)> {
    math::tangent_arc_centre_2d(from, other, dir)
}

/// The point of the perpendicular bisector of the chord `start`-`end` nearest `p`: the centre of
/// the arc through both ends that has it; `None` where the ends coincide.
#[must_use]
pub fn bisector_centre(start: [f64; 2], end: [f64; 2], p: [f64; 2]) -> Option<[f64; 2]> {
    math::bisector_centre_2d(start, end, p)
}

/// Whether the unit direction `dir` at `p` is square to the radius from `centre`, within a
/// millionth; `false` where `p` is on `centre`.
#[must_use]
pub fn is_square_to_radius(centre: [f64; 2], p: [f64; 2], dir: [f64; 2]) -> bool {
    math::is_square_to_radius_2d(centre, p, dir)
}

/// Whether `p` lies on the line through `origin` along `dir`, within `tol` of it; `false` where
/// `dir` is of no length.
#[must_use]
pub fn on_line(p: [f64; 2], origin: [f64; 2], dir: [f64; 2], tol: f64) -> bool {
    math::on_line_2d(p, origin, dir, tol)
}

/// The centre of the circle through `a`, `b` and `c`; `None` for points on one line.
#[must_use]
pub fn circumcentre(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> Option<[f64; 2]> {
    math::circumcentre_2d(a, b, c)
}

/// The circle the short lines `lines` (each its two ends) all lie on, as a curve drawn as its
/// chords does: its centre and radius. `None` unless there are at least three lines, every end
/// lies on one circle within `tol` times one more than the lines' span, and no line is longer
/// than the radius, so that a few lines meeting at corners on one circle are no arc.
#[must_use]
pub fn lines_on_circle(lines: &[[[f64; 2]; 2]], tol: f64) -> Option<([f64; 2], f64)> {
    math::lines_on_circle_2d(lines, tol)
}

/// The circle through `s`, `e` and `t`: its centre, radius and the sweep (radians) of the arc
/// from `s` to `e` that passes through `t`; `None` for points on one line.
#[must_use]
pub fn three_point_circle(s: [f64; 2], e: [f64; 2], t: [f64; 2]) -> Option<([f64; 2], f64, f64)> {
    math::three_point_circle_2d(s, e, t)
}

/// The third point of the arc from `s` to `e` for the cursor `h` with a radius or a sweep
/// (radians; the sweep wins when both are given): on the arc of that size whose middle is nearest
/// the cursor. `None`: no such arc.
#[must_use]
pub fn arc_third_point(
    s: [f64; 2],
    e: [f64; 2],
    h: [f64; 2],
    radius: Option<f64>,
    sweep: Option<f64>,
) -> Option<[f64; 2]> {
    math::arc_third_point_2d(s, e, h, radius, sweep)
}

/// Twice the signed area the segment from `p` to `q` sweeps about the origin: its term of a
/// closed loop's area sum (positive counter-clockwise).
#[must_use]
pub fn line_twice_area(p: [f64; 2], q: [f64; 2]) -> f64 {
    math::line_twice_area_2d(p, q)
}

/// Twice the signed area the arc about `centre` from `start` counter-clockwise to `end` sweeps
/// about the origin: its term of a closed loop's area sum. Run from `end` to `start` it negates.
#[must_use]
pub fn arc_twice_area(centre: [f64; 2], start: [f64; 2], end: [f64; 2]) -> f64 {
    math::arc_twice_area_2d(centre, start, end)
}

/// The length of the counter-clockwise arc about `centre` from `start` to `end`.
#[must_use]
pub fn arc_length(centre: [f64; 2], start: [f64; 2], end: [f64; 2]) -> f64 {
    math::arc_length_2d(centre, start, end)
}

/// A step (0 to 1) of points turning about `centre`, each move its starting and ending point.
/// Radius changes linearly and turns follow the first point's shortest turn.
#[must_use]
pub fn polar_turn_step(centre: [f64; 2], moves: &[([f64; 2], [f64; 2])], t: f64) -> Vec<[f64; 2]> {
    math::polar_turn_step_2d(centre, moves, t)
}

/// Whether the segments `a`-`b` and `c`-`d` meet, within `tol`: they cross, or an end of one
/// lies within `tol` of the other.
#[must_use]
pub fn segments_meet(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2], tol: f64) -> bool {
    math::segments_meet_2d(a, b, c, d, tol)
}

/// The regular polygon of `sides` sides with the edge from `a` to `b`, on the edge's left: its
/// centre, the radius of its corners' circle and the angle of `a` from the centre; `None` where
/// the ends coincide.
#[must_use]
pub fn regular_polygon_on_edge(
    a: [f64; 2],
    b: [f64; 2],
    sides: usize,
) -> Option<([f64; 2], f64, f64)> {
    math::regular_polygon_on_edge_2d(a, b, sides)
}

/// Whether the unit direction from `centre` to `p` is within `tolerance` of the unit direction
/// `dir`; `None` where `p` is on `centre`.
#[must_use]
pub fn faces_direction(
    centre: [f64; 2],
    p: [f64; 2],
    dir: [f64; 2],
    tolerance: f64,
) -> Option<bool> {
    math::faces_direction_2d(centre, p, dir, tolerance)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: [f64; 2], b: [f64; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9
    }

    #[test]
    fn directions_are_unit_and_refuse_coincident_points() {
        assert_eq!(unit_between([1.0, 1.0], [4.0, 1.0]), Some([1.0, 0.0]));
        assert_eq!(
            left_normal_between([0.0, 0.0], [0.0, 2.0]),
            Some([-1.0, 0.0])
        );
        assert_eq!(unit_between([1.0, 1.0], [1.0, 1.0]), None);
        assert_eq!(left_normal_between([0.0, 0.0], [f64::NAN, 1.0]), None);
    }

    #[test]
    fn the_circle_through_three_points_has_their_centre_and_the_sweep_through_the_third() {
        assert_eq!(
            circumcentre([1.0, 0.0], [0.0, 1.0], [-1.0, 0.0]),
            Some([0.0, 0.0])
        );
        assert_eq!(circumcentre([0.0, 0.0], [1.0, 1.0], [2.0, 2.0]), None);
        let side = std::f64::consts::FRAC_1_SQRT_2;
        // Quarter of the unit circle from (1, 0) to (0, 1): the third point on the far side
        // makes the long arc, on the near side the quarter.
        let (centre, r, sweep) = three_point_circle([1.0, 0.0], [0.0, 1.0], [-1.0, 0.0]).unwrap();
        assert!(near(centre, [0.0, 0.0]) && (r - 1.0).abs() < 1e-9);
        assert!((sweep - 1.5 * core::f64::consts::PI).abs() < 1e-9);
        let (_, _, near_sweep) = three_point_circle([1.0, 0.0], [0.0, 1.0], [side, side]).unwrap();
        assert!((near_sweep - 0.5 * core::f64::consts::PI).abs() < 1e-9);
        assert_eq!(three_point_circle([0.0, 0.0], [1.0, 0.0], [2.0, 0.0]), None);
    }

    #[test]
    fn a_radius_or_a_sweep_gives_the_third_point_nearest_the_cursor() {
        let (s, e) = ([1.0, 0.0], [-1.0, 0.0]);
        // A half circle: its middle is on the cursor's side of the chord.
        let by_sweep =
            arc_third_point(s, e, [0.0, 5.0], None, Some(core::f64::consts::PI)).unwrap();
        assert!(near(by_sweep, [0.0, 1.0]));
        let below = arc_third_point(s, e, [0.0, -5.0], None, Some(core::f64::consts::PI)).unwrap();
        assert!(near(below, [0.0, -1.0]));
        let by_radius = arc_third_point(s, e, [0.0, 5.0], Some(1.0), None).unwrap();
        assert!(near(by_radius, [0.0, 1.0]));
        // The sweep wins when both are typed.
        let both =
            arc_third_point(s, e, [0.0, 5.0], Some(9.0), Some(core::f64::consts::PI)).unwrap();
        assert!(near(both, [0.0, 1.0]));
        assert_eq!(arc_third_point(s, e, [0.0, 5.0], Some(0.5), None), None);
        assert_eq!(arc_third_point(s, e, [0.0, 5.0], None, Some(0.0)), None);
        assert_eq!(arc_third_point(s, e, [0.0, 5.0], None, None), None);
        assert_eq!(arc_third_point(s, s, [0.0, 5.0], Some(1.0), None), None);
    }

    #[test]
    fn the_tangent_arc_touches_the_direction_at_its_start() {
        // The circle through (0, 0) and (0, 2) that touches the x axis at the origin.
        let (centre, r) = tangent_arc_centre([0.0, 0.0], [0.0, 2.0], [1.0, 0.0]).unwrap();
        assert!(near(centre, [0.0, 1.0]) && (r - 1.0).abs() < 1e-9);
        // Along the chord there is none, nor for coincident points.
        assert_eq!(tangent_arc_centre([0.0, 0.0], [5.0, 0.0], [1.0, 0.0]), None);
        assert_eq!(tangent_arc_centre([0.0, 0.0], [0.0, 0.0], [1.0, 0.0]), None);
    }

    #[test]
    fn the_bisector_centre_is_the_nearest_point_of_the_chord_s_bisector() {
        assert_eq!(
            bisector_centre([-1.0, 0.0], [1.0, 0.0], [3.0, 4.0]),
            Some([0.0, 4.0])
        );
        assert_eq!(bisector_centre([1.0, 1.0], [1.0, 1.0], [3.0, 4.0]), None);
    }

    #[test]
    fn a_direction_is_square_to_a_radius_when_across_it() {
        assert!(is_square_to_radius([0.0, 0.0], [1.0, 0.0], [0.0, 1.0]));
        assert!(!is_square_to_radius([0.0, 0.0], [1.0, 0.0], [1.0, 0.0]));
        assert!(!is_square_to_radius([1.0, 0.0], [1.0, 0.0], [0.0, 1.0]));
    }

    #[test]
    fn a_point_is_on_a_line_within_the_tolerance_of_it() {
        // The line through (1, 1) along (3, 4), a length 5 direction: (4, 5) is on it, and the
        // points 0.01 to its side of it are 0.01 off whichever way the direction is given.
        let (o, d) = ([1.0, 1.0], [3.0, 4.0]);
        assert!(on_line([4.0, 5.0], o, d, 1e-9));
        assert!(on_line([4.0, 5.0], o, [-0.6, -0.8], 1e-9));
        assert!(!on_line([4.008, 4.994], o, d, 0.009));
        assert!(on_line([4.008, 4.994], o, d, 0.011));
        assert!(on_line([-1.992, -3.006], o, d, 0.011));
        // A direction of no length gives no line.
        assert!(!on_line(o, o, [0.0, 0.0], 1.0));
    }

    #[test]
    fn loop_areas_segment_meetings_and_polygons_are_the_kernel_s() {
        assert_eq!(line_twice_area([1.0, 0.0], [0.0, 1.0]), 1.0);
        let arc = arc_twice_area([0.0, 0.0], [1.0, 0.0], [-1.0, 0.0]);
        assert!((arc - core::f64::consts::PI).abs() < 1e-12);
        assert!(segments_meet(
            [0.0, 0.0],
            [2.0, 2.0],
            [0.0, 2.0],
            [2.0, 0.0],
            1e-9
        ));
        assert!(!segments_meet(
            [0.0, 0.0],
            [2.0, 0.0],
            [0.0, 1.0],
            [2.0, 1.0],
            1e-9
        ));
        let (centre, radius, _) = regular_polygon_on_edge([0.0, 0.0], [2.0, 0.0], 4).unwrap();
        assert!(near(centre, [1.0, 1.0]) && (radius - core::f64::consts::SQRT_2).abs() < 1e-12);
        assert_eq!(regular_polygon_on_edge([1.0, 1.0], [1.0, 1.0], 4), None);
        assert_eq!(
            faces_direction([0.0, 0.0], [0.0, 3.0], [0.0, 1.0], 1e-9),
            Some(true)
        );
        assert_eq!(
            faces_direction([0.0, 0.0], [3.0, 0.0], [0.0, 1.0], 1e-9),
            Some(false)
        );
        assert_eq!(
            faces_direction([0.0, 0.0], [0.0, 0.0], [0.0, 1.0], 1e-9),
            None
        );
    }
}
