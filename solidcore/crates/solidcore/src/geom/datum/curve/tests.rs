//! Tests of the curve datums. Cases from the 32 kernel cases (`kernel_cases`):
//! `cov-axis-edge-refuses-a-circular-edge` is `NotStraight` (`a_circle_is_not_straight`);
//! `cov-point-along-path-past-the-end` is `PastEnd` (`past_the_end_refuses`); the three
//! along-path cases are `a_quarter_of_a_line`, `a_third_of_a_quarter_arc` and
//! `the_middle_of_a_symmetric_bezier`.

use super::*;
use crate::curve::from_parameters::from_parameters;
use crate::error::ErrorKind;
use crate::eval::Frame;
use crate::{eval, Kernel};

fn frame(origin: [f64; 3], x_axis: [f64; 3], y_axis: [f64; 3]) -> Frame {
    Frame {
        origin,
        x_axis,
        y_axis,
    }
}

fn bezier_points() -> Vec<[f64; 3]> {
    vec![
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [3.0, 0.0, 0.0],
        [4.0, 0.0, 0.0],
    ]
}

fn cubic(points: Vec<[f64; 3]>) -> eval::Curve {
    eval::Curve::Spline {
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        points,
    }
}

fn refusal(result: Result<Line>) -> Option<DatumFailure> {
    result.err().and_then(|e| e.datum_failure().copied())
}

#[test]
fn a_line_label_is_its_line() -> Result<()> {
    let k = Kernel::default();
    let tol = Tolerances::of_model(&k);
    let edge = eval::Curve::Line {
        start: [0.0, 30.0, 20.0],
        end: [40.0, 30.0, 20.0],
    };
    let line = line_of(&edge, &tol)?;
    assert_eq!(line.origin, Point3::new(0.0, 30.0, 20.0));
    assert_eq!(line.direction, Vec3::new(1.0, 0.0, 0.0));
    Ok(())
}

#[test]
fn a_degenerate_line_has_no_direction() {
    let k = Kernel::default();
    let tol = Tolerances::of_model(&k);
    let edge = eval::Curve::Line {
        start: [5.0, 5.0, 5.0],
        end: [5.0, 5.0, 5.0],
    };
    assert_eq!(
        refusal(line_of(&edge, &tol)),
        Some(DatumFailure::NoDirection)
    );
}

#[test]
fn a_circle_is_not_straight() {
    let k = Kernel::default();
    let tol = Tolerances::of_model(&k);
    let edge = eval::Curve::Circle {
        frame: frame([60.0, 0.0, 10.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        radius: 5.0,
    };
    assert_eq!(
        refusal(line_of(&edge, &tol)),
        Some(DatumFailure::NotStraight)
    );
}

#[test]
fn a_spline_on_a_line_is_that_line() -> Result<()> {
    let k = Kernel::default();
    let tol = Tolerances::of_model(&k);
    let line = line_of(&cubic(bezier_points()), &tol)?;
    assert_eq!(line.origin, Point3::new(0.0, 0.0, 0.0));
    assert_eq!(line.direction, Vec3::new(1.0, 0.0, 0.0));
    Ok(())
}

#[test]
fn a_spline_a_hair_off_its_chord_is_a_line_and_one_a_millimetre_off_is_not() {
    let k = Kernel::default();
    let tol = Tolerances::of_model(&k);
    let hair = vec![
        [0.0, 0.0, 0.0],
        [1.0, 1e-7, 0.0],
        [3.0, 0.0, 0.0],
        [4.0, 0.0, 0.0],
    ];
    assert!(line_of(&cubic(hair), &tol).is_ok());
    let off = vec![
        [0.0, 0.0, 0.0],
        [1.0, 1e-3, 0.0],
        [3.0, 0.0, 0.0],
        [4.0, 0.0, 0.0],
    ];
    assert_eq!(
        refusal(line_of(&cubic(off), &tol)),
        Some(DatumFailure::NotStraight)
    );
}

#[test]
fn a_rational_spline_on_a_line_is_that_line() -> Result<()> {
    let k = Kernel::default();
    let tol = Tolerances::of_model(&k);
    let weights = [1.0, 2.0, 2.0, 1.0];
    let homogeneous: Vec<[f64; 4]> = bezier_points()
        .into_iter()
        .zip(weights)
        .map(|(p, w)| [p[0] * w, p[1] * w, p[2] * w, w])
        .collect();
    let edge = eval::Curve::RationalSpline {
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        homogeneous,
    };
    let line = line_of(&edge, &tol)?;
    assert_eq!(line.origin, Point3::new(0.0, 0.0, 0.0));
    assert_eq!(line.direction, Vec3::new(1.0, 0.0, 0.0));

    let zero_weight = eval::Curve::RationalSpline {
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        homogeneous: vec![
            [0.0, 0.0, 0.0, 1.0],
            [0.0, 0.0, 0.0, 0.0],
            [3.0, 0.0, 0.0, 1.0],
            [4.0, 0.0, 0.0, 1.0],
        ],
    };
    let err = line_of(&zero_weight, &tol).err();
    assert_eq!(err.map(|e| e.kind()), Some(ErrorKind::InvalidInput));
    Ok(())
}

#[test]
fn a_circle_label_is_its_circle() -> Result<()> {
    let fr = frame([60.0, 0.0, 10.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let label = circle_of(&eval::Curve::Circle {
        frame: fr.clone(),
        radius: 5.0,
    })?;
    assert_eq!(label.centre, Point3::new(60.0, 0.0, 10.0));
    assert_eq!(label.axis, Vec3::new(0.0, 0.0, 1.0));
    assert_eq!(label.radius, 5.0);

    let oval = eval::Curve::Ellipse {
        frame: fr.clone(),
        radii: [5.0, 6.0],
    };
    let oval_refusal = circle_of(&oval)
        .err()
        .and_then(|e| e.datum_failure().copied());
    assert_eq!(oval_refusal, Some(DatumFailure::NotCircular));
    Ok(())
}

/// A rational quadratic quarter of the ellipse of radii `radius_x`, `radius_y` in XY, from
/// (`radius_x`, 0) counter-clockwise to (0, `radius_y`): the weight `1/√2` at the middle control
/// point makes a quarter circle when the radii agree.
fn quarter_ellipse_nurbs(radius_x: f64, radius_y: f64) -> eval::Curve {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    eval::Curve::RationalSpline {
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        homogeneous: vec![
            [radius_x, 0.0, 0.0, 1.0],
            [radius_x * w, radius_y * w, 0.0, w],
            [0.0, radius_y, 0.0, 1.0],
        ],
    }
}

#[test]
fn a_rational_ellipse_is_not_circular() {
    let refusal = circle_of(&quarter_ellipse_nurbs(5.0, 3.0))
        .err()
        .and_then(|e| e.datum_failure().copied());
    assert_eq!(refusal, Some(DatumFailure::NotCircular));
}

#[test]
fn a_straight_spline_is_not_circular() {
    let refusal = circle_of(&cubic(bezier_points()))
        .err()
        .and_then(|e| e.datum_failure().copied());
    assert_eq!(refusal, Some(DatumFailure::NotCircular));
}

#[test]
fn a_quarter_of_a_line() -> Result<()> {
    let k = Kernel::default();
    let tol = Tolerances::of_model(&k);
    let edge = eval::Curve::Line {
        start: [0.0, 0.0, 0.0],
        end: [40.0, 0.0, 0.0],
    };
    let along = point_at_fraction(&k, &edge, [0.0, 1.0], 0.25, &tol)?;
    assert_eq!(along.point, Point3::new(10.0, 0.0, 0.0));
    assert_eq!(along.tangent, Vec3::new(1.0, 0.0, 0.0));
    Ok(())
}

#[test]
fn a_third_of_a_quarter_arc() -> Result<()> {
    let k = Kernel::default();
    let tol = Tolerances::of_model(&k);
    let edge = eval::Curve::Circle {
        frame: frame([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        radius: 10.0,
    };
    let along = point_at_fraction(
        &k,
        &edge,
        [0.0, std::f64::consts::FRAC_PI_2],
        1.0 / 3.0,
        &tol,
    )?;
    let (c30, s30) = (3.0_f64.sqrt() / 2.0, 0.5);
    assert!((along.point - Point3::new(10.0 * c30, 5.0, 0.0)).length() < 1e-12);
    assert!((along.tangent - Vec3::new(-s30, c30, 0.0)).length() < 1e-12);
    Ok(())
}

#[test]
fn past_the_end_refuses() {
    let k = Kernel::default();
    let tol = Tolerances::of_model(&k);
    let edge = eval::Curve::Line {
        start: [0.0, 0.0, 0.0],
        end: [40.0, 0.0, 0.0],
    };
    let past = point_at_fraction(&k, &edge, [0.0, 1.0], 1.5, &tol).err();
    assert_eq!(
        past.and_then(|e| e.datum_failure().copied()),
        Some(DatumFailure::PastEnd { fraction: 1.5 })
    );
    let before = point_at_fraction(&k, &edge, [0.0, 1.0], -0.1, &tol).err();
    assert!(matches!(
        before.and_then(|e| e.datum_failure().copied()),
        Some(DatumFailure::PastEnd { .. })
    ));
    let nan = point_at_fraction(&k, &edge, [0.0, 1.0], f64::NAN, &tol).err();
    assert_eq!(nan.map(|e| e.kind()), Some(ErrorKind::InvalidInput));
}

#[test]
fn the_middle_of_a_symmetric_bezier() -> Result<()> {
    let k = Kernel::default();
    let tol = Tolerances::of_model(&k);
    let edge = cubic(vec![
        [0.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [30.0, 10.0, 0.0],
        [40.0, 0.0, 0.0],
    ]);
    let along = point_at_fraction(&k, &edge, [0.0, 1.0], 0.5, &tol)?;
    assert!((along.point - Point3::new(20.0, 7.5, 0.0)).length() <= along.bound);
    assert!(along.bound <= tol.linear);
    assert!((along.tangent - Vec3::new(1.0, 0.0, 0.0)).length() < 1e-6);

    // A tolerance finer than the certified length can be (its brackets are no narrower than
    // their pieces' rounding, summed) is refused with the floor, not estimated.
    let fine = Tolerances {
        linear: 1e-9,
        reach: tol.reach,
    };
    let refused = point_at_fraction(&k, &edge, [0.0, 1.0], 0.5, &fine).err();
    assert!(matches!(
        refused.and_then(|e| e.datum_failure().copied()),
        Some(DatumFailure::LengthBelowFloor { asked, floor }) if floor > asked
    ));
    Ok(())
}

#[test]
fn the_old_arc_length_solve_is_unchanged() -> Result<()> {
    let k = Kernel::default();
    let edge = cubic(vec![
        [0.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [30.0, 10.0, 0.0],
        [40.0, 0.0, 0.0],
    ]);
    let e = from_parameters(&k, &edge, [0.0, 1.0])?;
    let half = e.curve.length(&k, &e.interval, 1e-9)? / 2.0;
    let found = e.curve.find_parameter_at_arc_length(&k, 0.0, half)?;
    // The base's bits (the end parameter the arc-length solve returned before this change).
    assert_eq!(found.end_param.to_bits(), 4602678819161711828);
    Ok(())
}

#[test]
fn an_accuracy_that_is_not_a_positive_length_is_refused() -> Result<()> {
    let k = Kernel::default();
    let edge = cubic(vec![
        [0.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [30.0, 10.0, 0.0],
        [40.0, 0.0, 0.0],
    ]);
    let e = from_parameters(&k, &edge, [0.0, 1.0])?;
    let zero = e
        .curve
        .find_parameter_at_arc_length_within(&k, 0.0, 1.0, 0.0)
        .err();
    assert_eq!(zero.map(|e| e.kind()), Some(ErrorKind::InvalidInput));
    Ok(())
}

#[test]
fn a_third_of_a_rational_quarter_circle_is_inside_its_enclosure() -> Result<()> {
    let k = Kernel::default();
    let tol = Tolerances::of_model(&k);
    // The exact quarter circle's arc length is known: the point a third of the way along it is
    // at the angle pi/6, whatever the parameterisation of its rational form.
    let edge = quarter_ellipse_nurbs(10.0, 10.0);
    let along = point_at_fraction(&k, &edge, [0.0, 1.0], 1.0 / 3.0, &tol)?;
    let (c30, s30) = (3.0_f64.sqrt() / 2.0, 0.5);
    let exact = Point3::new(10.0 * c30, 10.0 * s30, 0.0);
    // The bound is on the length along the curve, which on a circle is the chord's arc: the
    // chord is no longer than it.
    assert!(
        (along.point - exact).length() <= along.bound,
        "{:?} is {:e} from {exact:?}, past {:e}",
        along.point,
        (along.point - exact).length(),
        along.bound
    );
    assert!(along.bound <= tol.linear, "{:e}", along.bound);
    assert!((along.tangent - Vec3::new(-s30, c30, 0.0)).length() < 1e-5);
    // A finer tolerance encloses the point tighter, and the exact one is still inside.
    let fine = Tolerances {
        linear: 1e-6,
        reach: tol.reach,
    };
    let tight = point_at_fraction(&k, &edge, [0.0, 1.0], 1.0 / 3.0, &fine)?;
    assert!((tight.point - exact).length() <= tight.bound);
    assert!(tight.bound <= fine.linear, "{:e}", tight.bound);
    Ok(())
}

/// The length of the cubic Bezier of `points` from 0 to `t`, by Simpson's rule on 2^16 steps
/// (a reference of the test, accurate far below the tolerance it grades).
fn reference_length(points: &[[f64; 3]], t: f64) -> f64 {
    let speed = |u: f64| {
        let v = 1.0 - u;
        let mut d = [0.0f64; 3];
        for (i, c) in d.iter_mut().enumerate() {
            let p = |j: usize| points[j][i];
            *c =
                3.0 * (v * v * (p(1) - p(0)) + 2.0 * u * v * (p(2) - p(1)) + u * u * (p(3) - p(2)));
        }
        (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
    };
    let n = 1 << 16;
    let h = t / f64::from(n);
    let mut sum = speed(0.0) + speed(t);
    for i in 1..n {
        let weight = if i % 2 == 1 { 4.0 } else { 2.0 };
        sum += weight * speed(h * f64::from(i));
    }
    sum * h / 3.0
}

#[test]
fn a_quarter_of_a_cubic_is_inside_its_enclosure() -> Result<()> {
    let k = Kernel::default();
    let tol = Tolerances::of_model(&k);
    let points = vec![
        [0.0, 0.0, 0.0],
        [10.0, 25.0, 0.0],
        [30.0, -5.0, 0.0],
        [40.0, 10.0, 0.0],
    ];
    let edge = cubic(points.clone());
    let along = point_at_fraction(&k, &edge, [0.0, 1.0], 0.25, &tol)?;
    assert!(along.bound <= tol.linear, "{:e}", along.bound);
    // The reference length of the whole, and the parameter at a quarter of it, enclosed by
    // the same solve with its own bound: the exact point is within both bounds of the datum's.
    let whole = reference_length(&points, 1.0);
    let e = from_parameters(&k, &edge, [0.0, 1.0])?;
    let (t, solve_bound) =
        e.curve
            .find_parameter_at_arc_length_within(&k, 0.0, whole / 4.0, tol.linear / 2.0)?;
    let at = e.curve.evaluate(&k, t.end_param, 0, false, false)?;
    // arcs bound the distance between the points on the curve (a chord is no longer)
    assert!((at[0] - along.point).length() <= along.bound + solve_bound);
    let got = reference_length(&points, t.end_param);
    assert!(
        (got - whole / 4.0).abs() <= solve_bound,
        "{got} is not {} within {solve_bound:e}",
        whole / 4.0,
    );
    Ok(())
}

#[test]
fn the_end_of_a_curve_is_the_fraction_one() -> Result<()> {
    let k = Kernel::default();
    let tol = Tolerances::of_model(&k);
    let edge = cubic(vec![
        [0.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [30.0, 10.0, 0.0],
        [40.0, 0.0, 0.0],
    ]);
    let end = point_at_fraction(&k, &edge, [0.0, 1.0], 1.0, &tol)?;
    assert!((end.point - Point3::new(40.0, 0.0, 0.0)).length() <= end.bound);
    assert!(end.bound <= tol.linear, "{:e}", end.bound);
    let arc = quarter_ellipse_nurbs(10.0, 10.0);
    let end = point_at_fraction(&k, &arc, [0.0, 1.0], 1.0, &tol)?;
    assert!((end.point - Point3::new(0.0, 10.0, 0.0)).length() <= end.bound);
    assert!(end.bound <= tol.linear, "{:e}", end.bound);
    let start = point_at_fraction(&k, &arc, [0.0, 1.0], 0.0, &tol)?;
    assert!((start.point - Point3::new(10.0, 0.0, 0.0)).length() <= start.bound);
    Ok(())
}

#[test]
fn a_parameter_too_coarse_for_the_tolerance_is_not_solved() {
    // Knots at 1e9: neighbouring parameters are 1.2e-7 apart, and the curve moves 40 in 1, so
    // no parameter is within the tolerance's share of the length asked.
    let k = Kernel::default();
    let tol = Tolerances::of_model(&k);
    let lo = 1e9;
    let edge = eval::Curve::Spline {
        knots: vec![lo, lo, lo, lo, lo + 1.0, lo + 1.0, lo + 1.0, lo + 1.0],
        points: bezier_points()
            .into_iter()
            .map(|[x, y, z]| [10.0 * x, 10.0 * y + x * x, z])
            .collect(),
    };
    let refused = point_at_fraction(&k, &edge, [lo, lo + 1.0], 0.5, &tol).err();
    assert_eq!(
        refused.and_then(|e| e.datum_failure().copied()),
        Some(DatumFailure::ArcLengthNotSolved)
    );
}

/// A symmetric cubic `scale` times the 40-long one: the point half way along it is its middle.
fn long_cubic(scale: f64) -> eval::Curve {
    cubic(
        [
            [0.0, 0.0, 0.0],
            [10.0, 10.0, 0.0],
            [30.0, 10.0, 0.0],
            [40.0, 0.0, 0.0],
        ]
        .map(|p| p.map(|c| c * scale))
        .to_vec(),
    )
}

#[test]
fn a_long_cubic_gives_its_middle_at_the_model_tolerance() -> Result<()> {
    let k = Kernel::default();
    let tol = Tolerances::of_model(&k);
    for scale in [10.0, 100.0] {
        let along = point_at_fraction(&k, &long_cubic(scale), [0.0, 1.0], 0.5, &tol)?;
        let middle = Point3::new(20.0 * scale, 7.5 * scale, 0.0);
        assert!(
            (along.point - middle).length() <= along.bound,
            "scale {scale}: {:?}",
            along.point
        );
        assert!(
            along.bound <= tol.linear,
            "scale {scale}: {:e}",
            along.bound
        );
    }
    Ok(())
}
