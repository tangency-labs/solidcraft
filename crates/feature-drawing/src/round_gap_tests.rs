use super::*;
use std::f64::consts::PI;

const UP: Vec2 = Vec2 { x: 0.0, y: 1.0 };

/// The top left round of a part whose left side runs up to (0, 0), as one arc: from there to the top.
fn round(radius: f64) -> Seg2 {
    Seg2::Arc { center: Vec2::new(radius, 0.0), radius, start: PI, sweep: -FRAC_PI_2 }
}

/// How far up the stretch from (0, -10) to (0, 0) goes on past `lines`, with a gap of 1.
fn up(lines: &[Seg2]) -> f64 {
    past_rounds((Vec2::new(0.0, -10.0), Vec2::new(0.0, 0.0)), UP, &lines.iter(), 1.0).map_or(0.0, |(low, high)| {
        assert!(low.dist(Vec2::new(0.0, -10.0)) < 1e-12 && high.x.abs() < 1e-12, "{low:?} {high:?}");
        high.y
    })
}

/// By hand: a round of 15 is 1 aside where 15 cos t = 14, sqrt(15² - 14²) = 5.385 up; one of 2 where
/// 2 cos t = 1, sqrt(3) up; one of 1 exactly at its top, and a smaller one never, so its whole height.
#[test]
fn a_stretch_goes_on_until_the_round_is_a_gap_aside() {
    for (radius, height) in [(15.0, 29.0_f64.sqrt()), (2.0, 3.0_f64.sqrt()), (1.0, 1.0), (0.5, 0.5)] {
        assert!((up(&[round(radius)]) - height).abs() < 1e-9, "R{radius}: {}", up(&[round(radius)]));
    }
}

/// The same round drawn from its other end, in three pieces out of order, as a whole circle, or
/// curving to the other side gives the same; one that ends after 10 degrees counts as far as it goes.
#[test]
fn how_a_round_is_drawn_does_not_matter() {
    let center = Vec2::new(15.0, 0.0);
    let piece = |from: f64, to: f64| Seg2::Arc { center, radius: 15.0, start: PI - from, sweep: from - to };
    let height = 29.0_f64.sqrt();
    let drawn = [
        ("backwards", vec![Seg2::Arc { center, radius: 15.0, start: FRAC_PI_2, sweep: FRAC_PI_2 }]),
        ("pieces", vec![piece(0.3, FRAC_PI_2), piece(0.0, 0.1), piece(0.1, 0.3)]),
        ("circle", vec![Seg2::Arc { center, radius: 15.0, start: 1.0, sweep: TAU }]),
        ("left", vec![Seg2::Arc { center: Vec2::new(-15.0, 0.0), radius: 15.0, start: 0.0, sweep: FRAC_PI_2 }]),
    ];
    for (what, lines) in drawn {
        assert!((up(&lines) - height).abs() < 1e-9, "{what}: {}", up(&lines));
    }
    let short = 10.0_f64.to_radians();
    assert!((up(&[piece(0.0, short)]) - 15.0 * short.det_sin()).abs() < 1e-9);
}

/// The lower end goes on past a round the same way, given either end first.
#[test]
fn both_ends_go_on_past_their_rounds() {
    let lower = Seg2::Arc { center: Vec2::new(2.0, -10.0), radius: 2.0, start: PI, sweep: FRAC_PI_2 };
    let (a, b) = (Vec2::new(0.0, -10.0), Vec2::new(0.0, 0.0));
    for reach in [(a, b), (b, a)] {
        let (low, high) = past_rounds(reach, UP, &[lower, round(2.0)].iter(), 1.0).unwrap();
        assert!((low.y + 10.0 + 3.0_f64.sqrt()).abs() < 1e-9 && (high.y - 3.0_f64.sqrt()).abs() < 1e-9, "{low:?} {high:?}");
    }
}

/// A straight chamfer, an arc that leaves across the line, one that only comes from below, and one that
/// starts elsewhere are no round the edge runs into.
#[test]
fn other_lines_leave_the_stretch_as_it_was() {
    let others = [
        Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(5.0, 5.0) },
        Seg2::Arc { center: Vec2::new(0.0, 5.0), radius: 5.0, start: -FRAC_PI_2, sweep: FRAC_PI_2 },
        Seg2::Arc { center: Vec2::new(5.0, 0.0), radius: 5.0, start: PI, sweep: FRAC_PI_2 },
        Seg2::Arc { center: Vec2::new(5.0, 3.0), radius: 5.0, start: PI, sweep: -FRAC_PI_2 },
    ];
    for other in others {
        assert_eq!(up(&[other]), 0.0, "{other:?}");
    }
    assert_eq!(up(&[]), 0.0);
}
