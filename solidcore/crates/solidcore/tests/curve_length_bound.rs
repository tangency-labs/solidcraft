//! A curve's certified length bracket against closed forms (#3184): every exact length lies
//! in its bracket, and the bracket narrows to the width asked, down to its rounding.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers

use solidcore::curve::curve::{Curve, CurveKind};
use solidcore::curve::length_bound::MAX_PIECES;
use solidcore::error::curve::CurveFailure;
use solidcore::error::Reason;
use solidcore::geom::extent1d::Extent1d;
use solidcore::math::det;
use solidcore::math::Point3;
use solidcore::nurbs::b_spline_curve::BSplineCurve;
use solidcore::nurbs::crv_basic::Curve as Nurb;
use solidcore::nurbs::math::{CPoint, NOW};
use solidcore::primitive::api_curves as curves;
use solidcore::{Kernel, SolidError};

fn spline(points: &[[f64; 3]], p: usize, knots: &[f64]) -> Curve {
    let cpts = points
        .iter()
        .map(|q| CPoint::new(q[0], q[1], q[2], NOW))
        .collect();
    let nurb = Nurb::new(cpts, p, knots.to_vec()).unwrap();
    Curve::from(BSplineCurve::from_gw_nurb(3, &nurb))
}

fn assert_holds(label: &str, c: &Curve, k: &Kernel, exact: f64, width: f64) {
    let ivl = c.natural_interval();
    let b = c.length_bound(k, &ivl, width).unwrap();
    println!(
        "LEN {label} exact={exact} lower={} upper={} width={:e}",
        b.lower,
        b.upper,
        b.upper - b.lower
    );
    assert!(
        b.lower <= exact && exact <= b.upper,
        "{label}: {exact} not in {b:?}"
    );
    assert!(
        b.upper - b.lower <= width,
        "{label}: width {:e}",
        b.upper - b.lower
    );
}

/// `int_0^1 sqrt(a t^2 + b t + c) dt`, `a > 0`, in closed form.
fn quadratic_root_integral(a: f64, b: f64, c: f64) -> f64 {
    let f = |t: f64| {
        let s = (a * t * t + b * t + c).sqrt();
        let u = 2.0 * a * t + b;
        let disc = 4.0 * a * c - b * b;
        u * s / (4.0 * a) + disc / (8.0 * det::powf(a, 1.5)) * det::ln(2.0 * a.sqrt() * s + u)
    };
    f(1.0) - f(0.0)
}

#[test]
fn a_circular_arc_is_its_radius_times_its_angle() {
    let k = Kernel::default();
    for (centre, sweep) in [
        (Point3::new(0.0, 0.0, 0.0), 90.0),
        (Point3::new(0.0, 0.0, 0.0), 270.0),
        (Point3::new(1e5, 1e5, 1e5), 120.0),
    ] {
        let r = 7.5;
        let c = Curve::from(curves::create_arc(centre, r, 10.0, 10.0 + sweep).unwrap());
        // (a rational quadratic B-spline: its pieces' cones, not the arc's closed form)
        assert!(matches!(c.kind(), CurveKind::BSpline(_)));
        let exact = r * sweep.to_radians();
        assert_holds(
            &format!("arc {sweep} at {:e}", centre.x),
            &c,
            &k,
            exact,
            1e-6 * exact,
        );
    }
}

#[test]
fn a_collinear_cubic_is_its_chord_whatever_its_speed() {
    let k = Kernel::default();
    // control points along x at 0, 1, 7, 10: the speed varies, the length is 10
    let c = spline(
        &[
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [7.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
        ],
        3,
        &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    );
    assert_holds("collinear cubic", &c, &k, 10.0, 1e-9);
}

#[test]
fn a_parabola_and_its_degree_elevated_cubic_have_the_closed_form_length() {
    let k = Kernel::default();
    // B(t) = (1-t)^2 P0 + 2 t (1-t) P1 + t^2 P2, B' = 2 (P1 - P0) + 2 t (P2 - 2 P1 + P0)
    let (p0, p1, p2) = ([0.0, 0.0, 0.0], [1.0, 2.0, 0.0], [3.0, 0.0, 0.0]);
    let d0 = [2.0 * (p1[0] - p0[0]), 2.0 * (p1[1] - p0[1])];
    let dd = [
        2.0 * (p2[0] - 2.0 * p1[0] + p0[0]),
        2.0 * (p2[1] - 2.0 * p1[1] + p0[1]),
    ];
    let a = dd[0] * dd[0] + dd[1] * dd[1];
    let b = 2.0 * (d0[0] * dd[0] + d0[1] * dd[1]);
    let c = d0[0] * d0[0] + d0[1] * d0[1];
    let exact = quadratic_root_integral(a, b, c);
    let quad = spline(&[p0, p1, p2], 2, &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
    assert_holds("parabola", &quad, &k, exact, 1e-8 * exact);
    // the same curve as a cubic: Q0 = P0, Q1 = (P0 + 2 P1) / 3, Q2 = (2 P1 + P2) / 3, Q3 = P2
    let third = |x: [f64; 3], y: [f64; 3]| {
        [
            (x[0] + 2.0 * y[0]) / 3.0,
            (x[1] + 2.0 * y[1]) / 3.0,
            (x[2] + 2.0 * y[2]) / 3.0,
        ]
    };
    let cubic = spline(
        &[p0, third(p0, p1), third(p2, p1), p2],
        3,
        &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    );
    assert_holds("elevated cubic", &cubic, &k, exact, 1e-8 * exact);
    // and over a sub-interval of a curve with an interior knot
    let split = spline(
        &[p0, third(p0, p1), third(p2, p1), p2],
        3,
        &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    );
    let first_half = split
        .length_bound(&k, &Extent1d::from_min_max(0.0, 0.5), 1e-8)
        .unwrap();
    let half = {
        // int_0^0.5 of the same speed: t = s / 2
        0.5 * quadratic_root_integral(a * 0.25, b * 0.5, c)
    };
    // asked 1e-9 wide: below the floor its rounding allows over the pieces it needs
    // (a few 1e-9), so refused, naming that floor
    match split.length_bound(&k, &Extent1d::from_min_max(0.0, 0.5), 1e-9) {
        Err(SolidError::Failed(f)) => match f.reason {
            Reason::Curve(CurveFailure::LengthBelowFloor { asked, floor, .. }) => {
                assert_eq!(asked, 1e-9);
                assert!(floor > 1e-9 && floor < 1e-8, "{floor}");
            }
            other => panic!("another reason: {other:?}"),
        },
        other => panic!("not refused: {other:?}"),
    }
    assert!(
        first_half.lower <= half && half <= first_half.upper,
        "{half} {first_half:?}"
    );
}

/// The floor a refusal names: asked for a bracket 0 wide, a curve is halved until its widest
/// piece is mostly its own rounding and refused, naming the narrowest bracket it proves (the
/// pieces' derived rounding, summed) and their count; asked for that width, it returns a
/// bracket that wide, holding the exact length.
#[test]
fn a_bracket_asked_below_its_floor_is_refused_naming_it() {
    let k = Kernel::default();
    let floor_of = |c: &Curve| -> (f64, usize) {
        match c.length_bound(&k, &c.natural_interval(), 0.0) {
            Err(SolidError::Failed(f)) => match f.reason {
                Reason::Curve(CurveFailure::LengthBelowFloor {
                    asked,
                    floor,
                    pieces,
                }) => {
                    assert_eq!(asked, 0.0);
                    (floor, pieces)
                }
                other => panic!("another reason: {other:?}"),
            },
            other => panic!("not refused: {other:?}"),
        }
    };
    let arc = Curve::from(curves::create_arc(Point3::new(0.0, 0.0, 0.0), 2.0, 0.0, 60.0).unwrap());
    let parabola = spline(
        &[[0.0, 0.0, 0.0], [1.0, 2.0, 0.0], [3.0, 0.0, 0.0]],
        2,
        &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    );
    for (label, c, exact) in [
        ("arc", &arc, 2.0 * 60.0_f64.to_radians()),
        ("parabola", &parabola, 3.754_636_412_317_107),
    ] {
        let (floor, pieces) = floor_of(c);
        println!("FLOOR {label} floor={floor:e} pieces={pieces}");
        assert!(
            floor > 0.0 && floor < 1e-7 * exact && pieces > 1,
            "{label}: {floor} {pieces}"
        );
        let b = c.length_bound(&k, &c.natural_interval(), floor).unwrap();
        assert!(b.lower <= exact && exact <= b.upper, "{label}: {b:?}");
        assert!(b.upper - b.lower <= floor, "{label}: {b:?}");
    }
}

/// The cap a refusal names: a cubic zigzag of 200 control points 0.01 apart, alternating 1
/// up and down, turns sharply about 200 times over a length near 400. Asked for a bracket
/// 1e-8 wide, which its rounding allows (its pieces are small), it needs more pieces than
/// the cap and is refused, naming the width asked, the width reached and the cap.
#[test]
fn a_bracket_past_the_piece_cap_is_refused_naming_it() {
    let k = Kernel::default();
    let n: i32 = 200;
    let points: Vec<[f64; 3]> = (0..n)
        .map(|i| {
            [
                0.01 * f64::from(i),
                if i % 2 == 0 { 1.0 } else { -1.0 },
                0.0,
            ]
        })
        .collect();
    let mut knots = vec![0.0; 4];
    knots.extend((1..n - 3).map(f64::from));
    knots.extend(vec![f64::from(n - 3); 4]);
    let zigzag = spline(&points, 3, &knots);
    match zigzag.length_bound(&k, &zigzag.natural_interval(), 1e-8) {
        Err(SolidError::Failed(f)) => match f.reason {
            Reason::Curve(CurveFailure::LengthPastPieceCap {
                asked,
                reached,
                pieces,
            }) => {
                println!("CAP asked={asked:e} reached={reached:e} pieces={pieces}");
                assert_eq!(asked, 1e-8);
                assert!(reached > asked && reached.is_finite(), "{reached}");
                assert_eq!(pieces, MAX_PIECES);
            }
            other => panic!("another reason: {other:?}"),
        },
        other => panic!("not refused: {other:?}"),
    }
}

/// The cone frustum's top arc (`issue_2343`'s `cone_frustum_corner_is_a_setback_beside_the_cone`,
/// as its corner meets it mid-session): a rational quadratic quarter circle of radius
/// `10 - 6 tan 30` at z = 6 over `[1, 1.25]`, the knots `0.75, 1, 1.25` (a span of 0.25 whose
/// largest knot is 1.25), its homogeneous points as dumped (#14434).
fn cone_arc() -> Curve {
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let cpts = [
        [-1.2006250554860857e-15, -6.535898384862246, 6.0, 1.0],
        [4.621578069082297, -4.6215780690822985, 4.242640687119286, s],
        [6.535898384862246, 0.0, 6.0, 1.0],
        [4.621578069082298, 4.621578069082298, 4.242640687119286, s],
        [4.0020835182869525e-16, 6.535898384862246, 6.0, 1.0],
    ]
    .iter()
    .map(|q| CPoint::new(q[0], q[1], q[2], q[3]))
    .collect();
    let knots = vec![0.75, 0.75, 0.75, 1.0, 1.0, 1.25, 1.25, 1.25];
    let nurb = Nurb::new(cpts, 2, knots).unwrap();
    Curve::from(BSplineCurve::from_gw_nurb(3, &nurb))
}

/// The cone frustum's quarter arc has length `π r / 2`. The length certificate must fit
/// within a thousandth of the corner's tolerance (`4e-5`) and still refuse a zero-width
/// request: `π r / 2` cannot be represented exactly as a binary float.
#[test]
fn the_cone_frustum_arc_certifies_its_closed_form_length() {
    let k = Kernel::default();
    let arc = cone_arc();
    let ivl = Extent1d::from_min_max(1.0, 1.25);
    let rt = 10.0 - 6.0 * det::tan(std::f64::consts::PI / 6.0);
    let exact = 0.5 * std::f64::consts::PI * rt;
    let b = arc.length_bound(&k, &ivl, 4e-8).unwrap();
    println!(
        "LEN cone arc exact={exact} {b:?} width={:e}",
        b.upper - b.lower
    );
    assert!(b.lower <= exact && exact <= b.upper, "{exact} not in {b:?}");
    assert!(b.upper - b.lower <= 4e-8, "{b:?}");
    let (floor, pieces) = match arc.length_bound(&k, &ivl, 0.0) {
        Err(SolidError::Failed(f)) => match f.reason {
            Reason::Curve(CurveFailure::LengthBelowFloor { floor, pieces, .. }) => (floor, pieces),
            other => panic!("another reason: {other:?}"),
        },
        other => panic!("not refused: {other:?}"),
    };
    println!("FLOOR cone arc floor={floor:e} pieces={pieces}");
    assert!(floor > 0.0 && floor <= 4e-8, "floor {floor:e}");
    assert!(pieces <= MAX_PIECES, "{pieces}");
}

#[test]
fn the_quadratic_length_limit_keeps_its_piece_budget() {
    let k = Kernel::default();
    let curve = spline(
        &[[0.0, 0.0, 0.0], [0.5, 0.1, 0.0], [1.0, 0.0, 0.0]],
        2,
        &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    );
    // The integral of sqrt(1 + 0.2² (1 - 2t)²) is about 1.00662723, below the limit.
    let interval = curve.natural_interval();
    let limit = 1.006629;
    assert_eq!(
        curve
            .proved_length_at_most(&k, &interval, limit, 64)
            .unwrap(),
        None
    );
    assert_eq!(
        curve
            .proved_length_at_most(&k, &interval, limit, MAX_PIECES)
            .unwrap(),
        Some(true)
    );
}

/// Asking whether the length is at most a limit is settled from the enclosure, where asking for a
/// bracket that narrow is refused: the zigzag above is near 400 long and a bracket 1e-8 wide is
/// refused at the piece cap, while "at most 1e-8" is settled at once from its lower end. A
/// parabola's exact length, from closed form, is settled either side of by the one end that
/// proves it. And a degenerate curve, whose whole extent lies within the bound's own rounding so
/// no piece carries an upper end, settles neither, and stops at the pieces the caller allows.
#[test]
fn a_length_limit_is_settled_from_the_enclosure_where_narrowing_to_it_is_not() {
    let k = Kernel::default();
    let n: i32 = 200;
    let points: Vec<[f64; 3]> = (0..n)
        .map(|i| {
            [
                0.01 * f64::from(i),
                if i % 2 == 0 { 1.0 } else { -1.0 },
                0.0,
            ]
        })
        .collect();
    let mut knots = vec![0.0; 4];
    knots.extend((1..n - 3).map(f64::from));
    knots.extend(vec![f64::from(n - 3); 4]);
    let zigzag = spline(&points, 3, &knots);
    let ivl = zigzag.natural_interval();
    match zigzag.length_bound(&k, &ivl, 1e-8) {
        Err(SolidError::Failed(f)) => assert!(matches!(
            f.reason,
            Reason::Curve(CurveFailure::LengthPastPieceCap { .. })
        )),
        other => panic!("narrowing to 1e-8 is not refused: {other:?}"),
    }
    assert_eq!(
        zigzag
            .proved_length_at_most(&k, &ivl, 1e-8, MAX_PIECES)
            .unwrap(),
        Some(false),
        "at most 1e-8, settled from the lower end"
    );

    let parabola = spline(
        &[[0.0, 0.0, 0.0], [1.0, 2.0, 0.0], [3.0, 0.0, 0.0]],
        2,
        &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    );
    let exact = 3.754_636_412_317_107;
    let pivl = parabola.natural_interval();
    assert_eq!(
        parabola
            .proved_length_at_most(&k, &pivl, 0.5 * exact, MAX_PIECES)
            .unwrap(),
        Some(false),
        "a limit below {exact}"
    );
    assert_eq!(
        parabola
            .proved_length_at_most(&k, &pivl, 2.0 * exact, MAX_PIECES)
            .unwrap(),
        Some(true),
        "a limit above {exact}"
    );

    // one point written four times: every piece's chord is within its own rounding, so none
    // carries an upper end and no halving settles it
    let point = spline(
        &[
            [1.0, 2.0, 3.0],
            [1.0, 2.0, 3.0],
            [1.0, 2.0, 3.0],
            [1.0, 2.0, 3.0],
        ],
        3,
        &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    );
    assert_eq!(
        point
            .proved_length_at_most(&k, &point.natural_interval(), 1e-6, 64)
            .unwrap(),
        None,
        "a degenerate curve settles neither, and stops at the pieces allowed"
    );
}

#[test]
fn a_length_limit_proof_observes_cancellation_during_refinement() {
    let mut k = Kernel::default();
    let parabola = spline(
        &[[0.0, 0.0, 0.0], [1.0, 2.0, 0.0], [3.0, 0.0, 0.0]],
        2,
        &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    );
    let ivl = parabola.natural_interval();
    // The exact length lies inside the initial chord/tangent-cone enclosure,
    // so this limit requires refinement rather than settling at the first poll.
    let exact = quadratic_root_integral(68.0, -56.0, 20.0);
    let token = solidcore::kernel::CancelToken::after_polls(2);
    k.set_cancel_token(token.clone());
    let error = parabola
        .proved_length_at_most(&k, &ivl, exact, MAX_PIECES)
        .unwrap_err();
    assert!(error.is_cancelled());
    assert_eq!(token.polls(), Some(2));

    k.clear_cancel_token();
    // Limits below and above the exact length retain their certified answers.
    for (limit, expected) in [(0.5 * exact, false), (2.0 * exact, true)] {
        assert_eq!(
            parabola
                .proved_length_at_most(&k, &ivl, limit, MAX_PIECES)
                .unwrap(),
            Some(expected)
        );
    }
}

#[test]
fn a_narrow_length_proof_observes_cancellation_during_refinement() {
    let mut k = Kernel::default();
    let arc = cone_arc();
    let interval = Extent1d::from_min_max(1.0, 1.25);
    let token = solidcore::kernel::CancelToken::after_polls(3);
    k.set_cancel_token(token.clone());
    let error = arc.length_bound(&k, &interval, 0.0).unwrap_err();
    assert!(error.is_cancelled());
    assert_eq!(token.polls(), Some(3));
}
