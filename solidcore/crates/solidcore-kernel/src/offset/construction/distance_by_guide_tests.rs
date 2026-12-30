#![allow(clippy::disallowed_methods)] // the tests' closed forms

use core::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI};

use super::*;

/// The quarter circle of radius `r` about the z axis from the angle `quarter` quarter turns.
fn quarter(r: f64, quarter: usize) -> Vec<[f64; 4]> {
    let turn = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]];
    let (a, b) = (turn[quarter % 4], turn[(quarter + 1) % 4]);
    let w = FRAC_1_SQRT_2;
    vec![
        [r * a[0], r * a[1], 0.0, 1.0],
        [r * (a[0] + b[0]) * w, r * (a[1] + b[1]) * w, 0.0, w],
        [r * b[0], r * b[1], 0.0, 1.0],
    ]
}

/// `y = x^2 / 20` from `x = 0` to 12 in two spans, parted at `x = 5`.
fn parabola() -> Vec<Vec<[f64; 4]>> {
    let span = |a: f64, b: f64| {
        vec![
            [a, a * a / 20.0, 0.0, 1.0],
            [0.5 * (a + b), a * b / 20.0, 0.0, 1.0],
            [b, b * b / 20.0, 0.0, 1.0],
        ]
    };
    vec![span(0.0, 5.0), span(5.0, 12.0)]
}

/// The arc length of `y = x^2 / 20` from 0 to `x`: with `t = x / 10`,
/// `5 (t sqrt(1 + t^2) + asinh t)`.
fn parabola_length(x: f64) -> f64 {
    let t = x / 10.0;
    5.0 * (t * (1.0 + t * t).sqrt() + t.asinh())
}

fn stations(at: &[[f64; 2]], smooth: bool) -> Stations {
    Stations::new(at, smooth).unwrap()
}

/// Positions on a half circle are the angle's share, whatever the distance from it, and on a
/// parabola the arc length's of the point whose normal goes through.
#[test]
fn the_position_is_the_feet_share_of_the_arc_length() {
    let half = Guide::new(&[quarter(10.0, 0), quarter(10.0, 1)], 1e-6).unwrap();
    assert!((half.length() - 10.0 * PI).abs() < 1e-12 && !half.is_closed());
    for i in 0..=60 {
        let angle = PI * f64::from(i) / 60.0;
        for r in [0.5, 7.0, 10.0, 42.0] {
            let x = Vec3::new(r * angle.cos(), r * angle.sin(), 3.0);
            assert!((half.position(x) - angle / PI).abs() < 1e-12, "{angle} {r}");
        }
        let (at, tangent) = half.at_position(angle / PI).unwrap();
        let (c, s) = (angle.cos(), angle.sin());
        assert!((at - Vec3::new(10.0 * c, 10.0 * s, 0.0)).length() < 1e-12);
        assert!((tangent - Vec3::new(-s, c, 0.0)).length() < 1e-12);
    }
    let bowl = Guide::new(&parabola(), 1e-6).unwrap();
    let whole = parabola_length(12.0);
    assert!((bowl.length() - whole).abs() < 1e-12 * whole);
    for i in 0..=48 {
        let x = 0.25 * f64::from(i);
        let up = Vec3::new(-x / 10.0, 1.0, 0.0);
        for m in [-20.0, -1.0, 0.0, 5.0] {
            let p = Vec3::new(x, x * x / 20.0, 0.0) + up * (m / up.length());
            let got = bowl.position(p);
            assert!((got - parabola_length(x) / whole).abs() < 1e-12, "{x} {m}");
        }
    }
}

/// A ball of space is clear of a guide's jumps and centres of curvature, or says which is there:
/// a half circle's centre bends, the ray opposite its middle jumps from one end to the other, and
/// beside its end the end is the foot. The answer is safe, not sharp: a ball is clear of a second
/// foot where the ends are farther apart in distance than its diameter (30 and
/// 36.06 from `(10, -30)`).
#[test]
fn a_ball_with_two_feet_or_a_centre_of_curvature_says_so() {
    let half = Guide::new(&[quarter(10.0, 0), quarter(10.0, 1)], 1e-6).unwrap();
    let feet = |x: f64, y: f64, reach: f64| half.feet(Vec3::new(x, y, 1.0), reach, half.cells());
    assert!(feet(0.0, 8.0, 0.5).is_ok());
    assert!(feet(10.0, -30.0, 0.5).is_ok());
    assert!(feet(0.0, 200.0, 2.0).is_ok());
    assert!(matches!(feet(0.0, -30.0, 0.0), Err(Unclear::Jumps)));
    assert!(matches!(feet(1.0, -30.0, 3.0), Err(Unclear::Jumps)));
    assert!(feet(0.0, 0.2, 0.0).is_err());
    // a third of a turn past a quarter circle's start, still nearer to it than to its end
    let short = Guide::new(&[quarter(10.0, 0)], 1e-6).unwrap();
    let past = Vec3::new(-5.0, -5.0 * 3.0_f64.sqrt(), 1.0);
    assert!(short.feet(past, 0.5, short.cells()).is_ok());
    assert_eq!(short.position(past), 0.0);
    // 130 degrees past its other end, where it curves away from there
    let past = Vec3::new(
        -10.0 * (40.0_f64).to_radians().cos(),
        -10.0 * (40.0_f64).to_radians().sin(),
        1.0,
    );
    assert_eq!(short.position(past), 1.0);
    let round: Vec<_> = (0..4).map(|q| quarter(10.0, q)).collect();
    let round = Guide::new(&round, 1e-6).unwrap();
    assert!(round.is_closed());
    // over the closed guide's start
    assert!(round
        .feet(Vec3::new(9.0, 0.0, 0.0), 1.0, round.cells())
        .is_ok());
}

/// A corner, a net with a weight of nothing and no spans make no guide; a closed one needs one
/// distance where it starts and ends.
#[test]
fn curves_that_are_no_guide_are_refused() {
    assert!(matches!(Guide::new(&[], 1e-6), Err(GuideRefusal::NoCurve)));
    let flat = vec![vec![[0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 0.0]]];
    assert!(matches!(
        Guide::new(&flat, 1e-6),
        Err(GuideRefusal::NoCurve)
    ));
    let line = |a: [f64; 2], b: [f64; 2]| vec![[a[0], a[1], 0.0, 1.0], [b[0], b[1], 0.0, 1.0]];
    let bent = [line([0.0, 0.0], [5.0, 0.0]), line([5.0, 0.0], [5.0, 5.0])];
    assert!(matches!(
        Guide::new(&bent, 1e-6),
        Err(GuideRefusal::Corner { at }) if at == [5.0, 0.0, 0.0]
    ));
    let round: Vec<_> = (0..4).map(|q| quarter(10.0, q)).collect();
    let round = Guide::new(&round, 1e-6).unwrap();
    let by = |at: &[[f64; 2]]| {
        DistanceByGuide::new(stations(at, false), round.clone(), 20.0, 1e-3).map(|c| c.planes())
    };
    assert!(matches!(
        by(&[[0.0, 1.0], [1.0, 2.0]]),
        Err(GuideRefusal::ClosedEnds)
    ));
    let planes = by(&[[0.0, 1.0], [0.25, 4.0], [1.0, 1.0]]).unwrap();
    assert_eq!(planes.len(), 2, "a circle's own joints part nothing");
    assert!((planes[0].at - Vec3::new(0.0, 10.0, 0.0)).length() < 1e-12);
    assert!((planes[1].at - Vec3::new(10.0, 0.0, 0.0)).length() < 1e-12);
}

/// An open guide's ends hold the distance past them, and each run goes on smoothly past its own
/// ends: on a quarter circle turned on, the angle's share runs on below 0 and above 1.
#[test]
fn a_run_goes_on_past_its_ends() {
    let arc = Guide::new(&[quarter(10.0, 0)], 1e-6).unwrap();
    let at = [[0.0, 2.0], [1.0, 5.0]];
    let by = DistanceByGuide::new(stations(&at, false), arc, 20.0, 1e-3).unwrap();
    let [before, on, after] = by.runs() else {
        panic!("{}", by.runs().len())
    };
    assert_eq!(
        (before.constant(), after.constant()),
        (Some(2.0), Some(5.0))
    );
    for i in -10..=100 {
        let share = f64::from(i) / 90.0;
        let angle = share * FRAC_PI_2;
        let x = Vec3::new(8.0 * angle.cos(), 8.0 * angle.sin(), 0.0);
        assert!(
            (by.on_run(on, x) - (2.0 + 3.0 * share)).abs() < 1e-11,
            "{i}"
        );
        let held = 2.0 + 3.0 * share.clamp(0.0, 1.0);
        assert!((by.at(x).unwrap() - held).abs() < 1e-11, "{i}");
    }
    let run = |p: &[f64]| by.run_of(p).map(Run::constant);
    assert_eq!(run(&[0.0, 0.2]), Some(None));
    assert_eq!(
        (run(&[0.0]), run(&[1.0])),
        (Some(Some(2.0)), Some(Some(5.0)))
    );
}
