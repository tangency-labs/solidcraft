//! A curve rebuilt to a degree and a tolerance instead of a span count: the rebuilt curve is a
//! clamped spline of that degree on `[0, 1]` within the tolerance of the curve at every
//! parameter (the kernel's certified bound), and leaves or reaches each given end along the
//! given direction.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::float_arithmetic,
    clippy::disallowed_methods
)]

use solidcore::math::det;
use solidcore_ops::curve_fit::{
    closed_cv_curve, curve_distance, ep_curve, ep_curve_with_ends, rebuild_spline, rebuild_within,
};
use solidcore_ops::Error;
use solidcore_record::brep::{Curve, Natural, MAX_SPLINE_DEGREE};

/// Nine points on a circle of radius 50 about the origin, from 0 to 120 degrees.
fn arc_points() -> Vec<[f64; 3]> {
    (0..=8)
        .map(|i| {
            let t = f64::from(i) / 8.0 * 2.0 * std::f64::consts::FRAC_PI_3;
            [50.0 * det::cos(t), 50.0 * det::sin(t), 0.0]
        })
        .collect()
}

/// A half section in the plane x = 0, from the centreline (y = 0) out and down.
const HALF: [[f64; 3]; 5] = [
    [0.0, 0.0, 900.0],
    [0.0, 250.0, 880.0],
    [0.0, 520.0, 800.0],
    [0.0, 760.0, 640.0],
    [0.0, 880.0, 420.0],
];

/// The knots and control points of a spline record.
fn spline(c: &Curve) -> (&[f64], &[[f64; 3]]) {
    let Curve::Spline { knots, points } = c else {
        panic!("a spline: {c:?}")
    };
    (knots.as_slice(), points.as_slice())
}

/// The rebuilt curve is a clamped spline of `degree` on `[0, 1]`.
fn clamped_on_unit(c: &Curve, degree: usize) {
    let (knots, points) = spline(c);
    assert_eq!(knots.len(), points.len() + degree + 1, "{knots:?}");
    assert_eq!(c.natural(), Natural::Range(0.0, 1.0));
    let tail = knots.len() - degree - 1;
    assert!(knots[..=degree].iter().all(|&k| k == 0.0), "{knots:?}");
    assert!(knots[tail..].iter().all(|&k| k == 1.0), "{knots:?}");
    // the interior knots simple and increasing
    let inner = &knots[degree + 1..tail];
    assert!(inner.windows(2).all(|w| w[0] < w[1]), "{knots:?}");
}

#[test]
fn a_curve_through_points_is_rebuilt_within_the_tolerance() {
    let (source, _) = ep_curve(&arc_points(), 3).unwrap();
    for degree in [1, 2, 3, 5] {
        for tolerance in [1e-2, 1e-4] {
            let (c, bound) = rebuild_within(&source, degree, tolerance, None, None).unwrap();
            assert!(
                bound <= tolerance,
                "degree {degree}: {bound} past {tolerance}"
            );
            clamped_on_unit(&c, degree);
            // through the curve's two ends: the ends of a clamped spline are its end control
            // points, and the rebuilt curve's are the curve's own, not points within the bound
            let (_, from) = spline(&source);
            let (_, to) = spline(&c);
            assert_eq!(to[0], from[0], "degree {degree}");
            assert_eq!(to[to.len() - 1], from[from.len() - 1], "degree {degree}");
        }
    }
}

/// A span too narrow for `[0, 1]` to hold is not lost. The polyline is on `[-1, 1]`, and its
/// last span is the last float below 1: in it the polyline runs 5 on, from (1, 0, 0) to
/// (1, 5, 0). Mapped onto `[0, 1]`, the knot `1 - 2^-53` becomes 1 and that span has no
/// parameter left, so the rebuild is made on the polyline's own domain and its bound is
/// against the polyline as it is given. Its answer is a curve that ends where the polyline
/// ends, or the bound it reached. That bound cannot be small. Where the rebuilt curve's last
/// span starts (at `a`, two floats or more below 1) it is some `d` from the polyline, which is
/// by (1, 0, 0) there; at `1 - 2^-53`, halfway or more along that span to (1, 5, 0), it is
/// then at least `5/2 - d/2` from (1, 0, 0), where the polyline still is. The larger of `d`
/// and `5/2 - d/2` is never below 5/3.
#[test]
fn a_span_too_narrow_for_zero_to_one_is_not_lost() {
    let end = [1.0, 5.0, 0.0];
    let source = Curve::Spline {
        knots: vec![-1.0, -1.0, 1.0 - f64::EPSILON / 2.0, 1.0, 1.0],
        points: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], end],
    };
    match rebuild_within(&source, 1, 1e-3, None, None) {
        Ok((c, bound)) => {
            let (_, to) = spline(&c);
            assert_eq!(to[to.len() - 1], end);
            assert!(bound <= 1e-3, "{bound}");
        }
        Err(Error::PastTolerance { bound }) => assert!(bound >= 1.6, "{bound}"),
        Err(e) => panic!("{e:?}"),
    }
}

/// A polyline with a span one float wide in the middle of its domain is rebuilt. The polyline
/// is on `[-1, 1]`. Between its knot 0.5 and the next float it runs 1.5e-3 up, from (1, 0, 0)
/// to (1, 1.5e-3, 0). A polyline through the middle of that leg is within 0.75e-3 of it at
/// every parameter, so a tolerance of 1e-3 can be met. No curve comes nearer than half the
/// leg: within one float of parameter the polyline is at both of the leg's ends.
///
/// Mapped onto `[0, 1]` first, the two knots are one (0.75), a knot of a multiplicity above
/// the degree. The mapped curve has no parameter for the leg, the kernel's evaluation at that
/// knot gives the leg's far end, and a fit of those samples is pulled across the leg: it was
/// refused past the tolerance. On its own domain every span of the polyline has its
/// parameters.
#[test]
fn a_polyline_with_a_span_one_float_wide_in_its_middle_is_rebuilt() {
    let leg = 1.5e-3;
    let at = 0.5_f64;
    let next = f64::from_bits(at.to_bits() + 1);
    let (start, end) = ([0.0, 0.0, 0.0], [2.0, leg, 0.0]);
    let source = Curve::Spline {
        knots: vec![-1.0, -1.0, at, next, 1.0, 1.0],
        points: vec![start, [1.0, 0.0, 0.0], [1.0, leg, 0.0], end],
    };
    let (c, bound) = rebuild_within(&source, 1, 1e-3, None, None).unwrap();
    assert!(bound <= 1e-3, "{bound}");
    assert!(bound >= 0.499 * leg, "{bound}");
    clamped_on_unit(&c, 1);
    let (_, to) = spline(&c);
    assert_eq!(to[0], start);
    assert_eq!(to[to.len() - 1], end);
}

/// A tolerance below what the rounding of the curve's own coordinates allows any bound to be
/// is answered with the bound of the first fit: no count of control points reaches it.
#[test]
fn a_tolerance_below_the_rounding_of_the_curve_is_past_the_tolerance() {
    let (source, _) = ep_curve(&arc_points(), 3).unwrap();
    for tolerance in [f64::MIN_POSITIVE, 1e-300, 1e-20] {
        match rebuild_within(&source, 3, tolerance, None, None) {
            Err(Error::PastTolerance { bound }) => {
                assert!(bound > tolerance && bound.is_finite(), "{bound}");
            }
            other => panic!("{tolerance}: {other:?}"),
        }
    }
}

/// An end leg only a few roundings of its coordinates long cannot lie along a direction, and
/// the rebuild says so instead of giving a curve that leaves another way. The curve is a cubic
/// of one span whose control points are steps of the grid of the floats near 2^29 (`g =
/// 2^-23`), forty steps across, its first leg the step (14, 3). The direction asked for has
/// the slope `sqrt(2) - 1.2`; the nearest steps of that grid to it, the multiples of (14, 3),
/// are 7e-5 radians off, forty times the kernel's numeric zero for angles. The same steps at
/// the origin, a unit each, are rebuilt with the first leg along the direction.
#[test]
fn an_end_leg_a_few_roundings_long_is_refused_not_turned() {
    let g = det::powi(2.0_f64, -23);
    let base = det::powi(2.0_f64, 29);
    let steps = [[0.0, 0.0], [14.0, 3.0], [28.0, 12.0], [40.0, 40.0]];
    let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
    let d = [1.0, 2.0_f64.sqrt() - 1.2, 0.0];
    let far = Curve::Spline {
        knots: knots.clone(),
        points: steps
            .iter()
            .map(|&[x, y]| [base + x * g, base + y * g, 0.0])
            .collect(),
    };
    assert!(matches!(
        rebuild_within(&far, 3, 8.0 * g, Some(d), None),
        Err(Error::Unsupported(_))
    ));
    // without a direction the same curve is rebuilt
    let (_, bound) = rebuild_within(&far, 3, 8.0 * g, None, None).unwrap();
    assert!(bound <= 8.0 * g, "{bound}");

    let near = Curve::Spline {
        knots,
        points: steps.iter().map(|&[x, y]| [x, y, 0.0]).collect(),
    };
    let (c, bound) = rebuild_within(&near, 3, 1e-2, Some(d), None).unwrap();
    assert!(bound <= 1e-2, "{bound}");
    let (_, points) = spline(&c);
    let leg = [points[1][0] - points[0][0], points[1][1] - points[0][1]];
    // along the direction: the cross product with it is rounding against the two lengths
    let across = leg[0] * d[1] - leg[1] * d[0];
    let along = leg[0] * d[0] + leg[1] * d[1];
    assert!(along > 0.0 && across.abs() <= 1e-12 * along, "{leg:?}");
    assert_eq!(points[1][2], 0.0);
}

#[test]
fn a_curve_on_another_domain_is_rebuilt_on_zero_to_one() {
    let (knots, points) = {
        let (source, _) = ep_curve(&arc_points(), 3).unwrap();
        let (k, p) = spline(&source);
        (
            k.iter().map(|k| 2.0 + 3.0 * k).collect::<Vec<f64>>(),
            p.to_vec(),
        )
    };
    let source = Curve::Spline { knots, points };
    let (c, bound) = rebuild_within(&source, 3, 1e-3, None, None).unwrap();
    assert!(bound <= 1e-3, "{bound}");
    clamped_on_unit(&c, 3);
}

/// Given directions along the axes, the rebuilt curve's end legs are along them exactly: the
/// second control point is the first plus the reach times the unit direction, whose zero
/// coordinates add nothing, so the leg's other coordinates are zero; the sense is the
/// direction's (the reach is positive when the rebuild is within its tolerance).
#[test]
fn the_rebuilt_curve_leaves_and_reaches_its_ends_along_the_directions() {
    let (start, end) = ([0.0, 1.0, 0.0], [0.0, 0.0, -1.0]);
    let (source, _) = ep_curve_with_ends(&HALF, 3, Some(start), Some(end)).unwrap();
    // a direction of any length: the source's start given at twice its length
    let (c, bound) = rebuild_within(&source, 3, 1e-3, Some([0.0, 2.0, 0.0]), Some(end)).unwrap();
    assert!(bound <= 1e-3, "{bound}");
    clamped_on_unit(&c, 3);
    let (_, points) = spline(&c);
    let n = points.len();
    let leg = |a: [f64; 3], b: [f64; 3]| [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let first = leg(points[0], points[1]);
    let last = leg(points[n - 2], points[n - 1]);
    assert!(
        first[0] == 0.0 && first[2] == 0.0 && first[1] > 0.0,
        "{first:?}"
    );
    assert!(
        last[0] == 0.0 && last[1] == 0.0 && last[2] < 0.0,
        "{last:?}"
    );
    // the start alone, the end alone, on a quadratic
    for (s, e) in [(Some(start), None), (None, Some(end))] {
        let (c, bound) = rebuild_within(&source, 2, 1e-3, s, e).unwrap();
        assert!(bound <= 1e-3, "{bound}");
        clamped_on_unit(&c, 2);
        let (_, points) = spline(&c);
        let n = points.len();
        if s.is_some() {
            let first = leg(points[0], points[1]);
            assert!(
                first[0] == 0.0 && first[2] == 0.0 && first[1] > 0.0,
                "{first:?}"
            );
        } else {
            let last = leg(points[n - 2], points[n - 1]);
            assert!(
                last[0] == 0.0 && last[1] == 0.0 && last[2] < 0.0,
                "{last:?}"
            );
        }
    }
}

#[test]
fn bad_arguments_are_refused() {
    let (source, _) = ep_curve(&arc_points(), 3).unwrap();
    let d = Some([0.0, 1.0, 0.0]);
    for (degree, tolerance, start, end) in [
        (0, 1e-3, None, None),
        (MAX_SPLINE_DEGREE + 1, 1e-3, None, None),
        (usize::MAX, 1e-3, None, None),
        (1, 1e-3, d, None),
        (1, 1e-3, None, d),
        (3, 0.0, None, None),
        (3, -1e-3, None, None),
        (3, f64::NAN, None, None),
        (3, f64::INFINITY, None, None),
        (3, 1e-3, Some([f64::NAN, 1.0, 0.0]), None),
        (3, 1e-3, None, Some([0.0, f64::INFINITY, 0.0])),
        (3, 1e-3, Some([0.0; 3]), None),
        (3, 1e-3, None, Some([0.0; 3])),
    ] {
        assert_eq!(
            rebuild_within(&source, degree, tolerance, start, end).err(),
            Some(Error::Argument),
            "{degree} {tolerance} {start:?} {end:?}"
        );
    }
    // a rational arc and a closed curve are not taken
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let arc = Curve::RationalSpline {
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        homogeneous: vec![
            [10.0, 0.0, 0.0, 1.0],
            [10.0 * w, 10.0 * w, 0.0, w],
            [0.0, 10.0, 0.0, 1.0],
        ],
    };
    assert_eq!(
        rebuild_within(&arc, 3, 1e-3, None, None).err(),
        Some(Error::Argument)
    );
    let square = [
        [0.0, 0.0, 0.0],
        [10.0, 0.0, 0.0],
        [10.0, 10.0, 0.0],
        [0.0, 10.0, 0.0],
    ];
    let closed = closed_cv_curve(&square, 3).unwrap();
    assert_eq!(
        rebuild_within(&closed, 3, 1e-3, None, None).err(),
        Some(Error::Argument)
    );
}

/// Two rebuilds of one curve on `[0, 1]`, to 1e-3 and to 1e-5, are each within its tolerance of
/// the curve at every parameter, so within 1e-3 + 1e-5 of each other: the distance
/// [`curve_distance`] proves between them is no more (with each rebuild's own bound, which is
/// tighter still). A curve is within rounding of itself; a line is not a spline.
#[test]
fn curve_distance_between_two_rebuilds_is_within_their_tolerances() {
    let (curve, _) = ep_curve(&arc_points(), 3).unwrap();
    let (coarse, b1) = rebuild_within(&curve, 3, 1e-3, None, None).unwrap();
    let (fine, b2) = rebuild_within(&curve, 3, 1e-5, None, None).unwrap();
    let d = curve_distance(&coarse, &fine).unwrap();
    assert!(d <= b1 + b2 + 1e-12, "{d} > {b1} + {b2}");
    assert!(d <= 1e-3 + 1e-5, "{d}");
    let itself = curve_distance(&coarse, &coarse).unwrap();
    assert!(itself < 1e-9, "{itself}");
    let line = Curve::Line {
        start: [0.0; 3],
        end: [1.0, 0.0, 0.0],
    };
    assert!(matches!(
        curve_distance(&coarse, &line),
        Err(Error::Argument)
    ));
}

/// The 201 points of two sine periods (50 mm long, amplitude 5) of #34065, through which the
/// interpolating cubic is the dense spline to rebuild.
fn dense_sine() -> Curve {
    let pts: Vec<[f64; 3]> = (0..=200)
        .map(|i| {
            let t = f64::from(i) / 200.0;
            [
                50.0 * t,
                5.0 * det::sin(4.0 * std::f64::consts::PI * t),
                0.0,
            ]
        })
        .collect();
    ep_curve(&pts, 3).unwrap().0
}

/// The unit direction of `c`'s first leg (`end` false) or last leg.
fn end_leg(c: &Curve, end: bool) -> [f64; 3] {
    let (_, p) = spline(c);
    let (a, b) = if end {
        (p[p.len() - 2], p[p.len() - 1])
    } else {
        (p[0], p[1])
    };
    let d = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let l = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    [d[0] / l, d[1] / l, d[2] / l]
}

/// #34065: the 201-point spline rebuilt to a cubic within 0.01 mm takes 27 control points,
/// well under the issue's 40. The search adds one span a round and stops at the first fit
/// within the tolerance, so 27 is pinned by the one-smaller count, 26, reaching a bound past
/// 0.01 mm (checked below on the same search). Its ends are the source's, its end legs run
/// along the source's end tangents, and the bound is the certificate's.
#[test]
fn a_dense_spline_is_rebuilt_with_few_points_ends_and_end_tangents_kept() {
    let source = dense_sine();
    let (rebuilt, bound) = rebuild_spline(&source, 3, Some(0.01), 500).unwrap();
    clamped_on_unit(&rebuilt, 3);
    let (_, p) = spline(&rebuilt);
    assert_eq!(p.len(), 27);
    let (_, fewer) = rebuild_spline(&source, 3, None, 26).unwrap();
    assert!(fewer > 0.01, "26 control points reach {fewer}");
    assert!(bound <= 0.01, "{bound}");
    assert_eq!(p[0], [0.0, 0.0, 0.0]);
    assert!(
        (p[p.len() - 1][0] - 50.0).abs() < 1e-12 && p[p.len() - 1][1].abs() < 1e-12,
        "{:?}",
        p[p.len() - 1]
    );
    // held to the source's own end tangents (its end legs: a clamped spline leaves along its
    // first leg), within the kernel's angle zero, a ten-thousandth of a degree (1.75e-6 rad)
    for end in [false, true] {
        let (got, want) = (end_leg(&rebuilt, end), end_leg(&source, end));
        assert!(
            (got[0] - want[0]).abs() < 2e-6 && (got[1] - want[1]).abs() < 2e-6,
            "{got:?} {want:?}"
        );
    }
}

/// A count alone gives that many control points and reports the bound; a count with a
/// tolerance it cannot reach is refused with the bound reached, the same search's.
#[test]
fn a_count_gives_its_points_and_a_count_too_small_for_the_tolerance_is_refused_with_its_bound() {
    let source = dense_sine();
    let (rebuilt, bound) = rebuild_spline(&source, 3, None, 8).unwrap();
    assert_eq!(spline(&rebuilt).1.len(), 8);
    // 5 spans over two periods: h = 10 mm, past the 3.72 mm that 0.01 mm needs (above)
    assert!(bound > 0.01, "{bound}");
    match rebuild_spline(&source, 3, Some(0.01), 8) {
        Err(Error::PastTolerance { bound: reached }) => assert_eq!(reached, bound),
        other => panic!("{other:?}"),
    }
}

/// A closed curve tangent-continuous at its seam (an ellipse 20 by 10 through 24 points from
/// the angle 0.3, both ends held to the ellipse's tangent there, (-20 sin 0.3, 10 cos 0.3):
/// the interpolant's two end curvatures differ) is rebuilt closed and tangent at its seam:
/// both end legs run along that tangent. A periodic record (unclamped knots) is refused;
/// degree 1 holds no direction.
#[test]
fn a_closed_spline_is_rebuilt_closed_and_tangent_at_its_seam() {
    let t0 = 0.3;
    let mut ring: Vec<[f64; 3]> = (0..24)
        .map(|i| {
            let t = t0 + f64::from(i) / 24.0 * 2.0 * std::f64::consts::PI;
            [20.0 * det::cos(t), 10.0 * det::sin(t), 0.0]
        })
        .collect();
    ring.push(ring[0]);
    let along = [-20.0 * det::sin(t0), 10.0 * det::cos(t0), 0.0];
    let l = (along[0] * along[0] + along[1] * along[1]).sqrt();
    let unit = [along[0] / l, along[1] / l];
    let source = ep_curve_with_ends(&ring, 3, Some(along), Some(along))
        .unwrap()
        .0;
    let (rebuilt, bound) = rebuild_spline(&source, 3, Some(1e-3), 500).unwrap();
    assert!(bound <= 1e-3, "{bound}");
    let (_, p) = spline(&rebuilt);
    assert_eq!(p[0], p[p.len() - 1], "closed");
    for end in [false, true] {
        let d = end_leg(&rebuilt, end);
        assert!(
            (d[0] - unit[0]).abs() < 1e-9 && (d[1] - unit[1]).abs() < 1e-9,
            "{d:?} {unit:?}"
        );
    }
    let periodic = closed_cv_curve(&arc_points(), 3).unwrap();
    assert!(rebuild_spline(&periodic, 3, Some(1e-3), 500).is_err());
    let (linear, _) = rebuild_spline(&source, 1, Some(0.05), 500).unwrap();
    clamped_on_unit(&linear, 1);
}

/// Hostile requests are refused, never a panic: degree 0 or past the most, a tolerance not
/// positive or not finite, a count past 4096 or below the first fit's, a rational spline.
#[test]
fn rebuild_spline_refuses_what_it_cannot_do() {
    let source = dense_sine();
    for (degree, tol, most) in [
        (0, Some(0.01), 500),
        (MAX_SPLINE_DEGREE + 1, Some(0.01), 500),
        (3, Some(0.0), 500),
        (3, Some(f64::NAN), 500),
        (3, None, 5000),
        (3, None, 3),
    ] {
        assert!(
            rebuild_spline(&source, degree, tol, most).is_err(),
            "{degree} {tol:?} {most}"
        );
    }
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let quarter = Curve::RationalSpline {
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        homogeneous: vec![
            [10.0, 0.0, 0.0, 1.0],
            [10.0 * w, 10.0 * w, 0.0, w],
            [0.0, 10.0, 0.0, 1.0],
        ],
    };
    assert!(matches!(
        rebuild_spline(&quarter, 3, Some(0.01), 500),
        Err(Error::Unsupported(_))
    ));
}

/// A closed clamped curve curvature-continuous at its seam is refused rather than lowered to
/// tangent-continuous: two cubic spans (0,0) (1,0) (2,1) (3,2) and (3,2) (-2,1) (-1,0) (0,0)
/// meet at the seam (0,0) with first derivatives 3 (P1 - P0) = 3 (P6 - P5) = (3, 0) and second
/// derivatives 6 (P2 - 2 P1 + P0) = 6 (P6 - 2 P5 + P4) = (0, 6). Raising P4 to (-2, 2) makes the
/// end's second derivative (0, 12): the seam is then only tangent, and it is rebuilt.
#[test]
fn a_closed_curve_curvature_continuous_at_its_seam_is_refused() {
    let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 2.0];
    let seam_c2 = Curve::Spline {
        knots: knots.clone(),
        points: vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [2.0, 1.0, 0.0],
            [3.0, 2.0, 0.0],
            [-2.0, 1.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, 0.0, 0.0],
        ],
    };
    match rebuild_spline(&seam_c2, 3, Some(0.1), 500) {
        Err(Error::Unsupported(why)) => assert!(why.contains("curvature-continuous"), "{why}"),
        other => panic!("{other:?}"),
    }
    let seam_g1 = Curve::Spline {
        knots,
        points: vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [2.0, 1.0, 0.0],
            [3.0, 2.0, 0.0],
            [-2.0, 2.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, 0.0, 0.0],
        ],
    };
    assert!(!matches!(
        rebuild_spline(&seam_g1, 3, None, 12),
        Err(Error::Unsupported(_))
    ));
}

/// An end whose first derivative vanishes keeps its limiting direction: the Bézier (0,0)
/// (0,0) (1,0) (1,1) has no first derivative at its start, its second, 6 (P2 - 2 P1 + P0) =
/// (6, 0), leaves along +x; its end arrives along 3 (P3 - P2) = (0, 3), +y. Rebuilt as a
/// quadratic of four control points, its first leg runs along +x and its last along +y.
#[test]
fn a_stationary_end_keeps_its_limiting_direction() {
    let bezier = Curve::Spline {
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        points: vec![
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
        ],
    };
    let (rebuilt, _) = rebuild_spline(&bezier, 2, None, 4).unwrap();
    let (first, last) = (end_leg(&rebuilt, false), end_leg(&rebuilt, true));
    assert!(
        (first[0] - 1.0).abs() < 2e-6 && first[1].abs() < 2e-6,
        "{first:?}"
    );
    assert!(
        last[0].abs() < 2e-6 && (last[1] - 1.0).abs() < 2e-6,
        "{last:?}"
    );
}

/// A count the search cannot reach is refused, not given as fewer points: a line on the
/// parameters 2^20 to eight floats past it has no room to split into two spans of samples.
#[test]
fn a_count_the_search_cannot_reach_is_refused() {
    let a = 1_048_576.0_f64;
    let mut b = a;
    for _ in 0..8 {
        b = f64::from_bits(b.to_bits() + 1);
    }
    let line = Curve::Spline {
        knots: vec![a, a, b, b],
        points: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
    };
    assert!(rebuild_spline(&line, 1, None, 3).is_err());
}

/// The ten control points of the 5-Degree Control Point Spline in the #34994 review.
const REVIEW_TEN: [[f64; 3]; 10] = [
    [0.0, 0.0, 0.0],
    [2.0, 2.3, 0.0],
    [4.0, 4.3, 0.0],
    [6.0, 5.6, 0.0],
    [8.0, 6.0, 0.0],
    [10.0, 5.5, 0.0],
    [12.0, 4.1, 0.0],
    [14.0, 2.0, 0.0],
    [16.0, -0.4, 0.0],
    [18.0, -2.7, 0.0],
];

/// The clamped spline of `degree` on uniform knots over `points`.
fn clamped_uniform_spline(points: &[[f64; 3]], degree: usize) -> Curve {
    let spans = u32::try_from(points.len() - degree).unwrap();
    let knots = std::iter::repeat_n(0.0, degree)
        .chain((0..=spans).map(|i| f64::from(i) / f64::from(spans)))
        .chain(std::iter::repeat_n(1.0, degree))
        .collect();
    Curve::Spline {
        knots,
        points: points.to_vec(),
    }
}

/// The unit vector along `d`.
fn unit(d: [f64; 2]) -> [f64; 2] {
    let l = (d[0] * d[0] + d[1] * d[1]).sqrt();
    [d[0] / l, d[1] / l]
}

/// #34994 review: every source degree from 5 to 9 is rebuilt (the kernel evaluates no
/// derivative past its fourth, so the ends' directions must not ask for the curve's own
/// degree). The review's ten control points on clamped uniform knots of degree 5 to 9: a
/// clamped spline's first derivative at its start is `p / (u_(p+1) - u_1) (P_1 - P_0)`, so it
/// leaves along `P_1 - P_0` = (2, 2.3) and arrives along `P_9 - P_8` = (2, -2.3). Rebuilt to a
/// tolerance at its own degree and as a cubic, and to a count, each is clamped on [0, 1], ends
/// on the source's end points, holds both end tangents (within the kernel's angle zero, 1.75e-6
/// rad) and is within its bound; a count gives that many control points.
#[test]
fn sources_of_degree_five_to_nine_are_rebuilt() {
    let (lead, tail) = (unit([2.0, 2.3]), unit([2.0, -2.3]));
    for source_degree in 5..=9 {
        let source = clamped_uniform_spline(&REVIEW_TEN, source_degree);
        for (degree, tolerance, most) in [
            (source_degree, Some(0.05), 500),
            (3, Some(0.05), 500),
            (3, None, 6),
            (source_degree, None, source_degree + 1),
        ] {
            let at = format!("source {source_degree} to {degree} {tolerance:?} {most}");
            let (rebuilt, bound) = rebuild_spline(&source, degree, tolerance, most)
                .unwrap_or_else(|e| panic!("{at}: {e:?}"));
            clamped_on_unit(&rebuilt, degree);
            let (_, p) = spline(&rebuilt);
            assert!(bound <= tolerance.unwrap_or(f64::INFINITY), "{at}: {bound}");
            if tolerance.is_none() {
                assert_eq!(p.len(), most, "{at}");
            }
            assert_eq!(p[0], REVIEW_TEN[0], "{at}");
            assert_eq!(p[p.len() - 1], REVIEW_TEN[9], "{at}");
            for (end, want) in [(false, lead), (true, tail)] {
                let got = end_leg(&rebuilt, end);
                assert!(
                    (got[0] - want[0]).abs() < 2e-6 && (got[1] - want[1]).abs() < 2e-6,
                    "{at}: {got:?} {want:?}"
                );
            }
        }
    }
}

/// An end stationary past the fourth derivative takes the direction to its first control point
/// that differs from it. Degree 6 over (0,0) five times, (10,10), (30,10), (40,0) five times:
/// with `P_0 = ... = P_(k-1)`, the k-th derivative at a clamped start is a positive multiple of
/// `P_k - P_0` (each derivative's control points are positive multiples of the previous ones'
/// differences), so derivatives 1 to 4 vanish at each end and the curve leaves along
/// `P_5 - P_0` = (10, 10) and arrives along `P_11 - P_6` = (10, -10). At (40,0) the vanishing
/// derivatives evaluate to rounding along x, which must not be taken for the direction.
/// Rebuilt as a cubic within 0.01 mm, its first leg runs along (1, 1) and its last along
/// (1, -1).
#[test]
fn an_end_stationary_past_the_fourth_derivative_leaves_toward_its_first_other_point() {
    let mut points = vec![[0.0, 0.0, 0.0]; 5];
    points.extend([[10.0, 10.0, 0.0], [30.0, 10.0, 0.0]]);
    points.extend([[40.0, 0.0, 0.0]; 5]);
    let source = clamped_uniform_spline(&points, 6);
    let (rebuilt, bound) = rebuild_spline(&source, 3, Some(0.01), 500).unwrap();
    assert!(bound <= 0.01, "{bound}");
    for (end, want) in [(false, unit([1.0, 1.0])), (true, unit([1.0, -1.0]))] {
        let got = end_leg(&rebuilt, end);
        assert!(
            (got[0] - want[0]).abs() < 2e-6 && (got[1] - want[1]).abs() < 2e-6,
            "{got:?} {want:?}"
        );
    }
}

/// The reported bound is the returned curve's, the rounding of its knots onto `[0, 1]` included.
/// The polyline is on `[0, 49]`: along x to (1, 0, 0) at 24.5, up a leg of 1 within `49 * 2^-30`,
/// and along x again. All its knots are halvings of the domain, so 32 control points (the 30
/// halvings down to that span) give the polyline itself, within its rounding on its own domain.
/// Mapped, 24.5 becomes `1/2 - 2^-54` (1/49 is rounded down), so at 1/2, where the polyline is
/// still at y = 0, the returned curve is `2^-54 / 2^-30 = 2^-24` up the leg: 6e-8 mm, which the
/// bound must hold. It counts four roundings a knot, `4 * 2^-53 / 2^-30 = 2^-21`. A tolerance between the two bounds is not met.
#[test]
fn the_bound_counts_the_rounding_of_the_knots_onto_zero_to_one() {
    let w = 49.0;
    let near = 0.5 + det::powi(2.0_f64, -30);
    let source = Curve::Spline {
        knots: vec![0.0, 0.0, w * 0.5, w * near, w, w],
        points: vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [2.0, 1.0, 0.0],
        ],
    };
    let (c, bound) = rebuild_spline(&source, 1, None, 32).unwrap();
    clamped_on_unit(&c, 1);
    let (knots, points) = spline(&c);
    let at = points
        .iter()
        .zip(&knots[1..])
        .rposition(|(_, &k)| k <= 0.5)
        .unwrap();
    let (from, to) = (knots[at + 1], knots[at + 2]);
    let up = points[at][1] + (0.5 - from) / (to - from) * (points[at + 1][1] - points[at][1]);
    assert!(up > 5e-8, "the case's own rounding: {up}");
    assert!(up <= bound, "{up} at 1/2 past the bound {bound}");
    assert!(bound < 5e-7, "{bound}");
    // The rounding alone is past this tolerance, so the search ends there: no finer fit is tried.
    match rebuild_spline(&source, 1, Some(1e-9), 500) {
        Err(Error::PastTolerance { bound }) => assert!(bound >= up && bound < 5e-7, "{bound}"),
        other => panic!("{other:?}"),
    }
    let (_, within) = rebuild_spline(&source, 1, Some(1e-6), 500).unwrap();
    assert!(up <= within && within <= 1e-6, "{within}");
}

/// A fit within the tolerance only before its knots are mapped onto `[0, 1]` does not end the
/// search: the next one is tried. The polyline runs through the points (x, x³) at x = 0, 1/16 to 1
/// over the first half of the domain, up a leg of 1 within `2^-30` of it, and along x. On `[0, 1]`
/// the mapping changes nothing, and on `[0, 49]` it adds what the rounding of the knots beside that
/// leg can move the curve (up to `2^-21`, as above). With 33 control points the leg is met and the
/// curved half is not yet, and no smaller count is as near. A tolerance halfway between its two
/// bounds is one it holds on its own domain and not on `[0, 1]`; the 34th control point halves a
/// span of the curved half and comes well within it.
#[test]
fn the_search_goes_on_past_a_fit_the_rounding_of_its_knots_takes_out_of_the_tolerance() {
    let near = 0.5 + det::powi(2.0_f64, -30);
    let source = |w: f64| {
        let curved = (0..=16_u32).map(|i| f64::from(i) / 16.0);
        let at = curved.clone().map(|x| w * x / 2.0).chain([w * near, w]);
        Curve::Spline {
            knots: std::iter::once(0.0).chain(at).chain([w]).collect(),
            points: curved
                .map(|x| [x, x * x * x, 0.0])
                .chain([[1.0, 2.0, 0.0], [2.0, 2.0, 0.0]])
                .collect(),
        }
    };
    let (own, mapped) = (source(1.0), source(49.0));
    let bound_of = |c: &Curve, count: usize| rebuild_spline(c, 1, None, count).unwrap().1;
    let (before, after) = (bound_of(&own, 33), bound_of(&mapped, 33));
    let tolerance = (before + after) / 2.0;
    assert!(
        before < tolerance && tolerance < after,
        "{before} {tolerance} {after}"
    );
    assert!((2..33).all(|count| bound_of(&own, count) > 2.0 * tolerance));
    let next = bound_of(&mapped, 34);
    assert!(next < tolerance / 2.0, "{next}");

    let (c, bound) = rebuild_spline(&mapped, 1, Some(tolerance), 500).unwrap();
    clamped_on_unit(&c, 1);
    assert_eq!(spline(&c).1.len(), 34);
    assert_eq!(bound.to_bits(), next.to_bits());
    // With no room for the 34th, the refusal gives the bound on `[0, 1]`.
    match rebuild_spline(&mapped, 1, Some(tolerance), 33) {
        Err(Error::PastTolerance { bound }) => assert_eq!(bound.to_bits(), after.to_bits()),
        other => panic!("{other:?}"),
    }
}
