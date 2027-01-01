//! The point of a free curve nearest a given point, through ops on record curves: on a circle,
//! a line, past a line's end and on a spline, as splines and as Line and Circle records; a point
//! that is not finite refused.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::float_arithmetic
)]

use solidcore_ops::curve::{
    circle, closest_point, closest_point_over, curve_comb, cv_curve, runs_along,
};
use solidcore_ops::measure::point_distance;
use solidcore_ops::Error;
use solidcore_record::brep::{Curve, Frame};

const TOL: f64 = 1e-6;

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    (0..3).all(|k| (a[k] - b[k]).abs() < 1e-8)
}

/// From (12, 16, 0) the circle of radius 10 about the origin is nearest at (6, 8, 0), 10 away.
#[test]
fn a_circle_is_nearest_along_the_radius() {
    let c = circle([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 10.0).unwrap();
    let r = closest_point(&c, [12.0, 16.0, 0.0], TOL).unwrap().unwrap();
    assert!(near(r.point, [6.0, 8.0, 0.0]), "{r:?}");
    assert!((r.distance - 10.0).abs() < 1e-9, "{r:?}");
    assert!((0.0..=1.0).contains(&r.parameter), "{r:?}");
}

/// The line from the origin to (10, 0, 0) on [0, 1]: from (4, 3, 0) the foot of the
/// perpendicular, (4, 0, 0) at 0.4, 3 away; from (15, 3, 0), past its end, the end itself.
#[test]
fn a_line_is_nearest_at_the_foot_of_the_perpendicular_or_its_end() {
    let line = cv_curve(&[[0.0; 3], [10.0, 0.0, 0.0]], 1).unwrap();
    let r = closest_point(&line, [4.0, 3.0, 0.0], TOL).unwrap().unwrap();
    assert!(near(r.point, [4.0, 0.0, 0.0]), "{r:?}");
    assert!((r.parameter - 0.4).abs() < 1e-8, "{r:?}");
    assert!((r.distance - 3.0).abs() < 1e-9, "{r:?}");

    let past = closest_point(&line, [15.0, 3.0, 0.0], TOL)
        .unwrap()
        .unwrap();
    assert!(near(past.point, [10.0, 0.0, 0.0]), "{past:?}");
    assert!((past.parameter - 1.0).abs() < 1e-8, "{past:?}");
    let to_end = point_distance([15.0, 3.0, 0.0], [10.0, 0.0, 0.0]).unwrap();
    assert!((past.distance - to_end.value).abs() < 1e-9, "{past:?}");
}

/// A Line record from the origin to (10, 0, 0): from (4, 3, 0) the foot (4, 0, 0) at 0.4, 3
/// away; past its end, the end at 1.
#[test]
fn a_line_record_is_nearest_at_the_foot_or_its_end() {
    let line = Curve::Line {
        start: [0.0; 3],
        end: [10.0, 0.0, 0.0],
    };
    let r = closest_point(&line, [4.0, 3.0, 0.0], TOL).unwrap().unwrap();
    assert!(near(r.point, [4.0, 0.0, 0.0]), "{r:?}");
    assert!((r.parameter - 0.4).abs() < 1e-8, "{r:?}");
    assert!((r.distance - 3.0).abs() < 1e-9, "{r:?}");

    let past = closest_point(&line, [15.0, 3.0, 0.0], TOL)
        .unwrap()
        .unwrap();
    assert!(near(past.point, [10.0, 0.0, 0.0]), "{past:?}");
    assert!((past.parameter - 1.0).abs() < 1e-8, "{past:?}");
}

/// A part of a curve (an edge's interval): the line from the origin to (10, 0, 0) over [0.5, 1]
/// is nearest (4, 3, 0) at its end (5, 0, 0), √10 away; the quarter [0, π/2] of the circle of
/// radius 10 is nearest (12, 16, 0) at (6, 8, 0) inside it and (0, −20, 3) at its end (10, 0, 0),
/// √509 away. Ranges no edge of the curve has are refused.
#[test]
fn a_part_of_a_curve_is_nearest_inside_it_or_at_its_end() {
    let line = Curve::Line {
        start: [0.0; 3],
        end: [10.0, 0.0, 0.0],
    };
    let r = closest_point_over(&line, [0.5, 1.0], [4.0, 3.0, 0.0], TOL)
        .unwrap()
        .unwrap();
    assert!(near(r.point, [5.0, 0.0, 0.0]), "{r:?}");
    // √10
    assert!((r.distance - 3.162_277_660_168_379_5).abs() < 1e-9, "{r:?}");
    let c = Curve::Circle {
        frame: Frame {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        },
        radius: 10.0,
    };
    let quarter = [0.0, std::f64::consts::FRAC_PI_2];
    let r = closest_point_over(&c, quarter, [12.0, 16.0, 0.0], TOL)
        .unwrap()
        .unwrap();
    assert!(near(r.point, [6.0, 8.0, 0.0]), "{r:?}");
    let r = closest_point_over(&c, quarter, [0.0, -20.0, 3.0], TOL)
        .unwrap()
        .unwrap();
    assert!(near(r.point, [10.0, 0.0, 0.0]), "{r:?}");
    // √509
    assert!((r.distance - 22.561_028_345_356_956).abs() < 1e-9, "{r:?}");
    for (curve, range) in [
        (&c, [0.0, 7.0]),
        (&line, [1.0, 1.0]),
        (&line, [f64::NAN, 1.0]),
    ] {
        assert_eq!(
            closest_point_over(curve, range, [1.0, 1.0, 0.0], TOL).err(),
            Some(Error::Argument),
            "{range:?}"
        );
    }
}

/// A Circle record of radius 10 about the origin: from (12, 16, 0) nearest at (6, 8, 0), 10
/// away, its parameter the record's radians from the frame's x axis (atan2(8, 6)).
#[test]
fn a_circle_record_is_nearest_along_the_radius_in_radians() {
    let c = Curve::Circle {
        frame: Frame {
            origin: [0.0; 3],
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        },
        radius: 10.0,
    };
    let r = closest_point(&c, [12.0, 16.0, 0.0], TOL).unwrap().unwrap();
    assert!(near(r.point, [6.0, 8.0, 0.0]), "{r:?}");
    assert!((r.distance - 10.0).abs() < 1e-9, "{r:?}");
    assert!(
        (r.parameter - 0.927_295_218_001_612_2).abs() < 1e-8,
        "{r:?}"
    );

    let below = closest_point(&c, [0.0, -20.0, 3.0], TOL).unwrap().unwrap();
    assert!(near(below.point, [0.0, -10.0, 0.0]), "{below:?}");
    assert!(
        (below.parameter - 3.0 * std::f64::consts::FRAC_PI_2).abs() < 1e-8,
        "{below:?}"
    );
}

/// On a wavy cubic no point the kernel samples along it is nearer than the point found, and
/// the distance given is the point's.
#[test]
fn a_spline_has_no_sampled_point_nearer() {
    let c = cv_curve(
        &[
            [0.0, 0.0, 0.0],
            [10.0, 20.0, 0.0],
            [20.0, -20.0, 5.0],
            [30.0, 20.0, -5.0],
            [40.0, -10.0, 0.0],
            [50.0, 0.0, 0.0],
        ],
        3,
    )
    .unwrap();
    for p in [
        [25.0, 15.0, 3.0],
        [-5.0, 5.0, 0.0],
        [12.0, -30.0, 10.0],
        [55.0, 2.0, -1.0],
    ] {
        let r = closest_point(&c, p, TOL).unwrap().unwrap();
        let own = point_distance(p, r.point).unwrap();
        assert!((own.value - r.distance).abs() < 1e-9, "{p:?} {r:?}");
        let samples = curve_comb(&c, [0.0, 1.0], 401).unwrap();
        for s in samples {
            let d = point_distance(p, s.at).unwrap();
            assert!(r.distance <= d.value + 1e-9, "{p:?} {r:?} {s:?}");
        }
    }
}

/// A point or tolerance that is not finite, or a tolerance that is not positive, is refused.
#[test]
fn a_point_that_is_not_finite_is_refused() {
    let line = cv_curve(&[[0.0; 3], [10.0, 0.0, 0.0]], 1).unwrap();
    for p in [
        [f64::NAN, 0.0, 0.0],
        [0.0, f64::INFINITY, 0.0],
        [0.0, 0.0, f64::NEG_INFINITY],
    ] {
        assert!(
            matches!(closest_point(&line, p, TOL), Err(Error::Argument)),
            "{p:?}"
        );
    }
    for tol in [f64::NAN, 0.0, -1.0] {
        assert!(
            matches!(closest_point(&line, [1.0; 3], tol), Err(Error::Argument)),
            "{tol}"
        );
    }
}

/// A polyline through (0, 0), (10, 0), (0, 1) and (9, 0) whose first two legs take a thousandth of
/// its parameter interval each: the nearest point is found on them as on the third. (5, 3) is
/// 25/√101 = 2.487592975524973 (√101 = 10.04987562112089) from the second leg (on x + 10y = 10, foot (4.752, 0.525)), 2.54 from the third, 3 from the first.
#[test]
fn a_point_on_a_leg_of_little_parameter_is_found_there() {
    let line = Curve::Spline {
        knots: vec![0.0, 0.0, 0.001, 0.002, 1.0, 1.0],
        points: vec![[0.0; 3], [10.0, 0.0, 0.0], [0.0, 1.0, 0.0], [9.0, 0.0, 0.0]],
    };
    for (at, want) in [
        ([10.0, 0.0, 0.0], 0.0),
        ([3.3, 0.0, 0.0], 0.0),
        ([8.0, 0.2, 0.0], 0.0),
        ([9.0, 0.0, 0.0], 0.0),
        ([5.0, 3.0, 0.0], 2.487_592_975_524_973),
    ] {
        let r = closest_point(&line, at, TOL).unwrap().unwrap();
        assert!((r.distance - want).abs() < 1e-6, "{at:?}: {r:?}");
    }
}

/// Along the line from the origin to (10, 0, 0): its own stretch from 2 to 4, however the other line is
/// parametrised, with its middle at 3. Not a stretch past its end, one a hundredth off it, nor one of
/// 1e-7 square to it at its end or straight on from there, which lies all within the tolerance of it.
/// The quarter of a circle runs along the half that holds it, not along the other.
#[test]
fn a_stretch_runs_along_the_edge_that_holds_it() {
    let line = |a: [f64; 3], b: [f64; 3]| cv_curve(&[a, b], 1).unwrap();
    let on = line([0.0; 3], [10.0, 0.0, 0.0]);
    let whole = [0.0, 1.0];
    let along = |a, b| runs_along(&line(a, b), whole, &on, whole, TOL).unwrap();
    assert!(near(
        along([4.0, 0.0, 0.0], [2.0, 0.0, 0.0]).unwrap(),
        [3.0, 0.0, 0.0]
    ));
    assert_eq!(along([8.0, 0.0, 0.0], [12.0, 0.0, 0.0]), None);
    assert_eq!(along([2.0, 0.01, 0.0], [4.0, 0.01, 0.0]), None);
    assert_eq!(along([10.0, 0.0, 0.0], [10.0, 1e-7, 0.0]), None);
    assert_eq!(along([10.0, 0.0, 0.0], [10.0 + 1e-7, 0.0, 0.0]), None);
    // as short, but on it
    assert!(along([5.0, 0.0, 0.0], [5.0 + 1e-7, 0.0, 0.0]).is_some());
    let c = circle([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 10.0).unwrap();
    // (a spline, its parameter from 0 to 1 once round)
    let quarter = |over| runs_along(&c, [0.1, 0.35], &c, over, TOL).unwrap();
    assert!(quarter([0.0, 0.5]).is_some());
    assert_eq!(quarter([0.5, 1.0]), None);
    assert_eq!(
        runs_along(&on, whole, &on, whole, 0.0).err(),
        Some(Error::Argument)
    );
}
