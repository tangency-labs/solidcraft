use crate::drawing::measure::LinearDirection;
use cad_values::Vec2;

use super::*;

const TOL: f64 = 1e-6;

fn v(x: f64, y: f64) -> Vec2 {
    Vec2::new(x, y)
}

#[test]
fn a_line_runs_right_or_up_whichever_way_its_points_go() {
    let right = LineCoords::forward(LinearDirection::Aligned, v(-3.0, 0.0)).unwrap();
    assert_eq!((right.unit, right.normal), (v(1.0, 0.0), v(0.0, 1.0)));
    let up = LineCoords::forward(LinearDirection::Aligned, v(0.0, -2.0)).unwrap();
    assert_eq!((up.unit, up.normal), (v(0.0, 1.0), v(-1.0, 0.0)));
    let slant = LineCoords::forward(LinearDirection::Along(v(-3.0, -4.0)), v(1.0, 1.0)).unwrap();
    assert!((slant.unit.x - 0.6).abs() < 1e-15 && (slant.unit.y - 0.8).abs() < 1e-15);
    assert_eq!(LineCoords::forward(LinearDirection::Horizontal, v(0.0, 5.0)).unwrap().unit, v(1.0, 0.0));
    assert_eq!(LineCoords::forward(LinearDirection::Vertical, v(5.0, 0.0)).unwrap().unit, v(0.0, 1.0));
}

#[test]
fn a_line_needs_a_direction() {
    assert!(LineCoords::forward(LinearDirection::Aligned, v(0.0, 0.0)).is_none());
    assert!(LineCoords::forward(LinearDirection::Along(v(f64::NAN, 1.0)), v(1.0, 0.0)).is_none());
}

#[test]
fn points_read_along_and_across_a_line() {
    let line = LineCoords::forward(LinearDirection::Along(v(3.0, 4.0)), v(1.0, 0.0)).unwrap();
    let p = v(3.0, 4.0) * 2.0 + v(-4.0, 3.0) * 0.5;
    assert!((line.along(p) - 10.0).abs() < 1e-12);
    assert!((line.across(p) - 2.5).abs() < 1e-12);
}

#[test]
fn the_reach_is_the_farthest_point_on_the_side_asked() {
    let line = LineCoords::forward(LinearDirection::Horizontal, v(1.0, 0.0)).unwrap();
    let points = [v(0.0, 2.0), v(5.0, -3.0), v(9.0, 1.0)];
    assert_eq!(line.reach(&points, 1.0), 2.0);
    assert_eq!(line.reach(&points, -1.0), -3.0);
    assert_eq!(line.reach(&[v(4.0, 7.0)], -1.0), 7.0);
}

/// An offset of 0 or more puts a dimension on its line's positive side, -0.0 too; less, on the
/// negative side. The reach asks the same rule, so an offset of -0.0 reaches the positive side.
#[test]
fn an_offset_of_zero_or_more_is_on_the_positive_side() {
    let sides = [0.0, -0.0, 1e-300, 5.0, -1e-300, -5.0, f64::NEG_INFINITY].map(side_of);
    assert_eq!(sides, [1.0, 1.0, 1.0, 1.0, -1.0, -1.0, -1.0]);
    let line = LineCoords::forward(LinearDirection::Horizontal, v(1.0, 0.0)).unwrap();
    let points = [v(0.0, 2.0), v(5.0, -3.0)];
    assert_eq!((line.reach(&points, -0.0), line.reach(&points, -1e-300)), (2.0, -3.0));
}

#[test]
fn a_line_on_a_longer_one_is_covered_within_its_ends() {
    let by = [v(0.0, 0.0), v(10.0, 0.0)];
    assert!(covers(&[v(2.0, 0.0), v(8.0, 0.0)], &by, TOL));
    assert!(covers(&[v(10.0, 0.0), v(0.0, 0.0)], &by, TOL));
    assert!(covers(&[v(-0.9 * TOL, 0.0), v(10.0 + 0.9 * TOL, 0.9 * TOL)], &by, TOL));
    assert!(!covers(&[v(-1.1 * TOL, 0.0), v(5.0, 0.0)], &by, TOL));
    assert!(!covers(&[v(2.0, 1.1 * TOL), v(8.0, 0.0)], &by, TOL));
    assert!(!covers(&[v(5.0, -1.0), v(5.0, 1.0)], &by, TOL), "across it");
    assert!(!covers(&by, &[v(2.0, 0.0), v(8.0, 0.0)], TOL));
}

#[test]
fn other_lines_are_covered_only_by_the_same_line() {
    let arc = [v(0.0, 0.0), v(1.0, 1.0), v(2.0, 0.0)];
    assert!(covers(&arc, &arc, TOL));
    assert!(!covers(&arc, &[v(0.0, 0.0), v(1.0, 1.0)], TOL));
    let dot = [v(3.0, 3.0), v(3.0, 3.0)];
    assert!(covers(&dot, &dot, TOL));
    assert!(!covers(&[v(4.0, 3.0), v(4.0, 3.0)], &dot, TOL), "two points apart");
    assert!(!covers(&[v(3.0, 3.0), v(4.0, 3.0)], &dot, TOL));
    assert!(covers(&dot, &[v(3.0, 2.0), v(3.0, 4.0)], TOL));
}
