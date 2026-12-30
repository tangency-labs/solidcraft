use super::*;

/// How many numbers a full set has.
const MANY: usize = 65;

fn v(x: f64, y: f64) -> Vec2 {
    Vec2::new(x, y)
}

fn close(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| (x - y).abs() <= 1e-9 * (1.0 + y.abs()))
}

/// Texts at least `pitch` apart, moved as little as can be: those with room stay, those that would
/// overlap move apart, centred on their ideal places, whatever their number.
#[test]
fn spread_moves_only_what_would_overlap() {
    let pitch = 4.5;
    let spread = |ideal: &[f64]| spread_along(ideal, pitch).unwrap();
    assert_eq!(spread(&[7.0]), [7.0]);
    assert_eq!(
        spread(&[0.0, 10.0, 30.0]),
        [0.0, 10.0, 30.0],
        "room for all"
    );
    assert_eq!(
        spread(&[0.0, 1.0]),
        [-1.75, 2.75],
        "a pair, about its middle"
    );
    assert_eq!(
        spread(&[5.0, 5.0, 5.0]),
        [0.5, 5.0, 9.5],
        "three at one place"
    );
    // A block that grows into a neighbour takes it in: 0, 1 and 4 pool round 5/3.
    let expected = [5.0 / 3.0 - pitch, 5.0 / 3.0, 5.0 / 3.0 + pitch, 20.0];
    assert!(close(&spread(&[0.0, 1.0, 4.0, 20.0]), &expected));
    let all = spread(&[3.0; MANY]);
    let n = MANY as f64;
    assert!(
        close(&[all.iter().sum::<f64>() / n], &[3.0])
            && all.windows(2).all(|w| close(&[w[1] - w[0]], &[pitch])),
        "{all:?}"
    );
}

/// Any places, in order, at any spacing, many at one place among them: as many places come back, at
/// least the pitch apart, finite, each run of touching texts centred on its members' ideal places.
#[test]
fn spread_fuzz_keeps_its_rules() {
    let mut state = 0x1305_2c0d_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for round in 0..4000 {
        let count = match round % 4 {
            0 => 0,
            1 => 1,
            2 => MANY,
            _ => (next() % 12) as usize,
        };
        let pitch = [0.1, 1.0, 4.5, 30.0][(next() % 4) as usize];
        let spacing = [0.0, 0.01, 1.0, 5.0, 50.0][(next() % 5) as usize];
        let mut ideal: Vec<f64> = (0..count)
            .map(|_| (next() % 1000) as f64 * spacing * 0.01 - 3.0)
            .collect();
        ideal.sort_by(f64::total_cmp);
        let got = spread_along(&ideal, pitch).unwrap();
        assert_eq!(got.len(), ideal.len());
        assert!(got.iter().all(|x| x.is_finite()), "{got:?}");
        assert!(
            got.windows(2).all(|w| w[1] - w[0] >= pitch - 1e-9),
            "{ideal:?} -> {got:?}"
        );
        // Runs of texts that touch, each centred on its members' ideal places.
        let mut from = 0;
        for i in 1..=got.len() {
            if i == got.len() || got[i] - got[i - 1] > pitch + 1e-9 {
                let (a, b) = (&ideal[from..i], &got[from..i]);
                let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
                assert!((mean(a) - mean(b)).abs() < 1e-6, "{a:?} -> {b:?}");
                from = i;
            }
        }
    }
}

#[test]
fn what_cannot_be_spaced_is_refused() {
    assert!(spread_along(&[1.0, 0.0], 1.0).is_err());
    assert!(spread_along(&[0.0, 1.0], 0.0).is_err());
    assert!(spread_along(&[0.0, f64::NAN], 1.0).is_err());
    assert!(spread_along(&[0.0, 1.0], f64::INFINITY).is_err());
    assert_eq!(spread_along(&[1e18, 1e18], 1.0), Err(SpreadError::TooLarge));
    assert_eq!(spread_along(&[], 1.0).unwrap(), Vec::<f64>::new());
}

/// For random ordered places, the result is the least-squares fit under the order: the places less
/// their spacing are constant on blocks, rise from block to block, each block sits at the mean of its
/// members' places less their spacing, and every prefix of (wanted - got) sums to 0 or more.
#[test]
fn random_places_get_the_least_squares_fit() {
    let mut seed = 0x0001_3052_u64;
    let mut next = || {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 11) as f64 / (1u64 << 53) as f64
    };
    for _ in 0..500 {
        let n = 1 + (next() * 40.0) as usize;
        let pitch = 0.5 + next() * 5.0;
        let mut ideal: Vec<f64> = (0..n).map(|_| next() * 60.0 - 30.0).collect();
        ideal.sort_by(f64::total_cmp);
        let got = spread_along(&ideal, pitch).unwrap();
        let less = |xs: &[f64]| {
            xs.iter()
                .enumerate()
                .map(|(i, x)| x - pitch * i as f64)
                .collect::<Vec<_>>()
        };
        let (want, have) = (less(&ideal), less(&got));
        for pair in got.windows(2) {
            assert!(
                pair[1] - pair[0] >= pitch - 1e-9,
                "{pair:?} closer than {pitch}"
            );
        }
        for pair in have.windows(2) {
            assert!(pair[1] >= pair[0] - 1e-9, "blocks fall: {pair:?}");
        }
        let mut start = 0;
        while start < n {
            let end = (start..n)
                .find(|&j| (have[j] - have[start]).abs() > 1e-9)
                .unwrap_or(n);
            let mean = want[start..end].iter().sum::<f64>() / (end - start) as f64;
            assert!(
                (have[start] - mean).abs() < 1e-9,
                "block {start}..{end} not at its mean"
            );
            start = end;
        }
        let mut sum = 0.0;
        for (w, h) in want.iter().zip(&have) {
            sum += w - h;
            assert!(sum >= -1e-9, "a prefix sums below 0");
        }
    }
}

/// Sizes as on a screen where one pixel is `px` long.
fn sizes(px: f64) -> Sizes {
    let row = RowSizes {
        gap: v(3.0 * px, 3.0 * px),
        jog: 8.0 * px,
        same: 0.05 * px,
        zero: v(6.0 * px, 7.0 * px),
    };
    Sizes {
        same_place: 1e-6,
        level: row,
        upright: row,
    }
}

/// A number as wide as `12.34 mm` on such a screen, from `from` to `to`.
fn number(from: Vec2, to: Vec2, upright: bool, px: f64) -> Number {
    Number {
        ends: [from, to],
        upright,
        placed: None,
        half: v(28.0 * px, 7.0 * px),
    }
}

/// A profile whose top edge rises in a curve to the right, its points ever closer in height, each
/// measured from the left edge and from the base.
fn curved_edge(points: usize, px: f64) -> (Vec<Number>, Vec<Aabb2>) {
    let top: Vec<Vec2> = (1..=points)
        .map(|i| {
            let t = i as f64 / points as f64;
            v(16.0 * t, 8.0 * (1.0 - (1.0 - t) * (1.0 - t) * (1.0 - t)))
        })
        .collect();
    let level = top.iter().map(|p| number(v(0.0, p.y), *p, false, px));
    let upright = top.iter().map(|p| number(v(p.x, 0.0), *p, true, px));
    (
        level.chain(upright).collect(),
        vec![[v(0.0, 0.0), v(16.0, 8.0)].into_iter().collect()],
    )
}

/// The box a number of half size `half` covers where it is drawn.
fn covers(drawn: &Drawn, half: Vec2) -> Aabb2 {
    let half = if drawn.reads == Vec2::Y {
        v(half.y, half.x)
    } else {
        half
    };
    [drawn.centre - half, drawn.centre + half]
        .into_iter()
        .collect()
}

fn overlap(a: &Aabb2, b: &Aabb2, by: f64) -> bool {
    a.min.x < b.max.x - by
        && b.min.x < a.max.x - by
        && a.min.y < b.max.y - by
        && b.min.y < a.max.y - by
}

/// What must hold of any layout: no two numbers touch, no line of a row crosses another of it or
/// runs through a number, and the row keeps the order of the points.
fn check(numbers: &[Number], drawing: &Drawing, sizes: &Sizes, what: &str) {
    let all: Vec<(&Drawn, Vec2)> = drawing
        .numbers
        .iter()
        .zip(numbers)
        .map(|(p, n)| (&p.drawn, n.half))
        .chain(drawing.zeros.iter().map(|z| (z, sizes.level.zero)))
        .collect();
    let slack = sizes.level.same;
    for (i, (a, half)) in all.iter().enumerate() {
        for (b, other) in all.iter().skip(i + 1) {
            assert!(
                !overlap(&covers(a, *half), &covers(b, *other), slack),
                "{what}: numbers touch\n{a:?}\n{b:?}"
            );
        }
        for (b, other) in all
            .iter()
            .enumerate()
            .filter(|(j, _)| *j != i)
            .map(|(_, b)| b)
        {
            let number = covers(b, *other).inflated(-slack);
            let through = a
                .line
                .windows(2)
                .any(|w| crate::label_place::segment_meets_box(w[0], w[1], number.min, number.max));
            assert!(
                !through,
                "{what}: a line runs through a number\n{a:?}\n{b:?}"
            );
        }
    }
    for upright in [false, true] {
        let mut row: Vec<(f64, f64, &[Vec2])> = drawing
            .numbers
            .iter()
            .zip(numbers)
            .filter(|(_, n)| n.upright == upright)
            .map(|(p, _)| {
                (
                    turned(p.point, upright).x,
                    turned(p.drawn.centre, upright).x,
                    p.drawn.line.as_slice(),
                )
            })
            .collect();
        row.sort_by(|a, b| a.0.total_cmp(&b.0));
        for pair in row.windows(2) {
            assert!(pair[0].1 < pair[1].1, "{what}: out of order");
            let cross = pair[0].2.windows(2).any(|a| {
                pair[1]
                    .2
                    .windows(2)
                    .any(|b| crate::label_place::segments_meet(a[0], a[1], b[0], b[1]))
            });
            assert!(!cross, "{what}: lines cross\n{pair:?}");
        }
    }
}

/// However many points, however close and at whatever zoom, the numbers stay apart, in order, their
/// lines uncrossed, with one zero for each direction.
#[test]
fn crowded_numbers_fan_out_at_every_zoom() {
    for points in [1, 2, 10, 25, 60] {
        for px in [0.002, 0.01, 0.04, 0.1, 0.4] {
            let (numbers, outline) = curved_edge(points, px);
            let drawing = lay_out(&numbers, &outline, &sizes(px));
            assert_eq!(drawing.zeros.len(), 2, "one zero across and one up");
            check(
                &numbers,
                &drawing,
                &sizes(px),
                &format!("{points} points, {px} a pixel"),
            );
        }
    }
}

/// A crowd spreads both ways from its points: its numbers' middle is over the points' middle.
#[test]
fn a_crowd_fans_out_round_its_points() {
    let points: Vec<Vec2> = (0..12)
        .map(|i| v(f64::from(i) * 0.01 + 50.0, 5.0))
        .collect();
    let numbers: Vec<Number> = points
        .iter()
        .map(|p| number(v(0.0, 5.0), *p, false, 0.1))
        .collect();
    let drawing = lay_out(&numbers, &[], &sizes(0.1));
    let middle = |xs: Vec<f64>| xs.iter().sum::<f64>() / xs.len() as f64;
    let (want, got) = (
        middle(points.iter().map(|p| p.x).collect()),
        middle(drawing.numbers.iter().map(|n| n.drawn.centre.x).collect()),
    );
    assert!((want - got).abs() < 1e-9, "{want} {got}");
    assert_eq!(
        drawing.zeros[0].line.len(),
        2,
        "the zero, far from the crowd, keeps a straight line"
    );
}

/// Nothing jumps while zooming: a hundredth more or less of a zoom moves no number by more than a
/// few pixels.
#[test]
fn zooming_moves_numbers_smoothly() {
    let (mut px, step) = (0.5_f64, 1.01);
    let at = |px: f64| {
        let (numbers, outline) = curved_edge(25, px);
        lay_out(&numbers, &outline, &sizes(px))
            .numbers
            .into_iter()
            .map(|n| n.drawn.centre)
            .collect::<Vec<_>>()
    };
    let mut before = at(px);
    while px > 0.005 {
        px /= step;
        let after = at(px);
        for (a, b) in before.iter().zip(&after) {
            // On screen: a place away from the middle also moves by the zoom itself.
            let (a, b) = (*a - v(8.0, 4.0), *b - v(8.0, 4.0));
            let moved = (a * (1.0 / (px * step))).dist(b * (1.0 / px));
            assert!(moved < 0.01 * b.len() / px + 6.0, "{moved} px at {px}");
        }
        before = after;
    }
}

/// Numbers with room keep straight lines.
#[test]
fn numbers_with_room_keep_straight_lines() {
    let numbers: Vec<Number> = [10.0, 30.0, 55.0]
        .map(|x| number(v(0.0, 0.0), v(x, 4.0), false, 0.1))
        .to_vec();
    let drawing = lay_out(&numbers, &[], &sizes(0.1));
    assert!(
        drawing
            .numbers
            .iter()
            .chain([])
            .all(|n| n.drawn.line.len() == 2 && n.drawn.line[0].x == n.drawn.line[1].x),
        "{drawing:?}"
    );
}

/// A number put somewhere by hand stays there, its line bends to it, and the others make room.
#[test]
fn a_number_put_by_hand_stays_and_the_others_make_room() {
    let px = 0.05;
    let (mut numbers, outline) = curved_edge(12, px);
    let free = lay_out(&numbers, &outline, &sizes(px));
    // Over the place its neighbour has, and farther out.
    let at = free.numbers[6].drawn.centre + v(0.0, 2.0);
    numbers[5].placed = Some(at);
    let drawing = lay_out(&numbers, &outline, &sizes(px));
    assert!(
        drawing.numbers[5].drawn.centre.dist(at) < 1e-3,
        "{:?} is not {at:?}",
        drawing.numbers[5].drawn.centre
    );
    check(&numbers, &drawing, &sizes(px), "one put by hand");
    // Straight over its point, it has a straight line.
    numbers[5].placed = Some(v(free.numbers[5].point.x, at.y));
    let line = &lay_out(&numbers, &outline, &sizes(px)).numbers[5]
        .drawn
        .line;
    assert!(line.iter().all(|p| p.x == line[0].x), "{line:?}");
}

/// A drag that ends near straight over the point ends there, and moves out as far as it was going.
#[test]
fn a_drag_near_straight_snaps_straight() {
    let numbers = [
        number(v(0.0, 0.0), v(10.0, 4.0), false, 0.1),
        number(v(0.0, 0.0), v(10.1, 4.0), false, 0.1),
    ];
    let placed = &lay_out(&numbers, &[], &sizes(0.1)).numbers[0];
    let off = placed.drawn.centre.x - 10.0;
    assert!(off < -0.1, "crowded off its point");
    let near = placed.straight(0.6).snapped(v(0.5 - off, 3.0));
    assert!((near.x + off).abs() < 1e-12 && near.y == 3.0, "{near:?}");
    let far = v(0.7 - off, 3.0);
    assert_eq!(placed.straight(0.6).snapped(far), far);
}

/// Numbers put by hand on the other side stand there, and a zero whose numbers all went follows.
#[test]
fn a_zero_follows_numbers_that_all_moved_across() {
    let px = 0.05;
    let mut numbers: Vec<Number> = [10.0, 30.0]
        .map(|x| number(v(0.0, 0.0), v(x, 4.0), false, px))
        .to_vec();
    let free = lay_out(&numbers, &[], &sizes(px));
    let below = free.zeros[0].centre.y < 0.0;
    for n in &mut numbers {
        n.placed = Some(v(n.ends[1].x, if below { 16.0 } else { -8.0 }));
    }
    let drawing = lay_out(&numbers, &[], &sizes(px));
    assert_eq!(drawing.zeros.len(), 1);
    assert_eq!(
        drawing.zeros[0].centre.y > 0.0,
        below,
        "{:?}",
        drawing.zeros
    );
}

/// Dimensions from another place in the same direction get a zero of their own, on the other side,
/// whichever end each of them names first.
#[test]
fn each_start_has_its_own_zero() {
    let from_left = [5.0, 9.0, 14.0].map(|x| number(v(0.0, 0.0), v(x, 3.0), false, 0.05));
    let from_right = [
        number(v(20.0, 0.0), v(12.0, 3.0), false, 0.05),
        number(v(8.0, 3.0), v(20.0, 0.0), false, 0.05),
    ];
    let numbers = [from_left.as_slice(), &from_right].concat();
    let drawing = lay_out(&numbers, &[], &sizes(0.05));
    let zeros: Vec<f64> = drawing.zeros.iter().map(|z| z.centre.x).collect();
    assert!(
        zeros.len() == 2 && zeros.contains(&0.0) && zeros.contains(&20.0),
        "{zeros:?}"
    );
    assert_eq!(
        drawing.numbers[4].point,
        v(8.0, 3.0),
        "measured from the end the two share"
    );
    let up = |i: usize| drawing.numbers[i].drawn.centre.y > 3.0;
    assert!(up(0) == up(1) && up(1) == up(2) && up(3) == up(4) && up(0) != up(3));
    check(&numbers, &drawing, &sizes(0.05), "two starts");
}

/// Which place is the zero, and so which end each number measures to, is the points' to say: two
/// starts a hair apart stay two however far out the view is.
#[test]
fn zooming_never_changes_what_a_number_measures_to() {
    let ends = |px: f64| {
        let numbers = [
            number(v(0.0, 0.0), v(10.0, 4.0), false, px),
            number(v(0.01, 0.0), v(10.0, 4.0), false, px),
        ];
        let drawing = lay_out(&numbers, &[], &sizes(px));
        let zeros: Vec<f64> = drawing.zeros.iter().map(|z| z.line[0].x).collect();
        (
            drawing.numbers.iter().map(|n| n.point).collect::<Vec<_>>(),
            zeros,
        )
    };
    let near = ends(0.001);
    for px in [0.01, 0.1, 1.0, 10.0] {
        assert_eq!(ends(px), near, "{px} a pixel");
    }
}

/// A row in its automatic place keeps clear of a number of the other direction put by hand,
/// wherever that is.
#[test]
fn a_row_steps_clear_of_a_number_put_by_hand_across_it() {
    let half = v(2.8, 0.7);
    let s = sizes(0.1);
    let of = |to: Vec2, upright: bool, placed: Option<Vec2>| Number {
        ends: [Vec2::ZERO, to],
        upright,
        placed,
        half,
    };
    let across = [
        of(v(15.0, -14.0), false, Some(v(-12.0, -1.0))),
        of(v(-9.0, 2.0), true, None),
    ];
    let flip = |p: Vec2| v(p.y, p.x);
    let up = across.map(|n| Number {
        ends: n.ends.map(flip),
        upright: !n.upright,
        placed: n.placed.map(flip),
        half,
    });
    for (numbers, what) in [(across, "level put by hand"), (up, "upright put by hand")] {
        let drawing = lay_out(&numbers, &[], &s);
        let [a, b] = [0, 1].map(|i| covers(&drawing.numbers[i].drawn, half));
        assert!(!overlap(&a, &b, 0.0), "{what}: {a:?} {b:?}");
    }
}

/// Face-on, a pixel is as long for every number. Tilted, even until a direction is edge-on or off
/// the screen, it is never shorter and at most four times that, so no line runs across the window.
#[test]
fn a_pixel_stays_a_few_times_its_length_however_the_view_tilts() {
    let px = 0.1;
    let seen = |y: Option<Vec2>| {
        let to = |p: Vec2| Some(v(p.x / px, 0.0) + if p.y == 0.0 { Vec2::ZERO } else { y? * p.y });
        RowScale::seen(Vec2::ZERO, px, to).unwrap()
    };
    let up = 1.0 / px;
    for scale in seen(Some(v(0.0, up))) {
        assert!(close(
            &[scale.along, scale.across, scale.lean],
            &[px, px, 0.0]
        ));
    }
    let half = v(28.0, 7.0);
    for y in [
        Some(v(0.0, 0.5 * up)),
        Some(v(0.7 * up, 0.7 * up)),
        Some(v(up, 1e-9)),
        Some(v(0.0, 1e-9)),
        Some(Vec2::ZERO),
        None,
    ] {
        for scale in seen(y) {
            for length in [scale.along, scale.across] {
                assert!(
                    (px..=4.0 * px + 1e-12).contains(&length),
                    "{y:?}: {scale:?}"
                );
            }
            let longest = 4.0 * px * (half.x + 4.0 * half.y);
            assert!(
                (half.x * px..=longest).contains(&scale.half(half).x),
                "{y:?}: {scale:?}"
            );
        }
    }
    assert_eq!(RowScale::seen(Vec2::ZERO, px, |_| None), None);
}

/// Whatever the numbers and sizes, a layout comes back, as long as what was asked.
#[test]
fn hostile_numbers_never_panic() {
    let bad = [f64::NAN, f64::INFINITY, -1e300, 1e300, 0.0, 1.0];
    for a in bad {
        for b in bad {
            let n = Number {
                ends: [v(a, b), v(b, 0.0)],
                upright: a > b,
                placed: Some(v(b, a)),
                half: v(a, b),
            };
            let row = RowSizes {
                gap: v(a, b),
                jog: b,
                same: a,
                zero: v(b, b),
            };
            let s = Sizes {
                same_place: a,
                level: row,
                upright: row,
            };
            assert_eq!(lay_out(&[n, n], &[Aabb2::EMPTY], &s).numbers.len(), 2);
        }
    }
    assert_eq!(lay_out(&[], &[], &sizes(1.0)), Drawing::default());
}
