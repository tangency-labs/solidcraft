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
fn large_sketch_ellipse_has_certified_path_stations() {
    let k = Kernel::default();
    let tol = Tolerances::of_model(&k);
    let w = std::f64::consts::FRAC_1_SQRT_2;
    for (a, b) in [(10_000.0, 5_000.0), (4_000.0, 4_000.0), (4_000.0, 2_000.0)] {
        // A sketch represents an ellipse by four rational quadratic quarter arcs.
        let axes = [[a, 0.0], [0.0, b], [-a, 0.0], [0.0, -b], [a, 0.0]];
        let arcs = axes.windows(2).map(|ends| {
            let ([x0, y0], [x1, y1]) = (ends[0], ends[1]);
            eval::Curve::RationalSpline {
                knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                homogeneous: vec![
                    [x0, y0, 0.0, 1.0],
                    [(x0 + x1) * w, (y0 + y1) * w, 0.0, w],
                    [x1, y1, 0.0, 1.0],
                ],
            }
        });
        let arcs: Vec<_> = arcs.collect();
        let path: Vec<_> = arcs.iter().map(|arc| (arc, [0.0, 1.0])).collect();
        // Reflection makes all four quarters equally long. At half length the ellipse
        // reaches its opposite vertex, travelling down. The circle also has linear angle.
        let mut stations = vec![(0.5, Point3::new(-a, 0.0, 0.0), -Vec3::Y, 0.0)];
        if a == b {
            stations.push((
                0.125,
                Point3::new(a * w, a * w, 0.0),
                Vec3::new(-w, w, 0.0),
                0.0,
            ));
        } else if a == 4_000.0 {
            // Reflect the 0.1 station across X. Independently integrate the analytic
            // speed b * sqrt(1 + 3 sin² θ) and solve for 0.4 of its quarter length.
            // Composite Simpson with 8192 panels on [0, π/2] and |f''''| < 273 b
            // bounds the integration error below 1e-11 mm. Allow 1e-9 mm for rounding.
            stations.push((
                0.9,
                Point3::new(2822.734355209418, -1417.0542297245076, 0.0),
                Vec3::new(0.8951445319035723, 0.4457760278470955, 0.0),
                1e-9,
            ));
        }
        for (fraction, point, tangent, reference_error) in stations {
            let along = point_at_fraction_of_chain(&k, &path, fraction, &tol)
                .unwrap_or_else(|e| panic!("ellipse {a} x {b}, fraction {fraction}: {e}"));
            let distance = along.bound + reference_error;
            assert!((along.point - point).length() <= distance, "{along:?}");
            assert!(along.bound <= tol.linear, "{along:?}");
            // The maximum curvature is a/b², so the tangent rotates by at most
            // that times the length error. Allow rounding of the test's unit vector.
            let tangent_bound = a / (b * b) * distance + gamma(32);
            assert!(
                (along.tangent - tangent).length() <= tangent_bound,
                "{along:?}"
            );
        }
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
    // their pieces' rounding, summed) is refused with the floor, not estimated. Simpson's rule
    // brackets this cubic to a half-width of 2.0e-10 (measured), so 1e-9 is reached; the
    // floor, 1.9e-10, is still about twice 1e-10.
    let fine = Tolerances {
        linear: 1e-10,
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

/// A line of 10 along X, then the quarter arc of radius 10 that leaves it tangent, turning
/// up into Y: total length 10 + 5 pi.
fn line_then_arc() -> (eval::Curve, eval::Curve) {
    (
        eval::Curve::Line {
            start: [0.0, 0.0, 0.0],
            end: [10.0, 0.0, 0.0],
        },
        // centre (10,10,0); from (10,0,0) at angle -pi/2 to (20,10,0) at 0
        eval::Curve::Circle {
            frame: frame([10.0, 10.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            radius: 10.0,
        },
    )
}

/// The rounding of a unit tangent made of one angle's sine and cosine: a sum of two products
/// and a normalisation, each a few rounded operations ([`CIRCLE_ROUNDED_OPS`] bounds them).
fn tangent_rounding() -> f64 {
    gamma(CIRCLE_ROUNDED_OPS)
}

#[test]
fn a_chain_point_is_on_the_piece_its_length_falls_in() -> Result<()> {
    use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI};
    let k = Kernel::default();
    let tol = Tolerances::of_model(&k);
    let (line, arc) = line_then_arc();
    let pieces = [(&line, [0.0, 1.0]), (&arc, [-FRAC_PI_2, 0.0])];
    let total = 10.0 + 5.0 * PI;
    let radius = 10.0;
    // the arc's point and unit tangent `s` along it from the join
    let on_arc = |s: f64| {
        let a = s / radius;
        (
            Point3::new(
                10.0 + radius * det::sin(a),
                10.0 - radius * det::cos(a),
                0.0,
            ),
            Vec3::new(det::cos(a), det::sin(a), 0.0),
        )
    };
    // on the line: 5 along
    let a = point_at_fraction_of_chain(&k, &pieces, 5.0 / total, &tol)?;
    assert!((a.point - Point3::new(5.0, 0.0, 0.0)).length() <= a.bound);
    assert!((a.tangent - Vec3::new(1.0, 0.0, 0.0)).length() <= tangent_rounding());
    assert!(a.bound <= tol.linear);
    // at the join, and a hundredth either side of it
    let join = point_at_fraction_of_chain(&k, &pieces, 10.0 / total, &tol)?;
    assert!((join.point - Point3::new(10.0, 0.0, 0.0)).length() <= join.bound);
    let before = point_at_fraction_of_chain(&k, &pieces, 9.99 / total, &tol)?;
    assert!((before.point - Point3::new(9.99, 0.0, 0.0)).length() <= before.bound);
    let after = point_at_fraction_of_chain(&k, &pieces, 10.01 / total, &tol)?;
    let (p, d) = on_arc(0.01);
    assert!((after.point - p).length() <= after.bound);
    // the tangent turns by the arc's error over its radius, and its own rounding
    assert!((after.tangent - d).length() <= after.bound / radius + tangent_rounding());
    // half way round the arc
    let b = point_at_fraction_of_chain(&k, &pieces, (10.0 + 2.5 * PI) / total, &tol)?;
    let (p, d) = on_arc(2.5 * PI);
    assert!((b.point - p).length() <= b.bound);
    assert!((b.tangent - d).length() <= b.bound / radius + tangent_rounding());
    assert!((d - Vec3::new(FRAC_1_SQRT_2, FRAC_1_SQRT_2, 0.0)).length() <= tangent_rounding());
    // the ends
    let start = point_at_fraction_of_chain(&k, &pieces, 0.0, &tol)?;
    assert!(start.point.length() <= start.bound);
    let end = point_at_fraction_of_chain(&k, &pieces, 1.0, &tol)?;
    assert!((end.point - Point3::new(20.0, 10.0, 0.0)).length() <= end.bound);
    // past the end
    let past = point_at_fraction_of_chain(&k, &pieces, 1.5, &tol).err();
    assert_eq!(
        past.and_then(|e| e.datum_failure().copied()),
        Some(DatumFailure::PastEnd { fraction: 1.5 })
    );
    Ok(())
}

#[test]
fn a_chain_with_a_gap_is_refused_naming_the_piece() {
    let k = Kernel::default();
    let tol = Tolerances::of_model(&k);
    let a = eval::Curve::Line {
        start: [0.0, 0.0, 0.0],
        end: [10.0, 0.0, 0.0],
    };
    // starts 1 past where the first ends
    let b = eval::Curve::Line {
        start: [11.0, 0.0, 0.0],
        end: [21.0, 0.0, 0.0],
    };
    let refused = point_at_fraction_of_chain(&k, &[(&a, [0.0, 1.0]), (&b, [0.0, 1.0])], 0.5, &tol)
        .err()
        .and_then(|e| e.datum_failure().copied());
    assert_eq!(refused, Some(DatumFailure::ChainNotConnected { after: 0 }));
    // the second piece running back to the first's start is not head to tail either
    let back = eval::Curve::Line {
        start: [0.0, 0.0, 0.0],
        end: [0.0, 10.0, 0.0],
    };
    let refused =
        point_at_fraction_of_chain(&k, &[(&a, [0.0, 1.0]), (&back, [0.0, 1.0])], 0.5, &tol)
            .err()
            .and_then(|e| e.datum_failure().copied());
    assert_eq!(refused, Some(DatumFailure::ChainNotConnected { after: 0 }));
}

#[test]
fn a_chain_of_a_cubic_and_a_line_is_within_its_bound() -> Result<()> {
    let k = Kernel::default();
    let tol = Tolerances::of_model(&k);
    // the symmetric cubic (its middle (20, 7.5, 0) at half its length), then a line of 40
    // along X from its end
    let curve = cubic(vec![
        [0.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [30.0, 10.0, 0.0],
        [40.0, 0.0, 0.0],
    ]);
    let line = eval::Curve::Line {
        start: [40.0, 0.0, 0.0],
        end: [80.0, 0.0, 0.0],
    };
    // the cubic's length to within its bracket: the fraction of the chain at half the cubic
    // is then off by at most half the bracket's half-width along the chain (the share of the
    // cubic in the chain is under 1), which the point may be off by along the curve
    let e = from_parameters(&k, &curve, [0.0, 1.0])?;
    let bracket = e.curve.length_reached(&k, &e.interval, 1e-9)?.bracket;
    let (length, half) = (bracket.mid(), 0.5 * (bracket.upper - bracket.lower));
    let fraction = 0.5 * length / (length + 40.0);
    let pieces = [(&curve, [0.0, 1.0]), (&line, [0.0, 1.0])];
    let a = point_at_fraction_of_chain(&k, &pieces, fraction, &tol)?;
    assert!((a.point - Point3::new(20.0, 7.5, 0.0)).length() <= a.bound + 0.5 * half);
    assert!(a.bound <= tol.linear);
    // a chain of one piece: the cubic's middle, within the chain's bound
    let single = point_at_fraction_of_chain(&k, &pieces[..1], 0.5, &tol)?;
    assert!((single.point - Point3::new(20.0, 7.5, 0.0)).length() <= single.bound);
    Ok(())
}

#[test]
fn a_chain_too_short_or_too_fine_is_refused_by_variant() -> Result<()> {
    let k = Kernel::default();
    let model = Tolerances::of_model(&k);
    // two lines of 2e-6 head to tail: 4e-6 in all, within the model's 1e-5
    let a = eval::Curve::Line {
        start: [0.0, 0.0, 0.0],
        end: [2e-6, 0.0, 0.0],
    };
    let b = eval::Curve::Line {
        start: [2e-6, 0.0, 0.0],
        end: [4e-6, 0.0, 0.0],
    };
    let short = point_at_fraction_of_chain(&k, &[(&a, [0.0, 1.0]), (&b, [0.0, 1.0])], 0.5, &model)
        .err()
        .and_then(|e| e.datum_failure().copied());
    assert_eq!(short, Some(DatumFailure::NoDirection));

    // a line of 40, then the symmetric cubic, asked a tolerance its brackets cannot reach:
    // what the pieces carry (the brackets' half-widths, the slack) passes it before the cubic
    // is solved, and the chain refuses there, naming the tolerance asked
    let line = eval::Curve::Line {
        start: [-40.0, 0.0, 0.0],
        end: [0.0, 0.0, 0.0],
    };
    let curve = cubic(vec![
        [0.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [30.0, 10.0, 0.0],
        [40.0, 0.0, 0.0],
    ]);
    // (the cubic's half-width is 2.0e-10 under Simpson's rule, measured: 1.75 times it is
    // 3.5e-10, past 1e-10 but inside 1e-9)
    let fine = Tolerances {
        linear: 1e-10,
        reach: model.reach,
    };
    // the precondition, read off the brackets the chain asks for: the cubic's own half-width
    // and the slack at three quarters already pass the tolerance
    let e = from_parameters(&k, &curve, [0.0, 1.0])?;
    let cubic_bracket = e
        .curve
        .length_reached(&k, &e.interval, fine.linear / 8.0)?
        .bracket;
    let cubic_half = 0.5 * (cubic_bracket.upper - cubic_bracket.lower);
    assert!(cubic_half + 0.75 * cubic_half > fine.linear, "{cubic_half}");
    let pieces = [(&line, [0.0, 1.0]), (&curve, [0.0, 1.0])];
    let refused = point_at_fraction_of_chain(&k, &pieces, 0.75, &fine)
        .err()
        .and_then(|e| e.datum_failure().copied());
    assert!(
        matches!(refused, Some(DatumFailure::LengthBelowFloor { asked, floor })
            if asked == fine.linear && floor > fine.linear),
        "{refused:?}"
    );
    Ok(())
}

#[test]
fn an_empty_chain_is_invalid_input() {
    let k = Kernel::default();
    let tol = Tolerances::of_model(&k);
    let err = point_at_fraction_of_chain(&k, &[], 0.5, &tol).err();
    assert_eq!(err.map(|e| e.kind()), Some(ErrorKind::InvalidInput));
}

/// The edge from (0, 0, 0) to (4, 0, 0) beside (7, 0.5, 0): its line passes 0.5 away, and the
/// point lies 3 past the end, whose distance is the root of 9.25. Beside (1, 0.5, 0) it is 0 past.
#[test]
fn a_line_runs_beside_a_point_past_its_end() -> Result<()> {
    let k = Kernel::default();
    let tol = Tolerances::of_model(&k);
    let edge = eval::Curve::Line {
        start: [0.0, 0.0, 0.0],
        end: [4.0, 0.0, 0.0],
    };
    let far = beside(&edge, Point3::new(7.0, 0.5, 0.0), 9.25_f64.sqrt(), &tol)?;
    let far = far.expect("a line");
    assert_eq!(far.tangent, Vec3::new(1.0, 0.0, 0.0));
    assert!((far.across - 0.5).abs() < 1e-14 && (far.past - 3.0).abs() < 1e-12);
    let on = beside(&edge, Point3::new(1.0, 0.5, 0.0), 0.5, &tol)?.expect("a line");
    assert!((on.across - 0.5).abs() < 1e-14 && on.past < 1e-6);
    Ok(())
}

/// The circle of radius 5 about the Z axis at height 10, beside (0, 6, 10): 1 across, running
/// along X there. Its quarter from (5, 0, 10) to (0, 5, 10) left out, the other end of the piece
/// at (-5, 0, 10) is the root of 61 away: past the end. On the axis no direction is meant.
#[test]
fn a_circle_runs_beside_a_point_past_its_end() -> Result<()> {
    let k = Kernel::default();
    let tol = Tolerances::of_model(&k);
    let edge = eval::Curve::Circle {
        frame: frame([0.0, 0.0, 10.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        radius: 5.0,
    };
    let at = Point3::new(0.0, 6.0, 10.0);
    let near = beside(&edge, at, 1.0, &tol)?.expect("a circle");
    assert!((near.tangent - Vec3::new(-1.0, 0.0, 0.0)).length() < 1e-14);
    assert!((near.across - 1.0).abs() < 1e-14 && near.past < 1e-6);
    let far = beside(&edge, at, 61.0_f64.sqrt(), &tol)?.expect("a circle");
    assert!((far.past - 60.0_f64.sqrt()).abs() < 1e-12);
    let axis = beside(&edge, Point3::new(0.0, 0.0, 10.0), 5.0, &tol)?;
    assert_eq!(axis, None);
    Ok(())
}

#[test]
fn a_bent_spline_is_no_line_or_circle_beside_a_point() -> Result<()> {
    let k = Kernel::default();
    let tol = Tolerances::of_model(&k);
    let bent = cubic(vec![
        [0.0, 0.0, 0.0],
        [1.0, 2.0, 0.0],
        [3.0, 2.0, 0.0],
        [4.0, 0.0, 0.0],
    ]);
    assert_eq!(beside(&bent, Point3::new(2.0, 3.0, 0.0), 1.5, &tol)?, None);
    Ok(())
}

/// The section's origin, normal, x and y against directions known by hand.
fn assert_section(s: &Section, at: [f64; 3], normal: [f64; 3], x: [f64; 3], y: [f64; 3], tol: f64) {
    let s = &s.plane;
    for (got, want) in [
        (s.origin.to_array(), at),
        (s.normal.to_array(), normal),
        (s.x.to_array(), x),
        (s.normal.cross(s.x).to_array(), y),
    ] {
        let off = Vec3::from_array(got) - Vec3::from_array(want);
        assert!(off.length() <= tol, "{got:?} is not {want:?}");
    }
}

fn assert_centre(s: &Section, centre: [f64; 3], tol: f64) {
    let off = s.centre - Vec3::from_array(centre);
    assert!(off.length() <= tol, "{:?} is not {centre:?}", s.centre);
}

fn section_refusal(result: Result<Section>) -> Option<DatumFailure> {
    result.err().and_then(|e| e.datum_failure().copied())
}

/// Half way round a quarter circle of radius 20 about the origin, from X to Y: 45 degrees round,
/// at (10 sqrt 2, 10 sqrt 2), travelling along (-1, 1), the centre along (-1, -1). (-1, 1, 0) x
/// (-1, -1, 0) = (0, 0, 2), so the binormal is +Z. Travelled from the other end the tangent and
/// the binormal turn over and the normal still points at the centre.
#[test]
fn a_section_of_a_quarter_circle_faces_its_centre() -> Result<()> {
    use std::f64::consts::{FRAC_1_SQRT_2 as S, FRAC_PI_2};
    let k = Kernel::default();
    let tol = Tolerances::of_model(&k);
    let arc = eval::Curve::Circle {
        frame: frame([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        radius: 20.0,
    };
    let place = [20.0 * S, 20.0 * S, 0.0];
    let ahead = section_at_fraction(&k, &arc, [0.0, FRAC_PI_2], 0.5, false, &tol)?;
    assert_section(
        &ahead,
        place,
        [-S, S, 0.0],
        [-S, -S, 0.0],
        [0.0, 0.0, 1.0],
        1e-12,
    );
    let back = section_at_fraction(&k, &arc, [0.0, FRAC_PI_2], 0.5, true, &tol)?;
    assert_section(
        &back,
        place,
        [S, -S, 0.0],
        [-S, -S, 0.0],
        [0.0, 0.0, -1.0],
        1e-12,
    );
    assert_centre(&ahead, [0.0; 3], 1e-12);
    assert_centre(&back, [0.0; 3], 1e-12);
    Ok(())
}

/// The twisted cubic (10 u, 10 u², 10 u³) for u from -1 to 1. Its speed is even in u, so u = 0 is
/// its middle: there the first derivative is along X and the second along Y, so the normal is Y
/// and the binormal X x Y = Z. Near u = 0 the directions turn by about 2 du (the tangent) and
/// 3 du (the normal, about the tangent), and 10 du is at most the linear tolerance. The first
/// derivative there is 10 X and the second 20 Y, so the radius of curvature is 10² / 20 = 5: the
/// centre is 5 along Y. It turns with the tangent, 5 * 2 du, and the radius changes with du².
#[test]
fn a_section_of_a_twisted_cubic_has_its_frame() -> Result<()> {
    let k = Kernel::default();
    let tol = Tolerances::of_model(&k);
    let third = 10.0 / 3.0;
    let c = cubic(vec![
        [-10.0, 10.0, -10.0],
        [-third, -third, 10.0],
        [third, -third, -10.0],
        [10.0, 10.0, 10.0],
    ]);
    let s = section_at_fraction(&k, &c, [0.0, 1.0], 0.5, false, &tol)?;
    let (x, y, z) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    assert_section(&s, [0.0; 3], x, y, z, tol.linear + 1e-9);
    assert_centre(&s, [0.0, 5.0, 0.0], 4.0 * tol.linear + 1e-9);
    Ok(())
}

/// A line, a spline along a line and the inflection of (10 u, 10 u³) at its middle have no
/// normal; the same cubic a quarter of the way along bends, towards -Y (its second derivative
/// is 60 u, and u is below 0 there).
#[test]
fn a_section_where_a_curve_does_not_bend_is_refused() -> Result<()> {
    let k = Kernel::default();
    let tol = Tolerances::of_model(&k);
    let line = eval::Curve::Line {
        start: [0.0; 3],
        end: [10.0, 0.0, 0.0],
    };
    let third = 10.0 / 3.0;
    let bent = cubic(vec![
        [-10.0, -10.0, 0.0],
        [-third, 10.0, 0.0],
        [third, -10.0, 0.0],
        [10.0, 10.0, 0.0],
    ]);
    for c in [&line, &cubic(bezier_points()), &bent] {
        assert_eq!(
            section_refusal(section_at_fraction(&k, c, [0.0, 1.0], 0.5, false, &tol)),
            Some(DatumFailure::NoCurvature)
        );
    }
    let s = section_at_fraction(&k, &bent, [0.0, 1.0], 0.25, false, &tol)?;
    assert!(s.plane.x.y < 0.0, "{:?}", s.plane.x);
    assert_eq!(
        section_refusal(section_at_fraction(&k, &line, [0.0, 1.0], 1.5, false, &tol)),
        Some(DatumFailure::PastEnd { fraction: 1.5 })
    );
    Ok(())
}

/// Along a line of 10 and the arc after it, the section turns with the piece it falls on: none on
/// the line, and half way round the arc (centre (10, 10), radius 10) the tangent is (1, 1) and the
/// normal (-1, 1), so the binormal is +Z.
#[test]
fn a_chain_section_turns_with_its_piece() -> Result<()> {
    use std::f64::consts::{FRAC_1_SQRT_2 as S, FRAC_PI_2, PI};
    let k = Kernel::default();
    let tol = Tolerances::of_model(&k);
    let (line, arc) = line_then_arc();
    let pieces = [(&line, [0.0, 1.0]), (&arc, [-FRAC_PI_2, 0.0])];
    let total = 10.0 + 5.0 * PI;
    assert_eq!(
        section_refusal(section_at_fraction_of_chain(
            &k,
            &pieces,
            5.0 / total,
            false,
            &tol
        )),
        Some(DatumFailure::NoCurvature)
    );
    let s = section_at_fraction_of_chain(&k, &pieces, (10.0 + 2.5 * PI) / total, false, &tol)?;
    let place = [10.0 + 10.0 * S, 10.0 - 10.0 * S, 0.0];
    assert_section(
        &s,
        place,
        [S, S, 0.0],
        [-S, S, 0.0],
        [0.0, 0.0, 1.0],
        tol.linear,
    );
    assert_centre(&s, [10.0, 10.0, 0.0], tol.linear);
    Ok(())
}
