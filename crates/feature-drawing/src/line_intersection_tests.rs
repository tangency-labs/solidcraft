use cad_values::{Plane, Vec3};
use solidcraft_math::det::DetMath;

use super::*;

fn xy_plane() -> Plane {
    Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Y }
}

fn xz_plane() -> Plane {
    Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z }
}

#[test]
fn right_angle_and_tilted_coplanar_lines_intersect_in_3d() {
    // 90 deg elbow in XY plane: X-axis and Y-axis through (100, 0, 50).
    let a = Line3 { origin: Vec3::new(0.0, 0.0, 50.0), dir: Vec3::X };
    let b = Line3 { origin: Vec3::new(100.0, 200.0, 50.0), dir: Vec3::Y };
    let hit = intersect(a, b, Some(&xy_plane()), 1e-6).unwrap();
    assert!(hit.in_3d);
    assert!(hit.point.dist(Vec3::new(100.0, 0.0, 50.0)) < 1e-12);

    // 57.3 deg tilted pipe meeting a horizontal pipe in 3D at (500, 200, 300).
    let angle = 57.3_f64.to_radians();
    let meet = Vec3::new(500.0, 200.0, 300.0);
    let tilted = Vec3::new(angle.det_cos(), 0.0, angle.det_sin());
    let pipe_a = Line3 { origin: meet - Vec3::X * 250.0, dir: Vec3::X };
    let pipe_b = Line3 { origin: meet + tilted * 400.0, dir: tilted };
    let hit = intersect(pipe_a, pipe_b, Some(&xz_plane()), 1e-6).unwrap();
    assert!(hit.in_3d);
    assert!(hit.point.dist(meet) < 1e-11);
}

#[test]
fn coplanar_intersection_succeeds_even_when_one_line_is_end_on_in_view() {
    // Pipe along X and pipe along Z meet at (100, 0, 0); Top view looks along Z.
    let a = Line3 { origin: Vec3::ZERO, dir: Vec3::X };
    let b = Line3 { origin: Vec3::new(100.0, 0.0, 250.0), dir: Vec3::Z };
    let hit = intersect(a, b, Some(&xy_plane()), 1e-6).unwrap();
    assert!(hit.in_3d);
    assert!(hit.point.dist(Vec3::new(100.0, 0.0, 0.0)) < 1e-12);
}

#[test]
fn skew_lines_intersect_on_view_plane_and_refuse_without_basis() {
    // Line a: along X at z = 0; Line b: along Y at x = 40, z = 10 (skew by 10 mm).
    let a = Line3 { origin: Vec3::new(0.0, 25.0, 0.0), dir: Vec3::X };
    let b = Line3 { origin: Vec3::new(40.0, 0.0, 10.0), dir: Vec3::Y };

    assert!(intersect(a, b, None, 1e-6).is_err());

    let hit = intersect(a, b, Some(&xy_plane()), 1e-6).unwrap();
    assert!(!hit.in_3d);
    assert!(hit.point.dist(Vec3::new(40.0, 25.0, 0.0)) < 1e-12);

    // Viewed along Y (XZ plane), line b is seen end-on -> refused.
    assert!(intersect(a, b, Some(&xz_plane()), 1e-6).is_err());
}

#[test]
fn skew_lines_parallel_in_view_are_refused() {
    // Line a along X at z = 0, line b tilted in XZ at y = 5 (skew by 5 mm in Y).
    // Viewed on XY plane, both project onto horizontal lines parallel to X!
    let a = Line3 { origin: Vec3::ZERO, dir: Vec3::X };
    let b = Line3 { origin: Vec3::new(0.0, 5.0, 0.0), dir: Vec3::new(1.0, 0.0, 1.0) };
    let err = intersect(a, b, Some(&xy_plane()), 1e-6).unwrap_err();
    assert!(err.reason.contains("parallel"), "{err}");
}

#[test]
fn parallel_lines_in_3d_are_refused() {
    let a = Line3 { origin: Vec3::ZERO, dir: Vec3::X };
    let b = Line3 { origin: Vec3::new(0.0, 10.0, 0.0), dir: -Vec3::X };
    assert!(intersect(a, b, Some(&xy_plane()), 1e-6).is_err());
    assert!(intersect(a, a, Some(&xy_plane()), 1e-6).is_err());
}

#[test]
fn hostile_inputs_never_panic_and_are_refused() {
    let good = Line3 { origin: Vec3::ZERO, dir: Vec3::X };
    let zero = Line3 { origin: Vec3::ZERO, dir: Vec3::ZERO };
    let nan = Line3 { origin: Vec3::new(f64::NAN, 0.0, 0.0), dir: Vec3::Y };
    let inf = Line3 { origin: Vec3::ZERO, dir: Vec3::new(f64::INFINITY, 1.0, 0.0) };
    let nearly_parallel = Line3 { origin: Vec3::new(0.0, 1e8, 0.0), dir: Vec3::new(1.0, 1e-5, 0.0) };

    assert!(intersect(good, zero, Some(&xy_plane()), 1e-6).is_err());
    assert!(intersect(good, nan, Some(&xy_plane()), 1e-6).is_err());
    assert!(intersect(good, inf, Some(&xy_plane()), 1e-6).is_err());
    assert!(intersect(good, Line3 { origin: Vec3::ZERO, dir: Vec3::Y }, Some(&xy_plane()), -1.0).is_err());
    assert!(intersect(good, Line3 { origin: Vec3::ZERO, dir: Vec3::Y }, Some(&xy_plane()), f64::NAN).is_err());
    // Nearly parallel intersection lands at x = -1e13, beyond MAX_COORD = 1e12.
    assert!(intersect(good, nearly_parallel, Some(&xy_plane()), 1e-6).is_err());
}

#[test]
fn collinear_segments_combine_and_non_collinear_fail() {
    let segs = [[Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0)], [Vec3::new(20.0, 0.0, 0.0), Vec3::new(35.0, 0.0, 0.0)]];
    let line = collinear_line(&segs, 1e-6).unwrap();
    assert!((line.dir.dot(Vec3::X).abs() - 1.0).abs() < 1e-12);

    let bent = [[Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0)], [Vec3::new(10.0, 1.0, 0.0), Vec3::new(20.0, 1.0, 0.0)]];
    assert!(collinear_line(&bent, 1e-6).is_err());
    assert!(collinear_line(&[], 1e-6).is_err());
    assert!(collinear_line(&[[Vec3::ZERO, Vec3::ZERO]], 1e-6).is_err());
}
