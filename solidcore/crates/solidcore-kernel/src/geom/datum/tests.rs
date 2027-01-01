//! Tests of the free constructions: each closed form is a plane, line or point worked out by
//! hand, and each refusal is its typed [`DatumFailure`].
//!
//! The refusing cases under `crates/solidcore/tests/kernel_cases/construction/` that these
//! functions decide, and the variant each refuses with:
//!
//! - `axis-two-planes-refuses-parallel-planes`: [`DatumFailure::ParallelPlanes`] ([`planes_meet`]);
//! - `plane-axis-point-refuses-a-point-on-the-axis`: [`DatumFailure::PointOnAxis`]
//!   ([`plane_through_line_and_point`]);
//! - `plane-perpendicular-refuses-a-line-square-to-the-plane`:
//!   [`DatumFailure::LineSquareToPlane`] ([`plane_perpendicular_through_line`]);
//! - `plane-three-points-refuses-collinear-points`: [`DatumFailure::CollinearPoints`]
//!   ([`plane_through_points`]);
//! - `plane-two-edges-refuses-skew-edges`: [`DatumFailure::NotCoplanar`]
//!   ([`plane_through_lines`]);
//! - `point-edge-plane-refuses-a-parallel-edge`: [`DatumFailure::LineParallelToPlane`]
//!   ([`line_meets_plane`]);
//! - `point-three-planes-refuses-planes-through-one-line`: [`DatumFailure::ParallelLines`]
//!   ([`three_planes`]);
//! - `point-three-planes-refuses-two-parallel`: [`DatumFailure::ParallelPlanes`]
//!   ([`three_planes`]);
//! - `point-two-edges-refuses-parallel-edges`: [`DatumFailure::ParallelLines`]
//!   ([`lines_closest`]).

use super::*;
use crate::geom::geom_utility::p1;
use crate::math::det;
use crate::Kernel;

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

const X: Vec3 = Vec3::X;
const Y: Vec3 = Vec3::Y;
const Z: Vec3 = Vec3::Z;
const ORIGIN: Point3 = Point3::ZERO;

/// Asserts each component of `actual` is within `eps` of `expected`.
fn assert_close(actual: Vec3, expected: Vec3, eps: f64) {
    for (a, e) in actual.to_array().into_iter().zip(expected.to_array()) {
        assert!(
            (a - e).abs() <= eps,
            "{actual:?} is not {expected:?} within {eps:e}"
        );
    }
}

/// Asserts a construction refused with `want`.
fn assert_refuses<T: std::fmt::Debug>(result: Result<T>, want: DatumFailure) {
    let err = result.expect_err("the construction should refuse");
    assert_eq!(err.datum_failure(), Some(&want));
}

fn tol() -> Tolerances {
    Tolerances::of_model(&Kernel::default())
}

fn plane_xy() -> Plane {
    Plane::from_axes(ORIGIN, X, Y).expect("the XY plane")
}

#[test]
fn two_slanted_planes_meet_in_their_line() {
    let tol = tol();
    let a = Plane::from_normal(v(10.0, 0.0, 0.0), v(1.0, 1.0, 0.0)).expect("x+y=10");
    let b = Plane::from_normal(v(0.0, 0.0, 6.0), v(0.0, 1.0, 1.0)).expect("y+z=6");
    let l = planes_meet(&a, &b, &tol).expect("two slanted planes meet");
    let s = 3f64.sqrt();
    assert_close(l.direction, v(1.0 / s, -1.0 / s, 1.0 / s), 1e-15);
    let on_line = p1::line_point_distance(l.origin, l.direction, v(10.0, 0.0, 6.0)).0;
    assert!(on_line < 1e-12, "(10,0,6) is {on_line:e} off the line");
    assert!(a.normal.dot(l.origin - a.origin).abs() < 1e-12);
    assert!(b.normal.dot(l.origin - b.origin).abs() < 1e-12);
}

#[test]
fn parallel_planes_refuse() {
    let tol = tol();
    let z20 = Plane::from_normal(v(0.0, 0.0, 20.0), Z).expect("z=20");
    assert_refuses(
        planes_meet(&plane_xy(), &z20, &tol),
        DatumFailure::ParallelPlanes,
    );
}

#[test]
fn planes_a_little_apart_still_meet() {
    let tol = tol();
    let xy = plane_xy();
    // The plane through the origin with its normal turned 0.4 degrees about X.
    let turn = 0.4f64.to_radians();
    let tilted =
        Plane::from_normal(ORIGIN, v(0.0, -det::sin(turn), det::cos(turn))).expect("tilted");
    let l = planes_meet(&xy, &tilted, &tol).expect("0.4 degrees apart still meet");
    assert_close(l.direction, v(1.0, 0.0, 0.0), 1e-15);
    assert!(l.origin.z.abs() < 1e-12);
    // A turn of 1e-8 rad moves a point 50 mm away by 5e-7 mm, inside the linear tolerance.
    let sliver = Plane::from_normal(ORIGIN, v(0.0, -1e-8, 1.0)).expect("sliver");
    assert_refuses(
        planes_meet(&xy, &sliver, &tol),
        DatumFailure::ParallelPlanes,
    );
}

#[test]
fn extent_reads_the_box_and_the_reach() {
    let tol = tol();
    let box_extent = extent(&[ORIGIN, v(3.0, 4.0, 0.0)], &tol);
    assert!((box_extent - (5.0 + tol.reach)).abs() < 1e-12);
    let none = extent(&[], &tol);
    assert!((none - (tol.linear + tol.reach)).abs() < 1e-12);
}

#[test]
fn three_slanted_planes_meet_at_6_4_2() {
    let tol = tol();
    let a = Plane::from_normal(v(10.0, 0.0, 0.0), v(1.0, 1.0, 0.0)).expect("x+y=10");
    let b = Plane::from_normal(v(0.0, 0.0, 6.0), v(0.0, 1.0, 1.0)).expect("y+z=6");
    let c = Plane::from_normal(v(8.0, 0.0, 0.0), v(1.0, 0.0, 1.0)).expect("x+z=8");
    let p = three_planes(&a, &b, &c, &tol).expect("three slanted planes meet");
    assert_close(p, v(6.0, 4.0, 2.0), 1e-12);
}

#[test]
fn three_planes_through_one_line_refuse() {
    let tol = tol();
    let xz = Plane::from_normal(ORIGIN, Y).expect("XZ");
    let yz = Plane::from_normal(ORIGIN, X).expect("YZ");
    let diag = Plane::from_normal(ORIGIN, v(1.0, -1.0, 0.0)).expect("x=y");
    assert_refuses(
        three_planes(&xz, &yz, &diag, &tol),
        DatumFailure::ParallelLines,
    );
}

#[test]
fn three_planes_two_parallel_refuse() {
    let tol = tol();
    let z5 = Plane::from_normal(v(0.0, 0.0, 5.0), Z).expect("z=5");
    let yz = Plane::from_normal(ORIGIN, X).expect("YZ");
    assert_refuses(
        three_planes(&plane_xy(), &z5, &yz, &tol),
        DatumFailure::ParallelPlanes,
    );
}

#[test]
fn a_line_meets_a_plane() {
    let tol = tol();
    let axis = Line::new(ORIGIN, Z).expect("Z axis");
    let z7 = Plane::from_normal(v(0.0, 0.0, 7.0), Z).expect("z=7");
    let p = line_meets_plane(&axis, &z7, &tol).expect("the axis meets z=7");
    assert_close(p, v(0.0, 0.0, 7.0), 1e-12);
}

#[test]
fn a_line_parallel_to_a_plane_refuses() {
    let tol = tol();
    let x_axis = Line::new(ORIGIN, X).expect("X axis");
    let y10 = Plane::from_normal(v(0.0, 10.0, 0.0), Y).expect("y=10");
    assert_refuses(
        line_meets_plane(&x_axis, &y10, &tol),
        DatumFailure::LineParallelToPlane,
    );
}

#[test]
fn skew_lines_give_their_midpoint_and_gap() {
    let tol = tol();
    let x_axis = Line::new(ORIGIN, X).expect("X axis");
    let y_line = Line::new(v(0.0, 5.0, 3.0), Y).expect("the Y line");
    let (mid, gap) = lines_closest(&x_axis, &y_line, &tol).expect("skew lines");
    assert_close(mid, v(0.0, 0.0, 1.5), 1e-12);
    assert!((gap - 3.0).abs() < 1e-12);
}

#[test]
fn parallel_lines_refuse() {
    let tol = tol();
    let a = Line::new(ORIGIN, X).expect("X axis");
    let b = Line::new(v(0.0, 30.0, 0.0), X).expect("X line at y=30");
    assert_refuses(lines_closest(&a, &b, &tol), DatumFailure::ParallelLines);
}

#[test]
fn skew_edges_span_no_plane() {
    let tol = tol();
    let along_x = Line::new(ORIGIN, X).expect("along X");
    let along_y = Line::new(v(40.0, 0.0, 20.0), Y).expect("along Y");
    assert_refuses(
        plane_through_lines(&along_x, &along_y, &tol),
        DatumFailure::NotCoplanar,
    );
}

#[test]
fn two_edges_through_a_corner_give_their_plane() {
    let tol = tol();
    let along_x = Line::new(ORIGIN, X).expect("along X");
    let along_y = Line::new(ORIGIN, Y).expect("along Y");
    let p = plane_through_lines(&along_x, &along_y, &tol).expect("two edges through a corner");
    assert_close(p.normal, Z, 1e-15);
    assert_close(p.x, X, 1e-15);
    assert_close(p.origin, ORIGIN, 1e-12);
}

#[test]
fn three_box_corners_give_their_plane() {
    let tol = tol();
    let p = plane_through_points(
        v(0.0, 0.0, 20.0),
        v(40.0, 0.0, 20.0),
        v(40.0, 30.0, 0.0),
        &tol,
    )
    .expect("three box corners");
    let s = 13f64.sqrt();
    assert_close(p.normal, v(0.0, 2.0 / s, 3.0 / s), 1e-15);
    assert_close(p.x, X, 1e-15);
    assert_close(p.origin, v(0.0, 0.0, 20.0), 1e-12);
    assert!(p.normal.dot(v(0.0, 30.0, 0.0) - p.origin).abs() < 1e-12);
}

/// Four corners of a 10 mm square, each 0.1 mm off its plane by turns: the plane is the square's,
/// every distance is 0.1.
#[test]
fn points_off_a_square_by_turns_give_the_squares_plane() {
    let tol = tol();
    let points = [
        v(0.0, 0.0, 5.1),
        v(10.0, 0.0, 4.9),
        v(10.0, 10.0, 5.1),
        v(0.0, 10.0, 4.9),
    ];
    let fit = plane_nearest_points(&points, &tol).expect("four corners");
    assert_close(fit.plane.origin, v(5.0, 5.0, 5.0), 1e-12);
    assert_close(fit.plane.normal, Z, 1e-12);
    assert_close(fit.plane.x, X, 1e-12);
    assert!((fit.rms - 0.1).abs() < 1e-12, "rms {}", fit.rms);
    assert!((fit.largest - 0.1).abs() < 1e-12, "largest {}", fit.largest);
}

/// Three points: the plane through them as it always was, at the first, x towards the second,
/// facing by their order, with nothing off it.
#[test]
fn three_points_are_fitted_by_the_plane_through_them() {
    let tol = tol();
    let [a, b, c] = [v(1.0, 2.0, 3.0), v(1.0, 9.0, 3.0), v(8.0, 2.0, 3.0)];
    let fit = plane_nearest_points(&[a, b, c], &tol).expect("three points");
    assert_eq!(
        fit,
        FittedPlane {
            plane: plane_through_points(a, b, c, &tol).expect("three points"),
            rms: 0.0,
            largest: 0.0
        }
    );
    assert_close(fit.plane.origin, a, 0.0);
    assert_close(fit.plane.x, Y, 1e-15);
    assert_close(fit.plane.normal, v(0.0, 0.0, -1.0), 1e-15);
}

/// The order of four or more points gives the side and the direction, as that of three does; the
/// second point, a hair from the first, gives neither.
#[test]
fn a_fitted_plane_faces_by_the_order_of_the_points() {
    let tol = tol();
    let a = v(3.0, 0.0, 0.0);
    let near = v(3.0, 0.0, 0.01);
    let [b, c, d] = [v(3.0, 8.0, 0.0), v(3.0, 8.0, 6.0), v(3.0, 0.0, 6.0)];
    for (points, x, normal) in [
        ([a, near, b, c, d], Y, X),
        ([a, near, d, c, b], Z, v(-1.0, 0.0, 0.0)),
    ] {
        let fit = plane_nearest_points(&points, &tol).expect("a wall");
        assert_close(fit.plane.x, x, 1e-12);
        assert_close(fit.plane.normal, normal, 1e-12);
        assert!(fit.largest < 1e-12);
    }
}

/// A second point straight above the first is on the plane's normal: the direction comes from the
/// next one.
#[test]
fn a_fitted_plane_takes_no_direction_from_a_point_above_the_first() {
    let points = [
        ORIGIN,
        v(0.0, 0.0, 2.0),
        v(4.0, 0.0, 1.0),
        v(-4.0, 0.0, 1.0),
        v(0.0, 4.0, 1.0),
        v(0.0, -4.0, 1.0),
    ];
    let fit = plane_nearest_points(&points, &tol()).expect("a flat cross");
    assert_close(fit.plane.origin, Z, 1e-12);
    assert_close(fit.plane.normal, Z, 1e-12);
    assert_close(fit.plane.x, X, 1e-12);
    assert!((fit.largest - 1.0).abs() < 1e-12);
}

/// Points turned and moved together take the whole frame with them, whichever way it then faces.
#[test]
fn a_fitted_plane_turns_with_its_points() {
    let tol = tol();
    // Two of these are as far off the line from the first to the second, on either side of it.
    let points = [
        v(0.0, 0.0, 5.1),
        v(10.0, 10.0, 5.1),
        v(0.0, 10.0, 4.9),
        v(10.0, 0.0, 4.9),
        v(5.0, 5.0, 5.0),
    ];
    let before = plane_nearest_points(&points, &tol).expect("before").plane;
    for degrees in (0..360).step_by(15) {
        let (sin, cos) = det::sin_cos(f64::from(degrees).to_radians());
        // About x, then about z.
        let turn = |p: Vec3| {
            let q = v(p.x, p.y * cos - p.z * sin, p.y * sin + p.z * cos);
            v(q.x * cos - q.y * sin, q.x * sin + q.y * cos, q.z)
        };
        let shift = v(7.0, -20.0, 100.0);
        let moved = points.map(|p| turn(p) + shift);
        let after = plane_nearest_points(&moved, &tol).expect("after").plane;
        assert_close(after.origin, turn(before.origin) + shift, 1e-9);
        assert_close(after.normal, turn(before.normal), 1e-9);
        assert_close(after.x, turn(before.x), 1e-9);
    }
}

#[test]
fn a_fitted_plane_refuses_a_line_a_spot_and_two_points() {
    let tol = tol();
    let line = [1.0, 2.0, 5.0, 9.0].map(|t| v(t, t, t));
    for points in [&line[..], &line[..3], &[X, X, X, X]] {
        assert_refuses(
            plane_nearest_points(points, &tol),
            DatumFailure::CollinearPoints,
        );
    }
    assert_refuses(
        plane_nearest_points(&[X, X, X], &tol),
        DatumFailure::CoincidentPoints,
    );
    assert!(plane_nearest_points(&[X, Y], &tol).is_err());
}

#[test]
fn collinear_points_refuse() {
    let tol = tol();
    let a = v(0.0, 0.0, 0.0);
    let b = v(10.0, 10.0, 10.0);
    let c = v(20.0, 20.0, 20.0);
    assert_refuses(
        plane_through_points(a, b, c, &tol),
        DatumFailure::CollinearPoints,
    );
}

#[test]
fn coincident_points_refuse() {
    let tol = tol();
    let a = v(1.0, 2.0, 3.0);
    let c = v(4.0, 5.0, 6.0);
    assert_refuses(
        plane_through_points(a, a, c, &tol),
        DatumFailure::CoincidentPoints,
    );
    assert_refuses(
        line_through_points(a, a, &tol),
        DatumFailure::CoincidentPoints,
    );
}

#[test]
fn a_point_on_the_axis_refuses() {
    let tol = tol();
    let z_axis = Line::new(ORIGIN, Z).expect("Z axis");
    assert_refuses(
        plane_through_line_and_point(&z_axis, v(0.0, 0.0, 50.0), &tol),
        DatumFailure::PointOnAxis,
    );
    let p = plane_through_line_and_point(&z_axis, v(5.0, 0.0, 0.0), &tol).expect("off the axis");
    assert_close(p.normal, Y, 1e-15);
}

#[test]
fn the_midplane_of_a_plane_with_itself_is_the_plane() {
    let tol = tol();
    let xy = plane_xy();
    let m = midplane(&xy, &xy, &tol).expect("a plane with itself");
    assert_close(m.origin, ORIGIN, 1e-12);
    assert_close(m.normal, Z, 1e-15);
    assert_close(m.x, X, 1e-15);
}

#[test]
fn the_midplane_of_parallel_planes_is_half_way() {
    let tol = tol();
    let z10 = Plane::from_normal(v(0.0, 0.0, 10.0), Z).expect("z=10");
    let m = midplane(&plane_xy(), &z10, &tol).expect("parallel planes");
    assert_close(m.origin, v(0.0, 0.0, 5.0), 1e-12);
    assert_close(m.normal, Z, 1e-15);
    assert_close(m.x, X, 1e-15);
}

#[test]
fn the_midplane_of_meeting_planes_bisects() {
    let tol = tol();
    let xz = Plane::from_normal(ORIGIN, Y).expect("XZ");
    let m = midplane(&plane_xy(), &xz, &tol).expect("meeting planes");
    let s = 2f64.sqrt();
    assert_close(m.normal, v(0.0, -1.0 / s, 1.0 / s), 1e-15);
    assert!(
        (m.x.dot(X).abs() - 1.0).abs() < 1e-15,
        "x is {:?}, not along X",
        m.x
    );
    assert!(m.normal.dot(m.x).abs() < 1e-15);
}

#[test]
fn a_perpendicular_plane_through_a_diagonal() {
    let tol = tol();
    let diagonal = Line::new(ORIGIN, v(1.0, 1.0, 0.0)).expect("the diagonal");
    let p = plane_perpendicular_through_line(&plane_xy(), &diagonal, &tol).expect("square plane");
    let s = 2f64.sqrt();
    assert_close(p.normal, v(1.0 / s, -1.0 / s, 0.0), 1e-15);
    assert_close(p.x, v(1.0 / s, 1.0 / s, 0.0), 1e-15);
}

#[test]
fn a_line_square_to_the_plane_refuses() {
    let tol = tol();
    let z_axis = Line::new(ORIGIN, Z).expect("Z axis");
    assert_refuses(
        plane_perpendicular_through_line(&plane_xy(), &z_axis, &tol),
        DatumFailure::LineSquareToPlane,
    );
}

#[test]
fn xy_turned_30_degrees_about_x() {
    let turned = plane_at_angle(
        &plane_xy(),
        &Line::new(ORIGIN, X).expect("X"),
        std::f64::consts::FRAC_PI_6,
    )
    .expect("a turn about X");
    assert_close(turned.normal, v(0.0, -0.5, 3f64.sqrt() / 2.0), 1e-15);
}

#[test]
fn xy_turned_about_its_own_normal_is_xy() {
    let turned = plane_at_angle(&plane_xy(), &Line::new(ORIGIN, Z).expect("Z"), 0.3)
        .expect("a turn about Z");
    assert_close(turned.normal, Z, 1e-15);
}

#[test]
fn a_turn_is_about_the_world_axis() {
    let p = Plane::new(ORIGIN, Y, X).expect("normal Y, x X");
    let turned = plane_at_angle(
        &p,
        &Line::new(ORIGIN, Z).expect("Z"),
        std::f64::consts::FRAC_PI_2,
    )
    .expect("a quarter turn about Z");
    assert_close(turned.normal, v(-1.0, 0.0, 0.0), 1e-15);
    assert_close(turned.x, Y, 1e-15);
}

#[test]
fn constructors_make_unit_frames() {
    let p = Plane::new(ORIGIN, v(0.0, 0.0, 2.0), v(3.0, 0.0, 1.0)).expect("a frame");
    assert_close(p.normal, Z, 1e-15);
    assert_close(p.x, X, 1e-15);
    let along = Plane::new(ORIGIN, Z, v(0.0, 0.0, 4.0));
    assert_refuses(along, DatumFailure::NoDirection);
    assert_refuses(Line::new(ORIGIN, ORIGIN), DatumFailure::NoDirection);
    let from_axes = Plane::from_axes(ORIGIN, X, -Z).expect("X and -Z");
    assert_close(from_axes.normal, Y, 1e-15);
}

#[test]
fn centroid_of_two_points() {
    let c = centroid(&[ORIGIN, v(2.0, 4.0, 6.0)]).expect("two points");
    assert_close(c, v(1.0, 2.0, 3.0), 1e-12);
    let one = centroid(&[ORIGIN]).expect_err("one point");
    assert!(matches!(one, SolidError::InvalidInput { .. }));
}

#[test]
fn nearest_point_ties_to_the_lowest_index() {
    let points = [v(1.0, 0.0, 0.0), v(-1.0, 0.0, 0.0), v(0.0, 5.0, 0.0)];
    let (index, distance) = nearest_point(&points, ORIGIN).expect("three points");
    assert_eq!(index, 0);
    assert!((distance - 1.0).abs() < 1e-15);
    assert_refuses(nearest_point(&[], ORIGIN), DatumFailure::NoPoints);
}

#[test]
fn a_non_finite_coordinate_is_invalid_input() {
    let tol = tol();
    let bad = line_through_points(v(f64::NAN, 0.0, 0.0), X, &tol).expect_err("NaN");
    assert!(matches!(bad, SolidError::InvalidInput { .. }));
}

/// Three planes through the origin whose normals pass every tilt decision (no pair parallel, the
/// third not parallel to the first two's line) while their determinant is 7e-13: below the
/// kernel's `EFF_ZERO`, which a second decision in `intersect_three_planes` would refuse.
#[test]
fn three_planes_with_a_small_determinant_meet_in_the_origin() {
    let tol = tol();
    let a = Plane::from_normal(ORIGIN, Z).expect("a");
    let b = Plane::from_normal(ORIGIN, v(det::sin(1e-6), 0.0, det::cos(1e-6))).expect("b");
    let c = Plane::from_normal(ORIGIN, v(1.0, 1e-6, 1.0)).expect("c");
    let p = three_planes(&a, &b, &c, &tol).expect("the planes meet in a point");
    assert_close(p, ORIGIN, 1e-12);
}

/// Tilts whose sine times the extent exceeds the linear tolerance are decided by the tolerance
/// alone: the kernel's own `EFF_ZERO_SQ` and `1e-12` cuts must not refuse them again.
#[test]
fn planes_meet_where_the_tolerance_says_they_meet() {
    let tol = Tolerances {
        linear: 1e-9,
        reach: 1e4,
    };
    let a = plane_xy();
    let b = Plane::from_normal(ORIGIN, v(0.0, -5e-13, 1.0)).expect("b");
    let l = planes_meet(&a, &b, &tol).expect("a tilt of 5e-13 over 1e4 is past 1e-9");
    assert_close(l.direction, X, 1e-12);
    assert_close(l.origin, ORIGIN, 1e-12);
}

#[test]
fn a_line_meets_a_plane_at_a_grazing_angle() {
    let tol = Tolerances {
        linear: 1e-9,
        reach: 1e4,
    };
    let plane = Plane::from_normal(v(0.0, 0.0, 1.0), Z).expect("z=1");
    let line = Line::new(ORIGIN, v(1.0, 0.0, 5e-13)).expect("a grazing line");
    let p = line_meets_plane(&line, &plane, &tol).expect("5e-13 over 1e4 is past 1e-9");
    assert!((p.z - 1.0).abs() < 1e-9, "{p:?}");
    assert!((p.x / 2e12 - 1.0).abs() < 1e-9, "{p:?}");
}

#[test]
fn a_plane_through_points_closer_than_the_kernels_zero_is_accepted() {
    let tol = Tolerances {
        linear: 1e-9,
        reach: 1e4,
    };
    let p = plane_through_points(ORIGIN, v(2e-9, 0.0, 0.0), v(0.0, 2e-9, 0.0), &tol)
        .expect("points 2e-9 apart are past a tolerance of 1e-9");
    assert_close(p.normal, Z, 1e-15);
    assert_close(p.x, X, 1e-15);
}

/// Two planes 10 apart with normals 1e-3 apart (same side) meet far away; the bisector between
/// them is the one that tends to the parallel midplane: here at x = 0 it is at
/// `z = 10 cos / (1 + cos)`, just under 5.
#[test]
fn the_midplane_of_nearly_parallel_planes_is_between_them() {
    let tol = tol();
    let theta = 1e-3f64;
    let b =
        Plane::from_normal(v(0.0, 0.0, 10.0), v(det::sin(theta), 0.0, det::cos(theta))).expect("b");
    let m = midplane(&plane_xy(), &b, &tol).expect("the planes meet far away");
    let z = m.origin.z + m.normal.x * m.origin.x / m.normal.z;
    let want = 10.0 * det::cos(theta) / (1.0 + det::cos(theta));
    assert!((z - want).abs() < 1e-7, "{z} is not {want}");
    assert!(m.normal.z > 0.0 && m.normal.x > 0.0, "{:?}", m.normal);
}

/// Planes whose normals face each other keep SolidCraft's rule: the normal is `na - nb`.
#[test]
fn the_midplane_of_facing_planes_is_na_minus_nb() {
    let tol = tol();
    let theta = 1e-3f64;
    let b = Plane::from_normal(v(0.0, 0.0, 10.0), v(det::sin(theta), 0.0, -det::cos(theta)))
        .expect("b");
    let m = midplane(&plane_xy(), &b, &tol).expect("the planes meet far away");
    let want = (Z - b.normal).unitize().expect("a direction");
    assert_close(m.normal, want, 1e-15);
}

#[test]
fn a_plane_through_a_point_keeps_its_base_frame() -> Result<()> {
    // a tilted base: normal (0, 0.6, 0.8), x along X, origin (1,2,3); through (4,5,6) the
    // origin moves (p - o) . n = 0.6 * 3 + 0.8 * 3 = 4.2 along the normal, to (1, 4.52, 6.36)
    let base = Plane::new(v(1.0, 2.0, 3.0), v(0.0, 0.6, 0.8), v(1.0, 0.0, 0.0))?;
    let p = plane_through_point(&base, v(4.0, 5.0, 6.0))?;
    // the unitised normal, then the dot, the product and the sum on coordinates up to 6
    let rounding = crate::nurbs::math::gamma(12) * 6.0;
    assert!(
        (p.origin - v(1.0, 4.52, 6.36)).length() <= rounding,
        "{:?}",
        p.origin
    );
    assert_eq!((p.normal, p.x), (base.normal, base.x));
    let bad = plane_through_point(&base, v(f64::NAN, 0.0, 0.0)).err();
    assert_eq!(
        bad.map(|e| e.kind()),
        Some(crate::error::ErrorKind::InvalidInput)
    );
    Ok(())
}

// ---- a plane along a path ----------------------------------------------------------------

/// [`plane_along_path`] on the directions [`path_directions`] reads from `direction_at`.
fn along(
    origin: Point3,
    tangent: Vec3,
    walls: &[Vec3],
    direction_at: impl FnMut(f64) -> Option<Vec3>,
) -> Result<Plane> {
    plane_along_path(
        origin,
        tangent,
        walls,
        &path_directions(direction_at),
        &tol(),
    )
}

/// The direction `s` of the way round the unit circle in XY from (1, 0, 0): anticlockwise about
/// +Z, or clockwise.
fn round(s: f64, anticlockwise: bool) -> Vec3 {
    let (sin, cos) = det::sin_cos(std::f64::consts::TAU * s);
    if anticlockwise {
        v(-sin, cos, 0.0)
    } else {
        v(-sin, -cos, 0.0)
    }
}

#[test]
fn a_plane_along_a_circle_faces_out_whichever_way_round() {
    let ccw = along(X, Y, &[], |s| Some(round(s, true))).expect("anticlockwise");
    assert_close(ccw.normal, X, 1e-12);
    assert_close(ccw.x, Y, 1e-12);
    let cw = along(X, -Y, &[], |s| Some(round(s, false))).expect("clockwise");
    assert_close(cw.normal, X, 1e-12);
    assert_close(cw.x, -Y, 1e-12);
    // A quarter of the way round, at (0, 1, 0), running along -X.
    let quarter = along(Y, -X, &[], |s| Some(round(s, true))).expect("a quarter round");
    assert_close(quarter.normal, Y, 1e-12);
}

#[test]
fn a_plane_along_an_s_stands_square_to_the_plane_it_bends_in() {
    // y = sin 2πx for x from 0 to 1 bends one way and then the other as much: at its middle
    // (an inflection) the plane holds the tangent and stands square to XY.
    let tau = std::f64::consts::TAU;
    let tangent = v(1.0, -tau, 0.0);
    let p = along(v(0.5, 0.0, 0.0), tangent, &[], |s| {
        Some(v(1.0, tau * det::cos(tau * s), 0.0))
    })
    .expect("an S has a plane");
    assert!(
        p.normal.z.abs() < 1e-12 && p.normal.dot(tangent).abs() < 1e-12,
        "{p:?}"
    );
}

#[test]
fn a_straight_path_has_no_plane_to_lie_in() {
    assert_refuses(
        along(ORIGIN, X, &[], |_| Some(X)),
        DatumFailure::NoDirection,
    );
    assert_refuses(
        along(X, ORIGIN, &[], |s| Some(round(s, true))),
        DatumFailure::NoDirection,
    );
    // A path with no direction anywhere reads none, and turns in no plane either.
    assert!(path_directions(|_| None).is_empty());
    assert_refuses(along(ORIGIN, X, &[], |_| None), DatumFailure::NoDirection);
}

#[test]
fn a_tangent_square_to_the_paths_plane_is_refused() {
    assert_refuses(
        along(X, Z, &[], |s| Some(round(s, true))),
        DatumFailure::LineSquareToPlane,
    );
}

#[test]
fn a_plane_along_a_holes_rim_faces_out_of_the_material() {
    // The circle as a hole's rim: the hole's wall faces in, towards the axis (-X at (1, 0, 0)),
    // so the plane against it faces in too. A face more than 60° from the plane's normal (the
    // part's top face, Z, or one 70° off) does not decide, nor does one not finite.
    let hole = along(X, Y, &[Z, -X, v(f64::NAN, 0.0, 0.0)], |s| {
        Some(round(s, true))
    })
    .expect("a hole's rim");
    assert_close(hole.normal, -X, 1e-12);
    let (s70, c70) = det::sin_cos(70f64.to_radians());
    let steep =
        along(X, Y, &[v(-c70, 0.0, s70)], |s| Some(round(s, true))).expect("a face far off");
    assert_close(steep.normal, X, 1e-12);
}

/// The direction `s` of the way round a stadium (a 100 × 2 slot: straight sides along X at
/// y = ±1, half circles of radius 1 at x = ±50) from (-50, -1, 0), anticlockwise about +Z, by
/// length.
fn stadium(s: f64) -> Vec3 {
    let pi = std::f64::consts::PI;
    let l = s.clamp(0.0, 1.0) * (200.0 + 2.0 * pi);
    let arc = |a: f64| {
        let (sin, cos) = det::sin_cos(a);
        v(-sin, cos, 0.0)
    };
    if l < 100.0 {
        X
    } else if l < 100.0 + pi {
        arc(l - 100.0 - pi / 2.0)
    } else if l < 200.0 + pi {
        -X
    } else {
        arc(l - 200.0 - pi + pi / 2.0)
    }
}

#[test]
fn a_plane_along_a_slot_faces_out_though_an_end_turns_within_one_step() {
    // Each half circle (π long of 200 + 2π) turns half a turn within one of the first even
    // steps, which reads no way round until the step is halved.
    let ccw = along(v(0.0, -1.0, 0.0), X, &[], |s| Some(stadium(s))).expect("anticlockwise");
    assert_close(ccw.normal, -Y, 1e-12);
    let cw = along(v(0.0, -1.0, 0.0), -X, &[], |s| Some(-stadium(1.0 - s))).expect("clockwise");
    assert_close(cw.normal, -Y, 1e-12);
}
