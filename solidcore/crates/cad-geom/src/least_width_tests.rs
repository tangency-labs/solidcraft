use super::*;

const UP: [f64; 3] = [0.0, 0.0, 1.0];
const NEAR: f64 = 1e-12;

/// The least width of `points` about the origin, to 1e-13.
fn solve(points: &[[f64; 3]], normal: [f64; 3], facing: Facing) -> Result<LeastWidth, NoWidth> {
    least_width(points, [0.0; 3], normal, facing, 1e-13, || false)
}

/// The answer, proven: every point lies between the planes, and the bound from below is met.
fn proven(points: &[[f64; 3]], normal: [f64; 3], facing: Facing) -> LeastWidth {
    let found = solve(points, normal, facing).unwrap();
    let open = found.width - found.at_least;
    assert!(open <= found.rounding.max(1e-13), "{found:?}");
    let off = |p: &[f64; 3]| dot(sub(*p, found.middle), found.normal).abs();
    let farthest = points.iter().map(off).fold(0.0, f64::max);
    assert!(
        (farthest - found.width / 2.0).abs() < NEAR,
        "{farthest} in {found:?}"
    );
    found
}

/// `n` by `n` points over an 80 by 40 plate, `z` high at the shares `(s, t)` of its sides.
fn plate(n: usize, z: impl Fn(f64, f64) -> f64) -> Vec<[f64; 3]> {
    let share = |i: usize| i as f64 / (n - 1) as f64;
    (0..n * n)
        .map(|i| (share(i % n), share(i / n)))
        .map(|(s, t)| [80.0 * s, 40.0 * t, z(s, t)])
        .collect()
}

/// A third of a turn about (1, 1, 1), which takes x to y, y to z and z to x, then a move.
fn moved(p: [f64; 3]) -> [f64; 3] {
    [p[2] + 100.0, p[0] + 200.0, p[1] - 300.0]
}

/// Repeatable numbers from 0 to 1.
fn numbers(mut seed: u64) -> impl FnMut() -> f64 {
    move || {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) as f64 / (1_u64 << 31) as f64
    }
}

/// An 80 by 40 plate with one corner 0.08 up. Its two diagonals pass each other 0.04 apart in the
/// middle, and planes along both hold the corners. They rise 0.04 along each side, so they lean by
/// 0.04/80 and 0.04/40, which brings them closer by 1/√(1 + 0.0005² + 0.001²). Held level, they
/// are 0.08 apart.
#[test]
fn a_plate_with_one_corner_up_is_half_as_wide_when_the_planes_may_lean() {
    let leaning = 0.04 / 1.000_001_25_f64.sqrt();
    // A twisted plate has all its points as close as its corners: s t - s/2 - t/2 + 1/4 is
    // (s - 1/2)(t - 1/2), a quarter at most either way.
    for n in [2, 3, 9, 101] {
        let points = plate(n, |s, t| 0.08 * s * t);
        let found = proven(&points, UP, Facing::Any);
        assert!((found.width - leaning).abs() < NEAR, "{n}: {found:?}");
        let held = proven(&points, UP, Facing::Held);
        assert!(
            (held.width - 0.08).abs() < NEAR && held.normal == UP,
            "{n}: {held:?}"
        );
        assert!((held.middle[2] - 0.04).abs() < NEAR, "{n}: {held:?}");
    }
}

/// The front of the plate, y = 0, 30 high: y grows by 0.1 along its 80 and by 0.06 up its 30. Free,
/// it is flat. Turning about z alone takes out the 0.1 and not the lean of 0.06, seen from above
/// between two lines that rise 0.1 in 80. Held, it is 0.16.
#[test]
fn planes_that_only_turn_about_an_axis_keep_the_lean_against_it() {
    let front = |s: f64, t: f64| [80.0 * s, 0.1 * s + 0.06 * t, 30.0 * t];
    let points = [
        front(0.0, 0.0),
        front(1.0, 0.0),
        front(0.0, 1.0),
        front(1.0, 1.0),
        front(0.5, 0.5),
    ];
    let out = [0.0, -1.0, 0.0];
    assert!(proven(&points, out, Facing::Any).width < NEAR);
    let turning = proven(&points, out, Facing::About(UP));
    let lean = 0.06 * 80.0 / (80.0_f64 * 80.0 + 0.1 * 0.1).sqrt();
    assert!((turning.width - lean).abs() < NEAR, "{turning:?}");
    assert!(
        turning.normal[2].abs() < 1e-15,
        "still square to the axis: {turning:?}"
    );
    assert!((proven(&points, out, Facing::Held).width - 0.16).abs() < NEAR);
}

/// A slope of 45° whose points are 0.02 off it, up and down in turn: turning about z moves it by
/// the same angle everywhere, so it keeps 45° and the width.
#[test]
fn planes_turned_about_an_axis_keep_their_angle_to_it() {
    let slope = std::f64::consts::FRAC_1_SQRT_2;
    let normal = [slope, 0.0, slope];
    let (mut points, side) = (Vec::new(), 10.0);
    for (i, along) in [-side, 0.0, side].into_iter().enumerate() {
        for (j, y) in [-side, 0.0, side].into_iter().enumerate() {
            let off = if (i + j) % 2 == 0 { 0.02 } else { -0.02 };
            points.push([(along + off) * slope, y, (off - along) * slope]);
        }
    }
    let found = proven(&points, normal, Facing::About(UP));
    assert!((found.width - 0.04).abs() < NEAR, "{found:?}");
    assert!((found.normal[2] - slope).abs() < NEAR, "{found:?}");
}

/// Across the 3 of a 1 by 2 by 3 box every small turn makes it wider, but it is 1 the other way.
#[test]
fn the_least_width_is_the_least_of_all_ways_not_the_nearest() {
    let corner = |i: usize| {
        [
            (i & 1) as f64,
            (i >> 1 & 1) as f64 * 2.0,
            (i >> 2 & 1) as f64 * 3.0,
        ]
    };
    let points: Vec<[f64; 3]> = (0..8).map(corner).collect();
    let found = proven(&points, UP, Facing::Any);
    assert!(
        (found.width - 1.0).abs() < NEAR && found.normal[0].abs() > 0.999,
        "{found:?}"
    );
    let turned = proven(&points, [0.0, 1.0, 0.0], Facing::About(UP));
    assert!((turned.width - 1.0).abs() < NEAR, "{turned:?}");
}

#[test]
fn a_common_rigid_move_changes_no_width() {
    let points = plate(9, |s, t| {
        0.03 * (7.0 * s).fract() - 0.02 * (5.0 * t).fract() + 0.05 * s * t
    });
    let there: Vec<[f64; 3]> = points.iter().copied().map(moved).collect();
    let around = |v: [f64; 3]| sub(moved(v), moved([0.0; 3]));
    let lean = [0.6, 0.0, 0.8];
    for (normal, facing, turned) in [
        (UP, Facing::Any, Facing::Any),
        (UP, Facing::Held, Facing::Held),
        (lean, Facing::About(UP), Facing::About(around(UP))),
    ] {
        let here = proven(&points, normal, facing);
        let there = least_width(
            &there,
            moved([0.0; 3]),
            around(normal),
            turned,
            1e-13,
            || false,
        )
        .unwrap();
        assert!(
            (here.width - there.width).abs() < NEAR,
            "{facing:?}: {here:?} {there:?}"
        );
        let normal = sub(around(here.normal), there.normal);
        assert!(length(normal) < 1e-9, "{facing:?}: {here:?} {there:?}");
    }
}

/// Points along a slanted line, and one beside its middle, which sticks out in none of the ways
/// tried first: still a flat set. Without it they are on one line.
#[test]
fn one_point_beside_a_line_is_found() {
    let mut points: Vec<[f64; 3]> = (0..9)
        .map(|i| [2.0 * f64::from(i), f64::from(i), 0.0])
        .collect();
    assert_eq!(solve(&points, UP, Facing::Any), Err(NoWidth::OnOneLine));
    points.insert(4, [8.0, 4.001, 0.0]);
    let found = proven(&points, UP, Facing::Any);
    assert!(
        found.width < NEAR && (found.normal[2] - 1.0).abs() < NEAR,
        "{found:?}"
    );
}

/// Two lines 1e-8 apart that run along x but for 1e-7 in 2e6: level planes hold them. Only the last
/// digits of the four ends tell the two directions apart, and every other two lines between the
/// ends give planes about twice as far apart.
#[test]
fn lines_close_to_parallel_still_give_the_way_the_planes_face() {
    let ends = [
        [-1e6, 0.0, 0.0],
        [1e6, 0.0, 0.0],
        [-1e6, -1e-7, 1e-8],
        [1e6, 1e-7, 1e-8],
    ];
    let leaning = [0.0, -0.2, 0.96_f64.sqrt()];
    // As they are, and with the numbers of a part of an ordinary size: 1e-4 in 200, 1e-5 apart.
    let smaller = ends.map(|[x, y, z]| [x / 1e4, y * 1e3, z * 1e3]);
    for (points, apart) in [(ends, 1e-8), (smaller, 1e-5)] {
        let found = proven(&points, leaning, Facing::Any);
        assert!(
            (found.width - apart).abs() < 1e-6 * apart && found.normal[2] > 1.0 - NEAR,
            "{found:?}"
        );
        assert!(found.rounding < 0.8 * apart, "{found:?}");
    }
    // Three of them, 1e-7 beside the line through two, lie on one plane.
    assert!(proven(&ends[..3], leaning, Facing::Any).width < 1e-12);
    // On one line to the digits they are given with, they are on it.
    let line: Vec<[f64; 3]> = (0..9)
        .map(|i| [0.1, 0.2, 0.7].map(|c| c * f64::from(i)))
        .collect();
    assert_eq!(solve(&line, leaning, Facing::Any), Err(NoWidth::OnOneLine));
}

/// Planes that lean by 1e-10 against the axis they turn about still lean every way in a turn: over
/// 2e6 that is 2e-4 along each side, all there is to these points.
#[test]
fn a_turn_counts_however_little_the_planes_lean() {
    let lean = 1e-10;
    let points =
        [[1e6, 1e6], [1e6, -1e6], [-1e6, 1e6], [-1e6, -1e6]].map(|[x, y]| [x, y, -lean * y]);
    let normal = [lean, 0.0, 1.0];
    let held = proven(&points, normal, Facing::Held);
    assert!((held.width - 4e-4).abs() < NEAR, "{held:?}");
    let turned = proven(&points, normal, Facing::About(UP));
    assert!(
        turned.width < NEAR && (turned.normal[1] - lean).abs() < 1e-6 * lean,
        "{turned:?}"
    );
}

/// How far rounding can put a width off grows with the numbers it is worked out from: all of them
/// when the planes may lean, only those along the normal when they are held.
#[test]
fn rounding_goes_by_the_numbers_a_width_is_worked_out_from() {
    // Exact beside 1e6 too.
    const STEP: f64 = 1.0 / 1024.0;
    let square = |side: f64, z: f64| {
        [[0.0, 0.0], [side, 0.0], [0.0, side], [side, side]]
            .map(|[x, y]| [x, y, z + STEP * x / side])
    };
    for (side, z, facing, digits) in [
        (100.0, 0.0, Facing::Any, 100.0 * 2.0_f64.sqrt()),
        (1e6, 0.0, Facing::Any, 1e6 * 2.0_f64.sqrt()),
        (1e6, 0.0, Facing::Held, STEP),
        (100.0, 1e6, Facing::Held, 1e6),
        (100.0, 1e6, Facing::About([1.0, 0.0, 0.0]), 1e6),
    ] {
        let rounding = proven(&square(side, z), UP, facing).rounding;
        let expected = 32.0 * f64::EPSILON * digits;
        assert!(
            (rounding / expected - 1.0).abs() < 1e-2,
            "{side} {z} {facing:?}: {rounding}, not {expected}"
        );
        // Worked out about another origin, the numbers taken from each other count too.
        let away = [0.0, 0.0, 3.0 * z + 1.0];
        let moved = least_width(&square(side, z), away, UP, facing, 1e-13, || false).unwrap();
        assert!(moved.rounding > rounding, "{moved:?}");
    }
}

/// Points at random in a flat box, and in a cube, where many ways compete: none of 20,000 ways the
/// planes can face is narrower than the answer.
#[test]
fn no_way_the_planes_can_face_is_narrower() {
    let mut next = numbers(7);
    for (count, height) in [(5, 1.0), (12, 0.1), (40, 1.0), (300, 0.02)] {
        let points: Vec<[f64; 3]> = (0..count)
            .map(|_| [next(), next(), next() * height])
            .collect();
        let free = proven(&points, UP, Facing::Any).width;
        let lean = [0.6, 0.0, 0.8];
        let turning = proven(&points, lean, Facing::About(UP)).width;
        for _ in 0..20_000 {
            let way = [next() - 0.5, next() - 0.5, next() - 0.5];
            let Some(way) = unit(way) else { continue };
            assert!(
                width_below(&points, way, free - NEAR).is_none(),
                "{count}: {way:?} under {free}"
            );
            let Some(flat) = unit([way[0], way[1], 0.0]) else {
                continue;
            };
            let turned = [0.6 * flat[0], 0.6 * flat[1], 0.8];
            assert!(
                width_below(&points, turned, turning - NEAR).is_none(),
                "{count}: {turned:?} under {turning}"
            );
        }
    }
}

/// A dome touches a plane anywhere on it, and a ball has nearly the same width every way: the
/// hardest points there are. The search stays short, and its two bounds hold the width.
#[test]
fn many_points_that_all_could_decide_take_few_steps() {
    // A dome 0.05 high over a round face of 100 across, the same all round: planes level on it.
    let mut next = numbers(3);
    let dome: Vec<[f64; 3]> =
        std::iter::repeat_with(|| [100.0 * next() - 50.0, 100.0 * next() - 50.0])
            .filter(|[x, y]| x * x + y * y <= 2500.0)
            .take(50_000)
            .map(|[x, y]| [x, y, 0.05 - 0.05 * (x * x + y * y) / 2500.0])
            .collect();
    let steps = std::cell::Cell::new(0);
    let count = || {
        steps.set(steps.get() + 1);
        false
    };
    let found = least_width(&dome, [0.0; 3], UP, Facing::Any, 1e-10, count).unwrap();
    assert!(found.width - found.at_least < 1e-10, "{found:?}");
    assert!(found.width < 0.05 && found.width > 0.0499, "{found:?}");
    assert!(steps.get() <= MOST_CHOSEN, "{} steps", steps.get());

    steps.set(0);
    let ball: Vec<[f64; 3]> = std::iter::repeat_with(|| [next() - 0.5, next() - 0.5, next() - 0.5])
        .filter_map(unit)
        .take(50_000)
        .collect();
    let found = least_width(&ball, [0.0; 3], UP, Facing::Any, 1e-10, count).unwrap();
    assert!(
        found.at_least > 1.5 && found.at_least <= found.width && found.width <= 2.0,
        "{found:?}"
    );
    assert!(steps.get() <= MOST_CHOSEN, "{} steps", steps.get());
}

#[test]
fn points_that_fix_no_planes_say_why() {
    let line = [[0.0; 3], [1.0, 1.0, 1.0], [3.0, 3.0, 3.0]];
    let flat = [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
    for (points, normal, facing, why) in [
        (&line[..], UP, Facing::Any, NoWidth::OnOneLine),
        (&line[..1], UP, Facing::Any, NoWidth::OnOneLine),
        (&[], UP, Facing::Held, NoWidth::NoPoints),
        (&[[0.0, f64::NAN, 0.0]], UP, Facing::Held, NoWidth::NoPoints),
        (
            &[[1e308; 3], [-1e308; 3]],
            UP,
            Facing::Any,
            NoWidth::NoPoints,
        ),
        (&flat, [0.0; 3], Facing::Any, NoWidth::NoDirection),
        (&flat, UP, Facing::About([0.0; 3]), NoWidth::NoDirection),
    ] {
        assert_eq!(solve(points, normal, facing), Err(why), "{points:?}");
    }
    // Planes along the axis they turn about have only one way to face.
    assert_eq!(solve(&flat, UP, Facing::About(UP)).unwrap().normal, UP);
    // One place needs no planes apart, however they face.
    let spot = [[0.0; 3]; 4];
    assert_eq!(solve(&spot, UP, Facing::Any), Err(NoWidth::OnOneLine));
    for facing in [Facing::Held, Facing::About([1.0, 0.0, 0.0])] {
        assert_eq!(solve(&spot, UP, facing).unwrap().width, 0.0);
    }
    for facing in [Facing::Any, Facing::About([1.0, 0.0, 0.0]), Facing::Held] {
        let stopped = least_width(&flat, [0.0; 3], UP, facing, 1e-10, || true);
        assert_eq!(stopped, Err(NoWidth::Stopped), "{facing:?}");
    }
}

#[test]
fn a_direction_is_turned_square_to_an_axis() {
    let turned = square_to([0.6, 0.0, 0.8], [0.0, 0.0, 5.0]).unwrap();
    assert!(length(sub(turned, [1.0, 0.0, 0.0])) < 1e-15);
    assert_eq!(square_to(UP, [0.0, 0.0, -2.0]), None);
    assert_eq!(square_to(UP, [0.0; 3]), None);
}
