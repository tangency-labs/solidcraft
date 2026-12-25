//! Expected points on the surface, shifts and refusals are worked out by hand in each test;
//! what is measured and not derived says so.
use super::loft_tests::{circle, limit_points, loft, near, paths, square, v};
use super::*;

/// The loft through `sections` along `rails`, each rail one polyline.
fn along(
    sections: &[Vec<Vec<Vec3>>],
    rails: &[Vec<Vec3>],
    loft: &Loft,
) -> Result<ProfileCage, LoftRefused> {
    let rails: Vec<Vec<Vec<Vec3>>> = rails.iter().map(|rail| vec![rail.clone()]).collect();
    lofted_along(&paths(sections), &paths(&rails), loft)
}

/// Two circles of radius 10 about the Z axis at heights 0 and 30, each drawn from (10, 0).
fn tube() -> [Vec<Vec<Vec3>>; 2] {
    [circle(10.0, 0.0, 0.0), circle(10.0, 30.0, 0.0)]
}

/// The point at the distance `reach` from the Z axis at height `z`, `turn` degrees round from
/// +X.
fn spoke(reach: f64, turn: f64, z: f64) -> Vec3 {
    let (sin, cos) = det::sin_cos(turn.to_radians());
    v(reach * cos, reach * sin, z)
}

/// A straight rail up the tube at `turn` degrees, and one that leaves the first circle, lies
/// `bulge` further out at height 15 and comes back onto the second: two straight lines.
fn straight(turn: f64) -> Vec<Vec3> {
    vec![spoke(10.0, turn, 0.0), spoke(10.0, turn, 30.0)]
}
fn tent(turn: f64, bulge: f64) -> Vec<Vec3> {
    vec![
        spoke(10.0, turn, 0.0),
        spoke(10.0 + bulge, turn, 15.0),
        spoke(10.0, turn, 30.0),
    ]
}

/// How far from the Z axis the arc lies at height `z` that passes 10 from it at heights 0 and
/// 30 and 12 from it at height 15: its chord is 30 and its rise 2, so its radius is
/// (15 x 15 + 2 x 2) / (2 x 2) = 57.25 and its centre lies 12 - 57.25 = -45.25 from the axis.
fn bow(z: f64) -> f64 {
    -45.25 + (57.25_f64 * 57.25 - (z - 15.0) * (z - 15.0)).sqrt()
}

/// That arc at `turn` degrees as 240 chords between points at equal heights, so that every
/// eighth of the way up is one of its points.
fn arc(turn: f64) -> Vec<Vec3> {
    let point = |step: u32| {
        let z = 30.0 * f64::from(step) / 240.0;
        spoke(bow(z), turn, z)
    };
    (0..=240).map(point).collect()
}

/// The point of the surface of `cage`, an open tube without corners, `ring` rings from its
/// first and `place` segments round from its first column: the uniform cubic B-spline over
/// its controls both ways, as a subdivision surface is over a regular grid. Beyond an end ring
/// lies the mirror image of the ring before it.
fn surface(cage: &ProfileCage, ring: f64, place: f64) -> Vec3 {
    let around = cage.around as isize;
    let rings = cage.points.len() as isize / around;
    let weights = |u: f64| {
        let w = 1.0 - u;
        [
            w * w * w / 6.0,
            (3.0 * u * u * u - 6.0 * u * u + 4.0) / 6.0,
            (-3.0 * u * u * u + 3.0 * u * u + 3.0 * u + 1.0) / 6.0,
            u * u * u / 6.0,
        ]
    };
    let control = |ring: isize, column: isize| {
        let at = |ring: isize| cage.points[(ring * around + column.rem_euclid(around)) as usize];
        if ring < 0 {
            at(0) * 2.0 - at(1)
        } else if ring >= rings {
            at(rings - 1) * 2.0 - at(rings - 2)
        } else {
            at(ring)
        }
    };
    let (first, column) = (ring.floor(), place.floor());
    let mut point = Vec3::ZERO;
    for (a, up) in weights(ring - first).into_iter().enumerate() {
        for (b, round) in weights(place - column).into_iter().enumerate() {
            let control = control(
                first as isize - 1 + a as isize,
                column as isize - 1 + b as isize,
            );
            point += control * (up * round);
        }
    }
    point
}

#[test]
fn without_rails_a_loft_is_the_loft_and_a_straight_rail_on_it_moves_nothing() {
    let sections = tube();
    let plain = lofted(&paths(&sections), &loft(16, 2, false)).unwrap();
    assert_eq!(along(&sections, &[], &loft(16, 2, false)).unwrap(), plain);
    // The tube's own line at +X: the rail passes each ring where the ring already is.
    let railed = along(&sections, &[straight(0.0)], &loft(16, 2, false)).unwrap();
    assert_eq!(railed.faces, plain.faces);
    for (a, b) in railed.points.iter().zip(&plain.points) {
        assert!(near(*a, *b), "{a:?} {b:?}");
    }
}

#[test]
fn a_bulged_rail_carries_the_ring_onto_itself_and_leaves_the_far_side() {
    // Sixteen stations, the first at (10, 0), and two segments along: the ring between the
    // sections lies at height 15. Without a rail the surface passes (10, 0, 15) there, 2 from
    // the rail's point (12, 0, 15).
    let sections = tube();
    let plain = lofted(&paths(&sections), &loft(16, 2, false)).unwrap();
    let before = limit_points(&plain);
    assert!(near(before[16], v(10.0, 0.0, 15.0)), "{:?}", before[16]);
    let cage = along(&sections, &[tent(0.0, 2.0)], &loft(16, 2, false)).unwrap();
    let on = limit_points(&cage);
    // With it the surface passes through the rail's point.
    assert!(near(on[16], v(12.0, 0.0, 15.0)), "{:?}", on[16]);
    // One rail's pull eases out to nothing half-way round, eight stations off: a station
    // `far` stations from the rail takes 1 - (3 t^2 - 2 t^3) of the shift, t = far / 8:
    // 0.95703125 at one, 0.84375 at two, 0.68359375 at three, a half at four, none at eight.
    let pulls = [
        (1, 0.957_031_25),
        (2, 0.843_75),
        (3, 0.683_593_75),
        (4, 0.5),
        (8, 0.0),
        (12, 0.5),
        (14, 0.843_75),
        (15, 0.957_031_25),
    ];
    for (station, pull) in pulls {
        let want = spoke(10.0, 22.5 * f64::from(station), 15.0) + v(2.0 * pull, 0.0, 0.0);
        let got = on[16 + station as usize];
        assert!(near(got, want), "station {station}: {got:?} {want:?}");
    }
    // The rings on the sections stay as they are.
    for index in (0..16).chain(32..48) {
        assert_eq!(cage.points[index], plain.points[index], "{index}");
    }
    // A rail drawn from the last section to the first, and one that runs on beyond both, give
    // the same cage.
    let mut back = tent(0.0, 2.0);
    back.reverse();
    let mut beyond = tent(0.0, 2.0);
    beyond.insert(0, v(10.0, 0.0, -5.0));
    beyond.push(v(10.0, 0.0, 40.0));
    for rail in [back, beyond] {
        let other = along(&sections, &[rail], &loft(16, 2, false)).unwrap();
        for (a, b) in other.points.iter().zip(&cage.points) {
            assert!(near(*a, *b), "{a:?} {b:?}");
        }
    }
    // A rail within 0.01 of a section's outline touches it: 0.005 outside the tube all the
    // way up, the ring between the sections comes out onto it, and the sections stay.
    let outside = vec![v(10.005, 0.0, 0.0), v(10.005, 0.0, 30.0)];
    let on = limit_points(&along(&sections, &[outside], &loft(16, 2, false)).unwrap());
    assert!(near(on[16], v(10.005, 0.0, 15.0)), "{:?}", on[16]);
    assert!(near(on[0], v(10.0, 0.0, 0.0)), "{:?}", on[0]);
}

#[test]
fn rails_share_a_ring_between_them_and_a_straight_rail_holds_its_place() {
    let sections = tube();
    // Two rails that lie opposite: +X bulges by 2 and -X by 1. Each one's pull eases out to
    // nothing at the other, eight stations off. Station 4 at (0, 10) takes a half of each:
    // (1, 0) + (-0.5, 0); station 2 takes 0.84375 of the one and 0.15625 of the other:
    // 1.6875 - 0.15625 = 1.53125.
    let rails = [tent(0.0, 2.0), tent(180.0, 1.0)];
    let on = limit_points(&along(&sections, &rails, &loft(16, 2, false)).unwrap());
    assert!(near(on[16], v(12.0, 0.0, 15.0)), "{:?}", on[16]);
    assert!(near(on[24], v(-11.0, 0.0, 15.0)), "{:?}", on[24]);
    assert!(near(on[20], v(0.5, 10.0, 15.0)), "{:?}", on[20]);
    let want = spoke(10.0, 45.0, 15.0) + v(1.531_25, 0.0, 0.0);
    assert!(near(on[18], want), "{:?} {want:?}", on[18]);
}

/// The point of the ellipse about the Z axis at height 15 with the half axes `along_x` and
/// `along_y` that a circle's point at `turn` degrees is stretched onto.
fn stretched(along_x: f64, along_y: f64, turn: f64) -> Vec3 {
    let (sin, cos) = det::sin_cos(turn.to_radians());
    v(along_x * cos, along_y * sin, 15.0)
}

#[test]
fn rails_a_quarter_apart_carry_the_ring_between_them_as_one_figure() {
    let sections = tube();
    let ring = |rails: &[Vec<Vec3>]| {
        let on = limit_points(&along(&sections, rails, &loft(16, 2, false)).unwrap());
        on[16..32].to_vec()
    };
    // Four rails a quarter apart that each bulge by 2: every quarter of the ring is stretched
    // from the middle by 12 / 10, and the circle of radius 10 is one of radius 12. Easing each
    // rail's move out to the next rail would leave the stations half-way at 11.41.
    let rails = [0.0, 90.0, 180.0, 270.0].map(|turn| tent(turn, 2.0));
    for (station, got) in ring(&rails).into_iter().enumerate() {
        let want = spoke(12.0, 22.5 * station as f64, 15.0);
        assert!(near(got, want), "station {station}: {got:?} {want:?}");
    }
    // Of four rails a quarter apart only the one at +X bulges, by 2: the two quarters beside
    // it are stretched along X alone, onto the half of the ellipse 12 by 10 on that side. The
    // other half of the ring stays on the tube.
    let rails = [
        tent(0.0, 2.0),
        straight(90.0),
        straight(180.0),
        straight(270.0),
    ];
    for (station, got) in ring(&rails).into_iter().enumerate() {
        let left = (4..=12).contains(&station);
        let across = if left { 10.0 } else { 12.0 };
        let want = stretched(across, 10.0, 22.5 * station as f64);
        assert!(near(got, want), "station {station}: {got:?} {want:?}");
    }
    // Two rails a quarter apart, at +X by 2 and at +Y by 5: the quarter between them is the
    // quarter of the ellipse 12 by 15, whose point at 45 degrees is
    // (12 cos 45, 15 sin 45) = (8.485281, 10.606602). The way round the back from the one to
    // the other is three quarters: there each rail's move eases out half-way round, eight
    // stations from it. Station 8 at (-10, 0) takes a half of the move at +Y, four stations
    // off, and none of the one at +X; station 12 at (0, -10) a half of the one at +X; station
    // 6, two from +Y and ten from +X, 0.84375 of (0, 5); station 10, six from each,
    // 0.15625 of both.
    let on = ring(&[tent(0.0, 2.0), tent(90.0, 5.0)]);
    for (station, got) in on.iter().enumerate().take(5) {
        let want = stretched(12.0, 15.0, 22.5 * station as f64);
        assert!(near(*got, want), "station {station}: {got:?} {want:?}");
    }
    let half_way = v(8.485_281_37, 10.606_601_72, 15.0);
    assert!(on[2].dist(half_way) < 1e-7, "{:?}", on[2]);
    let eased = [
        (6, v(0.0, 4.218_75, 0.0)),
        (8, v(0.0, 2.5, 0.0)),
        (10, v(0.3125, 0.781_25, 0.0)),
        (12, v(1.0, 0.0, 0.0)),
    ];
    for (station, shift) in eased {
        let want = spoke(10.0, 22.5 * station as f64, 15.0) + shift;
        let got = on[station];
        assert!(near(got, want), "station {station}: {got:?} {want:?}");
    }
    // Three rails, at +X, +Y and -X: the two quarters between them are carried, and from -X
    // round to +X, half the ring, each move eases out at the other rail. Station 12 takes a
    // half of (2, 0) and a half of (-2, 0), and stays; station 14 takes 0.84375 of the one and
    // 0.15625 of the other, 1.375 along X.
    let on = ring(&[tent(0.0, 2.0), tent(90.0, 5.0), tent(180.0, 2.0)]);
    for (station, got) in on.iter().enumerate().take(9) {
        let want = stretched(12.0, 15.0, 22.5 * station as f64);
        assert!(near(*got, want), "station {station}: {got:?} {want:?}");
    }
    assert!(near(on[12], v(0.0, -10.0, 15.0)), "{:?}", on[12]);
    let want = spoke(10.0, 315.0, 15.0) + v(1.375, 0.0, 0.0);
    assert!(near(on[14], want), "{:?} {want:?}", on[14]);
}

#[test]
fn neighbouring_rails_carry_the_ring_between_them_up_to_a_third_of_a_turn_apart() {
    let sections = tube();
    let ring = |rails: &[Vec<Vec3>]| {
        let on = limit_points(&along(&sections, rails, &loft(16, 2, false)).unwrap());
        on[16..32].to_vec()
    };
    // Two rails 112.5 degrees apart, five stations, that each bulge by 2: the ring between
    // them is stretched from the middle by 12 / 10, onto the circle of radius 12.
    let on = ring(&[tent(0.0, 2.0), tent(112.5, 2.0)]);
    for (station, got) in on.iter().enumerate().take(6) {
        let want = spoke(12.0, 22.5 * station as f64, 15.0);
        assert!(near(*got, want), "station {station}: {got:?} {want:?}");
    }
    // 135 degrees apart, six stations, is more than a third of a turn: carried as one figure,
    // the station half-way would take 1.31 of each rail's move. Each move eases out at the
    // other rail instead, and station 3 takes a half of each:
    // (1, 0) + (cos 135, sin 135) = (1 - root 1/2, root 1/2) = (0.292893, 0.707107).
    let on = ring(&[tent(0.0, 2.0), tent(135.0, 2.0)]);
    let root = std::f64::consts::FRAC_1_SQRT_2;
    let want = spoke(10.0, 67.5, 15.0) + v(1.0 - root, root, 0.0);
    assert!(near(on[3], want), "{:?} {want:?}", on[3]);
    assert!(near(on[0], spoke(12.0, 0.0, 15.0)), "{:?}", on[0]);
    assert!(near(on[6], spoke(12.0, 135.0, 15.0)), "{:?}", on[6]);
}

#[test]
fn rails_between_the_stations_carry_a_circle_into_a_circle_through_them() {
    // Four rails a quarter apart, each half-way between two stations and bulging by 2. The
    // ring's curve passes a little inside the circle between two stations, alike at each
    // rail: the moves of the four are one stretch from the middle, so the stations stay on a
    // circle, of more than 12, and the surface passes through every rail.
    let sections = tube();
    let rails: Vec<Vec<Vec3>> = (0..4)
        .map(|rail| tent(11.25 + 90.0 * f64::from(rail), 2.0))
        .collect();
    let cage = along(&sections, &rails, &loft(16, 2, false)).unwrap();
    for rail in 0..4 {
        let want = spoke(12.0, 11.25 + 90.0 * f64::from(rail), 15.0);
        let got = surface(&cage, 1.0, 0.5 + 4.0 * f64::from(rail));
        assert!(near(got, want), "rail {rail}: {got:?} {want:?}");
    }
    let on = limit_points(&cage);
    let reach = det::hypot(on[16].x, on[16].y);
    assert!(reach > 12.0 && reach < 12.01, "{reach}");
    for station in 0..16 {
        let want = spoke(reach, 22.5 * station as f64, 15.0);
        let got = on[16 + station];
        assert!(near(got, want), "station {station}: {got:?} {want:?}");
    }
}

/// Rails at the middles of the four sides of a square of 20 about the Z axis, from the side at
/// y = -10 round by the one at x = 10: each lies its share of `out` outside its side at height
/// 15.
fn on_the_sides(out: [f64; 4]) -> Vec<Vec<Vec3>> {
    beside_the_middles(20.0, [0.0; 4], out)
}

#[test]
fn four_rails_on_the_sides_of_a_square_are_followed_by_its_four_corners() {
    // Squares of 20 at heights 0 and 30 with four segments around: the stations are the
    // corners, from (-10, -10), and the ring between the sections runs straight from corner to
    // corner. Each of four rails at the middles of the sides lies square off its side and
    // asks for the side to come out to it.
    let sections = [square(20.0, 0.0), square(20.0, 30.0)];
    let plain = lofted(&paths(&sections), &loft(4, 2, false)).unwrap();
    // Each rail 2 outside its side: the square of 24, whose sides have their middles there.
    let cage = along(&sections, &on_the_sides([2.0; 4]), &loft(4, 2, false)).unwrap();
    assert_eq!((&cage.faces, &cage.creases), (&plain.faces, &plain.creases));
    let on = limit_points(&cage);
    let corners = [(-12.0, -12.0), (12.0, -12.0), (12.0, 12.0), (-12.0, 12.0)];
    for (station, (x, y)) in corners.into_iter().enumerate() {
        let got = on[4 + station];
        assert!(near(got, v(x, y, 15.0)), "station {station}: {got:?}");
    }
    let middle = (on[4] + on[5]) * 0.5;
    assert!(near(middle, v(0.0, -12.0, 15.0)), "{middle:?}");
    // Four straight rails ask for the ring as it is.
    let still = along(&sections, &on_the_sides([0.0; 4]), &loft(4, 2, false)).unwrap();
    for (a, b) in still.points.iter().zip(&plain.points) {
        assert!(near(*a, *b), "{a:?} {b:?}");
    }
    // The fourth rail 2.09 outside: the side at x = -10 comes out to x = -12.09 and the
    // others to 12, the rectangle from (-12.09, -12) to (12, 12). The sides at y = -12 and
    // y = 12 then have their middles at x = -0.045, and pass their rails at (0, -12) and
    // (0, 12) all the same.
    let uneven = on_the_sides([2.0, 2.0, 2.0, 2.09]);
    let on = limit_points(&along(&sections, &uneven, &loft(4, 2, false)).unwrap());
    let corners = [(-12.09, -12.0), (12.0, -12.0), (12.0, 12.0), (-12.09, 12.0)];
    for (station, (x, y)) in corners.into_iter().enumerate() {
        let got = on[4 + station];
        assert!(near(got, v(x, y, 15.0)), "station {station}: {got:?}");
    }
    // Two segments to a side have a station for each rail and one for each corner: every
    // rail is passed at its station, the fourth at (-12.09, 0), and the corners go with the
    // rails beside them, to the same rectangle.
    let on = limit_points(&along(&sections, &uneven, &loft(8, 2, false)).unwrap());
    let ring = [
        (-12.09, -12.0),
        (0.0, -12.0),
        (12.0, -12.0),
        (12.0, 0.0),
        (12.0, 12.0),
        (0.0, 12.0),
        (-12.09, 12.0),
        (-12.09, 0.0),
    ];
    for (station, (x, y)) in ring.into_iter().enumerate() {
        let got = on[8 + station];
        assert!(near(got, v(x, y, 15.0)), "station {station}: {got:?}");
    }
}

/// Rails beside the middles of the four sides of a square of `size` about the Z axis, from the
/// side at y = -`size` / 2 round by the one at x = `size` / 2. Each leaves its side at height 0
/// its share of `off` along the side from the side's middle, the way the square runs round,
/// lies its share of `out` outside the side at height 15 and is back on it at height 30: two
/// straight lines.
fn beside_the_middles(size: f64, off: [f64; 4], out: [f64; 4]) -> Vec<Vec<Vec3>> {
    let half = 0.5 * size;
    // The middle of each side, and the way the square runs along it.
    let sides = [
        [0.0, -half, 1.0, 0.0],
        [half, 0.0, 0.0, 1.0],
        [0.0, half, -1.0, 0.0],
        [-half, 0.0, 0.0, -1.0],
    ];
    let mut rails = Vec::new();
    for (([x, y, run_x, run_y], off), out) in sides.into_iter().zip(off).zip(out) {
        let (x, y) = (x + run_x * off, y + run_y * off);
        // Outside lies to the right of the way the square runs.
        let far = v(x + run_y * out, y - run_x * out, 15.0);
        rails.push(vec![v(x, y, 0.0), far, v(x, y, 30.0)]);
    }
    rails
}

/// The corners of the ring at height 15 of the loft through two squares of `size` at heights
/// 0 and 30 along `rails`, four segments around, and how far the straight sides of that ring
/// pass from the rails' points at that height at the most: rail 0 against the side from the
/// first corner to the second, and so on round.
fn half_way(size: f64, rails: &[Vec<Vec3>]) -> Result<([Vec3; 4], f64), LoftRefused> {
    let sections = [square(size, 0.0), square(size, 30.0)];
    let on = limit_points(&along(&sections, rails, &loft(4, 2, false))?);
    let corners = [on[4], on[5], on[6], on[7]];
    let mut missed: f64 = 0.0;
    for (side, rail) in rails.iter().enumerate() {
        let (from, to) = (corners[side], corners[(side + 1) % 4]);
        let way = to - from;
        missed = missed.max(way.cross(rail[1] - from).len() / way.len());
    }
    Ok((corners, missed))
}

/// The corners at height 15 of the rectangle whose sides lie `out` outside those of the square
/// of `size` about the Z axis, from the side at y = -`size` / 2 round by the one at
/// x = `size` / 2: from the corner at (-, -) round.
fn grown(size: f64, out: [f64; 4]) -> [Vec3; 4] {
    let half = 0.5 * size;
    let [below, right, above, left] = out;
    let (low_x, high_x) = (-half - left, half + right);
    let (low_y, high_y) = (-half - below, half + above);
    [
        v(low_x, low_y, 15.0),
        v(high_x, low_y, 15.0),
        v(high_x, high_y, 15.0),
        v(low_x, high_y, 15.0),
    ]
}

#[test]
fn rails_beside_the_middles_of_the_sides_ask_for_the_sides_and_move_no_corner_by_leaps() {
    // Squares of 20 at heights 0 and 30, four segments around: the ring at height 15 runs
    // straight from corner to corner, and a rail on each side leaves it no station to spare.
    // The rails lie 2, 2, 2 and 2.02 outside their sides, and each `off` along its side from
    // the side's middle, all the same way round, so that they stay a segment apart. A side
    // of the ring passes a rail where the rail's point lies on it, whichever point of the
    // side that is: the rectangle whose sides lie that far outside the square's has a side
    // through each of the four points whatever `off` is.
    let out = [2.0, 2.0, 2.0, 2.02];
    let ring = |off: f64| half_way(20.0, &beside_the_middles(20.0, [off; 4], out)).unwrap();
    // On the middles the ring is that rectangle: each side goes straight out to its rail.
    let (mut last, missed) = ring(0.0);
    assert!(missed < 1e-7, "{missed}");
    for (corner, want) in last.iter().zip(grown(20.0, out)) {
        assert!(near(*corner, want), "{corner:?} {want:?}");
    }
    // Beside the middles, the corners move by no more than the rails lie off, and from one
    // `off` to the next, 0.002 further, by no more than that. Measured and not derived, they
    // move by 0.28 of `off`. The points of the sides at the rails' places cannot go to the
    // rails' points instead: of four such points of a ring of four corners any three all but
    // give the fourth, and corners that put all four there lie far off the rectangle's.
    for step in 1..=25 {
        let off = 0.002 * f64::from(step);
        let (corners, missed) = ring(off);
        assert!(missed < 1e-7, "off {off}: a side passes a rail at {missed}");
        for ((corner, before), want) in corners.iter().zip(last).zip(grown(20.0, out)) {
            assert!(corner.dist(want) <= off, "off {off}: {corner:?} {want:?}");
            assert!(corner.dist(before) <= 0.002, "off {off}: {before:?}");
        }
        last = corners;
    }
    // 0.0140 and 0.0142 beside the middles are 0.0002 apart, and the rings no further.
    let ((below, _), (above, _)) = (ring(0.0140), ring(0.0142));
    for (a, b) in below.iter().zip(above) {
        assert!(a.dist(b) <= 0.0002, "{a:?} {b:?}");
    }
    // Seen in a mirror at x = 0 the rails lie the other way beside the middles, and the
    // sides at x = 10 and x = -10 change places: the ring is the mirror image.
    let (right, _) = ring(0.03);
    let mirrored = beside_the_middles(20.0, [-0.03; 4], [2.0, 2.02, 2.0, 2.0]);
    let (left, _) = half_way(20.0, &mirrored).unwrap();
    for (station, other) in [(0, 1), (1, 0), (2, 3), (3, 2)] {
        let want = v(-left[other].x, left[other].y, 15.0);
        let got = right[station];
        assert!(got.dist(want) < 1e-8, "{station}: {got:?} {want:?}");
    }
    // One rail alone beside the middle lies less than a segment from the next, and that is
    // refused before any ring is moved.
    let alone = beside_the_middles(20.0, [0.002, 0.0, 0.0, 0.0], out);
    let close = LoftRefused::RailsClose(0, 1);
    assert_eq!(half_way(20.0, &alone).unwrap_err(), close);
}

#[test]
fn rails_that_bulge_unevenly_on_the_sides_of_a_square_are_followed_with_small_moves() {
    // On the middles of the sides and 2, 1, 0 and 3 outside them: the rectangle from
    // (-13, -12) to (11, 10), each side straight out to its rail. The points of the sides
    // at their middles cannot go there: the middles of the first and third sides of four
    // corners add up to those of the second and fourth, and (0, -12) + (0, 10) is not
    // (11, 0) + (-13, 0).
    let out = [2.0, 1.0, 0.0, 3.0];
    let (corners, missed) = half_way(20.0, &beside_the_middles(20.0, [0.0; 4], out)).unwrap();
    assert!(missed < 1e-7, "{missed}");
    for (corner, want) in corners.iter().zip(grown(20.0, out)) {
        assert!(near(*corner, want), "{corner:?} {want:?}");
    }
    // The same rails 0.2 beside the middles, all the same way round, still lie on the sides
    // of that rectangle. The ring that the least moves give has a side through each and is
    // not quite the rectangle: its corners lie up to 0.0484 from the rectangle's (measured,
    // not derived).
    let (corners, missed) = half_way(20.0, &beside_the_middles(20.0, [0.2; 4], out)).unwrap();
    assert!(missed < 1e-7, "{missed}");
    let far = corners.iter().zip(grown(20.0, out));
    let far = far.map(|(corner, want)| corner.dist(want));
    let far = far.fold(0.0, f64::max);
    assert!(far > 0.048 && far < 0.049, "{far}");
    // Squares of 500, the rails 50, 50, 50 and 50.5 outside the sides and 0.345 beside the
    // middles: the ring has a side through each rail's point and its corners within 0.345
    // of the rectangle's (measured: 0.098).
    let out = [50.0, 50.0, 50.0, 50.5];
    let rails = beside_the_middles(500.0, [0.345; 4], out);
    let (corners, missed) = half_way(500.0, &rails).unwrap();
    assert!(missed < 1e-7, "{missed}");
    for (corner, want) in corners.iter().zip(grown(500.0, out)) {
        assert!(corner.dist(want) <= 0.345, "{corner:?} {want:?}");
    }
    // Squares of 20, forty lofts: the rails up to 0.2 beside the middles either way and each
    // up to 3 outside its side. The numbers come from a counter and are the same every run.
    // Every ring has a side through each rail's point, and no corner further from the
    // rectangle's than the rails lie beside the middles.
    let mut seed = 7_u32;
    let mut next = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        f64::from(seed >> 8) / f64::from(1_u32 << 24)
    };
    for _ in 0..40 {
        let off = 0.4 * next() - 0.2;
        let out = [3.0 * next(), 3.0 * next(), 3.0 * next(), 3.0 * next()];
        let rails = beside_the_middles(20.0, [off; 4], out);
        let (corners, missed) = half_way(20.0, &rails).unwrap();
        assert!(missed < 1e-7, "{off} {out:?}: {missed}");
        for (corner, want) in corners.iter().zip(grown(20.0, out)) {
            let far = corner.dist(want);
            assert!(far <= off.abs() + 1e-7, "{off} {out:?}: {corner:?}");
        }
    }
}

#[test]
fn a_rail_is_followed_where_it_passes_a_ring_and_not_where_it_touches_the_sections() {
    // The tube with sixteen stations. The rail leaves the first circle at station 0,
    // (10, 0, 0), lies at height 15 half-way between the stations 0 and 1 and 2 outside the
    // tube, at 11.25 degrees and 12 from the axis, and comes back to station 0 of the second
    // circle. Its place on both sections is 0, but it passes the ring between them half a
    // segment on: there the surface comes out to it.
    let sections = tube();
    let passed = spoke(12.0, 11.25, 15.0);
    let rail = vec![spoke(10.0, 0.0, 0.0), passed, spoke(10.0, 0.0, 30.0)];
    let cage = along(&sections, &[rail], &loft(16, 2, false)).unwrap();
    let got = surface(&cage, 1.0, 0.5);
    assert!(got.dist(passed) < 1e-7, "{got:?} {passed:?}");
    // The ring is the one of the rail that runs at 11.25 degrees all the way, to within what
    // the 1e-7 by which a rail's place is found leaves of a station's share: the station
    // where the rail touches the sections is not taken round to the rail.
    let drawn = along(&sections, &[tent(11.25, 2.0)], &loft(16, 2, false)).unwrap();
    for (a, b) in cage.points.iter().zip(&drawn.points) {
        assert!(a.dist(*b) < 1e-6, "{a:?} {b:?}");
    }
    // The stations 0 and 1 lie alike on both sides of the rail: equally far from the axis.
    let on = limit_points(&cage);
    let reach = |point: Vec3| det::hypot(point.x, point.y);
    assert!((reach(on[16]) - reach(on[17])).abs() < 1e-6, "{:?}", on[16]);
}

#[test]
fn a_rail_beside_a_corner_that_passes_beyond_it_takes_the_corner_onto_itself() {
    // Squares of 40 at heights 0 and 30, eight stations from the corner at (-20, -20). The
    // rail leaves the side at y = -20 at (-19, -20), 1 from the corner, and lies at
    // (-22, -22) at height 15: beyond the corner, where the side ends. The nearest point of
    // the ring is the corner, and the sharp edge passes through (-22, -22, 15): the ring of
    // a rail on the corner itself that moves it by (-2, -2), of which the middles of the
    // sides beside the corner take 0.84375, the corners beside it a half, the middles of the
    // far sides 0.15625 and the far corner nothing.
    let sections = [square(40.0, 0.0), square(40.0, 30.0)];
    let rail = vec![
        v(-19.0, -20.0, 0.0),
        v(-22.0, -22.0, 15.0),
        v(-19.0, -20.0, 30.0),
    ];
    let on = limit_points(&along(&sections, &[rail], &loft(8, 2, false)).unwrap());
    let ring = [
        (-22.0, -22.0),
        (-1.6875, -21.6875),
        (19.0, -21.0),
        (19.6875, -0.3125),
        (20.0, 20.0),
        (-0.3125, 19.6875),
        (-21.0, 19.0),
        (-21.6875, -1.6875),
    ];
    for (station, (x, y)) in ring.into_iter().enumerate() {
        let got = on[8 + station];
        assert!(near(got, v(x, y, 15.0)), "station {station}: {got:?}");
    }
    // The same rail with its point at (-22, -15): beyond the corner as the side at y = -20
    // runs, but not as the next side does, the one at x = -20, which comes down to the corner
    // from the station at (-20, 0). The point lies square off that side at (-20, -15), three
    // quarters of the way from that station to the corner, and the corner is not the nearest
    // point of the ring. The rail's place is looked for on round the corner: that side comes
    // out to x = -22 there and nothing moves along y, so the corner stays at y = -20 and does
    // not go to the point.
    let rail = vec![
        v(-19.0, -20.0, 0.0),
        v(-22.0, -15.0, 15.0),
        v(-19.0, -20.0, 30.0),
    ];
    let cage = along(&sections, &[rail], &loft(8, 2, false)).unwrap();
    let corner = limit_points(&cage)[8];
    assert!((corner.y + 20.0).abs() < 1e-9, "{corner:?}");
    assert!(corner.x < -21.9, "{corner:?}");
    let got = half_way_at(&cage, &[0, 2, 4, 6], 7.75);
    assert!(got.dist(v(-22.0, -15.0, 15.0)) < 2e-7, "{got:?}");
}

#[test]
fn a_rail_whose_place_falls_on_a_corner_of_a_ring_is_followed_as_one_a_hair_beside_it() {
    // Squares of 40 at heights 0 and 30, eight stations from the corner at (-20, -20): station
    // 1 is the middle of the side at y = -20, station 2 the corner at (20, -20) and station 3
    // the middle of the side at x = 20. A rail from (x, -20) on the first square to (20, 0) on
    // the second has the place 2 + x / 40 on the ring between them: a hair before the corner,
    // on it and a hair past it for x = -0.001, 0 and 0.001. It is not drawn on the corner, so
    // where its point lies decides, and the three rails give one ring.
    let sections = [square(40.0, 0.0), square(40.0, 30.0)];
    let same = |point: Vec3, ring: [(f64, f64); 8]| {
        for x in [-0.001, 0.0, 0.001] {
            let rail = vec![v(x, -20.0, 0.0), point, v(20.0, 0.0, 30.0)];
            let on = limit_points(&along(&sections, &[rail], &loft(8, 2, false)).unwrap());
            for (station, (wide, deep)) in ring.into_iter().enumerate() {
                let (got, want) = (on[8 + station], v(wide, deep, 15.0));
                assert!(near(got, want), "{x} station {station}: {got:?}");
            }
        }
    };
    // The point at (0, -22): square off the side at y = -20 at its middle, station 1, and 2
    // outside it. The side comes out to it: the ring of a rail on that middle, whose
    // neighbours take 0.84375 of the 2, the next a half, the next 0.15625 and the station
    // opposite nothing.
    let below = [
        (-20.0, -21.6875),
        (0.0, -22.0),
        (20.0, -21.6875),
        (20.0, -1.0),
        (20.0, 19.6875),
        (0.0, 20.0),
        (-20.0, 19.6875),
        (-20.0, -1.0),
    ];
    same(v(0.0, -22.0, 15.0), below);
    // The point at (22, 0): the same off the side at x = 20, at station 3.
    let beside = [
        (-19.6875, -20.0),
        (1.0, -20.0),
        (21.6875, -20.0),
        (22.0, 0.0),
        (21.6875, 20.0),
        (1.0, 20.0),
        (-19.6875, 20.0),
        (-20.0, 0.0),
    ];
    same(v(22.0, 0.0, 15.0), beside);
    // The point at (22, -22): beyond the corner as both sides run. The corner goes onto it,
    // by (2, -2), with the same shares round from station 2.
    let beyond = [
        (-19.0, -21.0),
        (1.6875, -21.6875),
        (22.0, -22.0),
        (21.6875, -1.6875),
        (21.0, 19.0),
        (0.3125, 19.6875),
        (-20.0, 20.0),
        (-19.6875, -0.3125),
    ];
    same(v(22.0, -22.0, 15.0), beyond);
}

#[test]
fn at_a_corner_that_is_not_square_a_rail_takes_the_corner_beyond_it_and_a_side_before_it() {
    // Two regular hexagons with their corners 20 from the Z axis, at heights 0 and 30, from
    // the corner at (20, 0), twelve segments: two to a side of 20, the corners at the even
    // stations. The side that runs up to the corner at (20, 0) comes from (10, -17.32), along
    // (0.5, 0.866), and the side that runs on from it goes to (10, 17.32), along
    // (-0.5, 0.866). The rail leaves the first of them 1 before the corner.
    let hexagon = |z: f64| -> Vec<Vec<Vec3>> {
        let corner = |turn: u32| spoke(20.0, 60.0 * f64::from(turn % 6), z);
        let side = |from: u32| vec![corner(from), corner(from + 1)];
        (0..6).map(side).collect()
    };
    let sections = [hexagon(0.0), hexagon(30.0)];
    let plain = limit_points(&lofted(&paths(&sections), &loft(12, 2, false)).unwrap());
    assert!(near(plain[12], v(20.0, 0.0, 15.0)), "{:?}", plain[12]);
    let root = 3.0_f64.sqrt();
    let rail = |point: Vec3| {
        let leaves = |z: f64| v(19.5, -0.5 * root, z);
        vec![leaves(0.0), point, leaves(30.0)]
    };
    // The point at (22, 0): from the corner it lies (2, 0), 1 on as the first side runs and
    // 1 back as the second does, beyond the corner both ways. The corner goes onto it.
    let cage = along(&sections, &[rail(v(22.0, 0.0, 15.0))], &loft(12, 2, false)).unwrap();
    let corner = limit_points(&cage)[12];
    assert!(near(corner, v(22.0, 0.0, 15.0)), "{corner:?}");
    // The point at (21, root 3): from the corner it lies 2 on as the first side runs, and
    // (1, root 3) is 1 on along the second as well: square off that side at
    // (19.5, 0.866), a tenth of a segment on from the corner, and (1.5, 0.866) from there.
    // The second side comes out to the point there, and nothing moves along that side: the
    // corner moves along (1.5, 0.866) and stays 1 from the point, about.
    let point = v(21.0, root, 15.0);
    let cage = along(&sections, &[rail(point)], &loft(12, 2, false)).unwrap();
    let got = half_way_at(&cage, &[0, 2, 4, 6, 8, 10], 0.1);
    assert!(got.dist(point) < 2e-7, "{got:?}");
    let corner = limit_points(&cage)[12];
    let across = (corner.x - 20.0) * 0.5 * root - corner.y * 1.5;
    assert!(across.abs() < 1e-9, "{corner:?}");
    assert!(corner.dist(point) > 0.9, "{corner:?}");
}

/// An L at height `z`: the square of 20 about the Z axis less its quarter at +x and +y, from
/// the corner at (-10, -10) anticlockwise about +Z, one path for each side. Its corner at
/// (0, 0) turns inward.
fn ell(z: f64) -> Vec<Vec<Vec3>> {
    let corners = [
        v(-10.0, -10.0, z),
        v(10.0, -10.0, z),
        v(10.0, 0.0, z),
        v(0.0, 0.0, z),
        v(0.0, 10.0, z),
        v(-10.0, 10.0, z),
    ];
    let side = |from: usize| vec![corners[from], corners[(from + 1) % 6]];
    (0..6).map(side).collect()
}

#[test]
fn at_a_corner_that_turns_inward_a_rail_takes_the_corner_only_beyond_it_from_both_sides() {
    // Two Ls at heights 0 and 30, eight segments of 10 round the 80 of the outline: the
    // stations are (-10, -10), (0, -10), (10, -10), (10, 0), the inward corner (0, 0), (0, 10),
    // (-10, 10) and (-10, 0), all sharp but the second and the last. The side at y = 0 runs
    // up to the inward corner towards -x, and the side at x = 0 on from it towards +y.
    let sections = [ell(0.0), ell(30.0)];
    let plain = limit_points(&lofted(&paths(&sections), &loft(8, 2, false)).unwrap());
    let stations = [
        (-10.0, -10.0),
        (0.0, -10.0),
        (10.0, -10.0),
        (10.0, 0.0),
        (0.0, 0.0),
        (0.0, 10.0),
        (-10.0, 10.0),
        (-10.0, 0.0),
    ];
    for (station, (x, y)) in stations.into_iter().enumerate() {
        let got = plain[8 + station];
        assert!(near(got, v(x, y, 15.0)), "station {station}: {got:?}");
    }
    let sharp = [0, 2, 3, 4, 5, 6];
    // Three rails whose place on the ring between the Ls is a hair before the inward corner,
    // on it and a hair past it: from (10, 0) to (0, 9.98), from (10, 0) to (0, 10) and from
    // (9.98, 0) to (0, 10), the places 3.999, 4 and 4.001.
    let ends = [(10.0, 9.98), (10.0, 10.0), (9.98, 10.0)];
    let cages = |point: Vec3| {
        let rail = |(from, to): (f64, f64)| vec![v(from, 0.0, 0.0), point, v(0.0, to, 30.0)];
        ends.map(|pair| along(&sections, &[rail(pair)], &loft(8, 2, false)).unwrap())
    };
    // The point at (-2, -1.5): beyond the corner as the side at y = 0 runs up to it, and
    // behind it as the side at x = 0 runs on. The corner goes onto it, for all three.
    for cage in cages(v(-2.0, -1.5, 15.0)) {
        let corner = limit_points(&cage)[12];
        assert!(near(corner, v(-2.0, -1.5, 15.0)), "{corner:?}");
    }
    // The point at (-2, 3): beyond the corner as the side at y = 0 runs, and 3 on along the
    // side at x = 0, square off it at (0, 3), 0.3 of the segment on from the corner. That
    // side goes to x = -2 there, for all three, and nothing moves along y: the corner stays
    // at y = 0.
    for cage in cages(v(-2.0, 3.0, 15.0)) {
        let corner = limit_points(&cage)[12];
        assert!(corner.y.abs() < 1e-9 && corner.x < -1.9, "{corner:?}");
        let got = half_way_at(&cage, &sharp, 4.3);
        assert!(got.dist(v(-2.0, 3.0, 15.0)) < 2e-7, "{got:?}");
    }
}

#[test]
fn of_the_moves_that_give_every_rail_what_it_asks_the_least_are_found() {
    let (x, y) = (v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0));
    let asked = |rail: usize, along: Vec3, by: f64| rails::Asked { rail, along, by };
    // One rail asks for 3 along Y, and the ring's curve takes its move whole at its place: 3
    // along Y, and nothing along X, which it does not ask for. Where the curve takes half of
    // its move, the move is 6.
    let found = rails::least(&[asked(0, y, 3.0)], &[vec![1.0]]);
    assert!(near(found[0], v(0.0, 3.0, 0.0)), "{found:?}");
    let found = rails::least(&[asked(0, y, 3.0)], &[vec![0.5]]);
    assert!(near(found[0], v(0.0, 6.0, 0.0)), "{found:?}");
    // A rail on a corner asks along every way, here 1 along X and 2 along Y: both.
    let found = rails::least(&[asked(0, x, 1.0), asked(0, y, 2.0)], &[vec![1.0]]);
    assert!(near(found[0], v(1.0, 2.0, 0.0)), "{found:?}");
    // At the places of two rails the curve takes the sum of both moves, and both ask for 2
    // along X: any two moves that add up to 2 give that, and of those 1 and 1 are the
    // least. Their squares add up to 2, those of 2 and 0 to 4.
    let both = [vec![1.0, 1.0], vec![1.0, 1.0]];
    let found = rails::least(&[asked(0, x, 2.0), asked(1, x, 2.0)], &both);
    assert!(near(found[0], x) && near(found[1], x), "{found:?}");
    // At the one place the curve takes the sum and at the other the difference: a sum of 4
    // and a difference of 2 are 3 and 1.
    let told = [vec![1.0, 1.0], vec![1.0, -1.0]];
    let found = rails::least(&[asked(0, x, 4.0), asked(1, x, 2.0)], &told);
    assert!(near(found[0], x * 3.0) && near(found[1], x), "{found:?}");
    // Two rails that ask across each other: the first for 2 along X where the curve takes
    // its own move and half of the other's, the second for 1 along Y where it takes half of
    // the first's and its own. The least moves are p times (1, 0) and (0.5, 0) for the first
    // asking and q times (0, 0.5) and (0, 1) for the second: along X the first place moves
    // p + 0.25 p = 2, so p = 1.6, and along Y the second 0.25 q + q = 1, so q = 0.8. The
    // moves are (1.6, 0.4) and (0.8, 0.8).
    let across = [vec![1.0, 0.5], vec![0.5, 1.0]];
    let found = rails::least(&[asked(0, x, 2.0), asked(1, y, 1.0)], &across);
    assert!(
        near(found[0], v(1.6, 0.4, 0.0)) && near(found[1], v(0.8, 0.8, 0.0)),
        "{found:?}"
    );
}

#[test]
fn a_station_a_rounding_beside_a_rail_takes_the_rails_move_as_the_one_at_its_place_does() {
    // A circle of radius 10 with sixteen stations and one rail. At station 4 the rail's move
    // is taken in full, a station away 0.95703125 of it and eight stations away none (the
    // shares of the bulged rail above). A place the least number after 4 that there is, or
    // before it, is no other place to within fifteen digits, and the shares are those.
    let at = |place: f64| spoke(10.0, 22.5 * place, 0.0);
    let stations: Vec<Vec3> = (0..16).map(|station| at(f64::from(station))).collect();
    let sharp = [false; 16];
    let shares = |places: &[f64]| {
        let on: Vec<Vec3> = places.iter().map(|place| at(*place)).collect();
        let ring = rails::Found {
            places,
            on: &on,
            stations: &stations,
            normal: Vec3::Z,
            sharp: &sharp,
        };
        rails::portions(&ring)
    };
    for place in [4.0, 4.0 + 4.0 * f64::EPSILON, 4.0 - 2.0 * f64::EPSILON] {
        let got = &shares(&[place])[0];
        for (station, share) in [(4, 1.0), (3, 0.957_031_25), (5, 0.957_031_25), (12, 0.0)] {
            assert!((got[station] - share).abs() < 1e-12, "{place}: {got:?}");
        }
    }
    // Two rails opposite each other, at the stations 0 and 8 and the first of them the least
    // number after its station: each is taken in full at its own station and not at the
    // other's, and half-way between them a half of each.
    for first in [0.0, f64::MIN_POSITIVE, f64::EPSILON] {
        let got = shares(&[first, 8.0]);
        let both = |station: usize| (got[0][station], got[1][station]);
        for (station, share) in [(0, (1.0, 0.0)), (8, (0.0, 1.0)), (4, (0.5, 0.5))] {
            let (one, other) = both(station);
            assert!((one - share.0).abs() < 1e-12, "{first} {station}: {one}");
            assert!((other - share.1).abs() < 1e-12, "{first} {station}");
        }
    }
}

#[test]
fn a_ring_is_read_until_it_passes_its_rails_or_a_move_brings_it_no_nearer() {
    use rails::Reading::{Again, Near, Through, Unmet};
    // Within 1e-7 of every rail the ring is through, whenever that is found.
    assert_eq!(rails::reading(1, (0, 5e-8), None), Through);
    assert_eq!(rails::reading(70, (0, 1e-7), Some((1, 0.5))), Through);
    // Further off it is moved and read again: the first time, and each time it came nearer,
    // by however little. Nothing is asked of how much nearer.
    assert_eq!(rails::reading(1, (2, 3.0), None), Again);
    assert_eq!(rails::reading(2, (1, 2.9), Some((2, 3.0))), Again);
    assert_eq!(rails::reading(64, (0, 0.5), Some((0, 0.6))), Again);
    // A move that brought it no nearer is taken back, and the ring is judged as it lay
    // before: 1.2345 from rail 1 is refused with 1235 thousandths and that rail, 0.004 is
    // within the 0.01 by which a rail touches a section and kept.
    let unmet = |rail: usize, thousandths: u32| Unmet { rail, thousandths };
    let lay = |off: f64| Some((1, off));
    assert_eq!(rails::reading(3, (1, 1.5), lay(1.5)), unmet(1, 1500));
    assert_eq!(rails::reading(3, (0, 2.0), lay(1.2345)), unmet(1, 1235));
    assert_eq!(rails::reading(2, (0, f64::NAN), lay(0.5)), unmet(1, 500));
    let back = Near { back: true };
    assert_eq!(rails::reading(3, (0, 0.02), Some((1, 0.004))), back);
    assert_eq!(rails::reading(3, (0, 0.5), Some((1, 0.01))), back);
    // The reading after the sixty-fourth judges a ring that still comes nearer as it lies.
    assert_eq!(rails::reading(65, (0, 0.5), Some((1, 0.6))), unmet(0, 500));
    let stays = Near { back: false };
    assert_eq!(rails::reading(65, (0, 0.009), Some((1, 0.0101))), stays);
}

#[test]
fn a_rail_that_runs_along_the_plane_of_a_ring_is_refused_and_one_bent_on_it_is_not() {
    // Squares of 20 at heights 0 and 30, eight stations: station 1 is the middle of the side
    // at y = -10, and the ring between the sections lies in the plane at height 15. The rail
    // comes up to (0, -12, 15), runs 1 along x in that plane and goes on up: it passes the
    // plane along a line and at no one point.
    let sections = [square(20.0, 0.0), square(20.0, 30.0)];
    let level = vec![
        v(0.0, -10.0, 0.0),
        v(0.0, -12.0, 15.0),
        v(1.0, -12.0, 15.0),
        v(0.0, -10.0, 30.0),
    ];
    let wanted = LoftRefused::RailAlongRing {
        rail: 0,
        section: 0,
    };
    assert_eq!(
        along(&sections, &[level], &loft(8, 2, false)).unwrap_err(),
        wanted
    );
    // The tube with two segments along, and a rail with a step of 4 outward in the plane of
    // the ring at height 15: (10, 0, 15) lies on it as much as (14, 0, 15) does, and the
    // ring is not taken to the end of the step.
    let step = vec![
        v(10.0, 0.0, 0.0),
        v(10.0, 0.0, 15.0),
        v(14.0, 0.0, 15.0),
        v(10.0, 0.0, 30.0),
    ];
    assert_eq!(
        along(&tube(), &[step], &loft(16, 2, false)).unwrap_err(),
        wanted
    );
    // A rail with one point of its own in that plane, where it bends, passes it there.
    let bent = vec![v(0.0, -10.0, 0.0), v(0.0, -12.0, 15.0), v(0.0, -10.0, 30.0)];
    let on = limit_points(&along(&sections, &[bent], &loft(8, 2, false)).unwrap());
    assert!(near(on[9], v(0.0, -12.0, 15.0)), "{:?}", on[9]);
    // A rail that goes through that plane in a chord of 1.8e-7, from 0.9e-7 below it to as
    // far above: both ends of the chord lie within the plane's tolerance and further than it
    // apart, but the chord runs across the plane and nothing of it along the plane. The rail
    // passes the plane at one point, the chord's middle.
    let steep = vec![
        v(0.0, -10.0, 0.0),
        v(0.0, -12.0, 15.0 - 0.9e-7),
        v(0.0, -12.0, 15.0 + 0.9e-7),
        v(0.0, -10.0, 30.0),
    ];
    let on = limit_points(&along(&sections, &[steep], &loft(8, 2, false)).unwrap());
    assert!(near(on[9], v(0.0, -12.0, 15.0)), "{:?}", on[9]);
}

#[test]
fn the_surface_passes_through_a_rail_between_two_stations_at_every_ring() {
    // The arc that bulges by 2, 11.25 degrees round from +X: half-way between the stations at
    // 0 and 22.5 degrees, on a corner of each 256-gon. Four segments along put rings at
    // heights 7.5, 15 and 22.5, where the arc has points of its own.
    let sections = tube();
    let plain = lofted(&paths(&sections), &loft(16, 4, false)).unwrap();
    let cage = along(&sections, &[arc(11.25)], &loft(16, 4, false)).unwrap();
    for ring in 1..4 {
        let z = 7.5 * f64::from(ring);
        let want = spoke(bow(z), 11.25, z);
        let got = surface(&cage, f64::from(ring), 0.5);
        assert!(near(got, want), "ring {ring}: {got:?} {want:?}");
    }
    // Without the rail the surface passes 2 from the arc's point at height 15: the curve
    // through sixteen points of a circle of radius 10 stays within 0.01 of it.
    let before = surface(&plain, 2.0, 0.5).dist(spoke(12.0, 11.25, 15.0));
    assert!((before - 2.0).abs() < 0.01, "{before}");
    // Opposite the rail lie the stations 8 and 9, each 7.5 stations from it and not 8: they
    // take 1 - (3 t^2 - 2 t^3) at t = 15 / 16, 0.0112, of the rail's pull of about 2, 0.0225
    // each, where a rail at a station would leave the far side. The curve between the two
    // moves by less than they do; by 0.00103, which is measured here and not derived.
    let far = surface(&cage, 2.0, 8.5).dist(surface(&plain, 2.0, 8.5));
    assert!(far < 0.0225, "{far}");
    assert!((far - 0.001_03).abs() < 5e-5, "{far}");
    // Between two rings the surface follows the cubic curve through the rail's points at the
    // rings, whose ends are straight: it lies off the arc, the most beside the sections, where
    // the arc is bent and that curve is not. Straight lines between the rings' points would
    // lie off by their rise over the arc: for the chord of the first of four segments, 7.65
    // long, 7.65^2 / (8 x 57.25) = 0.128, and for the first of sixteen, 1.94 long, 0.0083.
    // How far the surface lies off at the middle of each segment along is measured here and
    // not derived: with four segments 0.0486 beside a section and 0.0099 next to the middle,
    // with sixteen 0.00338 beside a section, 0.00089 one segment on and less than 0.00024
    // further in.
    let off = |cage: &ProfileCage, layers: u32, segment: u32| {
        let ring = f64::from(segment) + 0.5;
        let got = surface(cage, ring, 0.5);
        (det::hypot(got.x, got.y) - bow(30.0 * ring / f64::from(layers))).abs()
    };
    let four: Vec<f64> = (0..4).map(|segment| off(&cage, 4, segment)).collect();
    assert!(four.iter().all(|off| *off < 0.128), "{four:?}");
    assert!(
        (four[0] - 0.0486).abs() < 5e-4 && (four[1] - 0.0099).abs() < 5e-4,
        "{four:?}"
    );
    let fine = along(&sections, &[arc(11.25)], &loft(16, 16, false)).unwrap();
    let sixteen: Vec<f64> = (0..16).map(|segment| off(&fine, 16, segment)).collect();
    assert!(sixteen.iter().all(|off| *off < 0.0083), "{sixteen:?}");
    assert!(
        (sixteen[0] - 0.003_38).abs() < 5e-5 && (sixteen[1] - 0.000_89).abs() < 5e-5,
        "{sixteen:?}"
    );
    assert!(
        sixteen[2..14].iter().all(|off| *off < 0.000_24),
        "{sixteen:?}"
    );
}

#[test]
fn a_rail_passes_every_section_and_shapes_each_gap_by_its_own_rings() {
    // Circles of radius 10 at heights 0, 10 and 30: six segments along are two and four, with
    // rings at 5, 15, 20 and 25 between the sections. The rail runs in straight lines from
    // (10, 0, 0) by (11, 0, 5) back onto the second circle at (10, 0, 10), out to (13, 0, 20)
    // and back onto the third: 11.5 from the axis at heights 15 and 25.
    let sections = [
        circle(10.0, 0.0, 0.0),
        circle(10.0, 10.0, 0.0),
        circle(10.0, 30.0, 0.0),
    ];
    let rail = vec![
        v(10.0, 0.0, 0.0),
        v(11.0, 0.0, 5.0),
        v(10.0, 0.0, 10.0),
        v(13.0, 0.0, 20.0),
        v(10.0, 0.0, 30.0),
    ];
    let on = limit_points(&along(&sections, &[rail], &loft(16, 6, false)).unwrap());
    let rings = [
        (10.0, 0.0),
        (11.0, 5.0),
        (10.0, 10.0),
        (11.5, 15.0),
        (13.0, 20.0),
        (11.5, 25.0),
        (10.0, 30.0),
    ];
    for (ring, (x, z)) in rings.into_iter().enumerate() {
        assert!(
            near(on[16 * ring], v(x, 0.0, z)),
            "ring {ring}: {:?}",
            on[16 * ring]
        );
        // The far side stays on the tube.
        assert!(near(on[16 * ring + 8], v(-10.0, 0.0, z)), "ring {ring}");
    }
}

#[test]
fn a_rail_on_a_side_moves_the_corners_beside_it_and_they_stay_sharp() {
    // Squares of 40 at heights 0 and 30, eight stations from the corner at (-20, -20): the
    // corners and the middles of the sides. The rail leaves the middle of the first side at
    // (0, -20), lies 3 further out at height 15 and comes back. Half-way round is four
    // stations off: the corners beside the rail take 0.84375 of the 3, 2.53125, the middles of
    // the sides beside it a half, the far corners 0.15625, 0.46875, and the far side nothing.
    let sections = [square(40.0, 0.0), square(40.0, 30.0)];
    let rail = vec![v(0.0, -20.0, 0.0), v(0.0, -23.0, 15.0), v(0.0, -20.0, 30.0)];
    let plain = lofted(&paths(&sections), &loft(8, 2, false)).unwrap();
    let cage = along(&sections, &[rail], &loft(8, 2, false)).unwrap();
    assert_eq!((&cage.faces, &cage.creases), (&plain.faces, &plain.creases));
    let on = limit_points(&cage);
    let ring = [
        (-20.0, -22.531_25),
        (0.0, -23.0),
        (20.0, -22.531_25),
        (20.0, -1.5),
        (20.0, 19.531_25),
        (0.0, 20.0),
        (-20.0, 19.531_25),
        (-20.0, -1.5),
    ];
    for (station, (x, y)) in ring.into_iter().enumerate() {
        let got = on[8 + station];
        assert!(near(got, v(x, y, 15.0)), "station {station}: {got:?}");
    }
}

#[test]
fn a_rail_on_a_corner_moves_the_sharp_edge_onto_itself() {
    // The same squares. The rail leaves the corner at (-20, -20), lies 2 further out along both
    // axes at height 15 and comes back: the sharp edge passes through (-22, -22, 15). Of that
    // move of (-2, -2) the middles of the sides beside the corner take 0.84375, 1.6875 along
    // each axis, the corners beside it a half, the middles of the far sides 0.15625, 0.3125,
    // and the far corner nothing.
    let sections = [square(40.0, 0.0), square(40.0, 30.0)];
    let rail = vec![
        v(-20.0, -20.0, 0.0),
        v(-22.0, -22.0, 15.0),
        v(-20.0, -20.0, 30.0),
    ];
    let plain = lofted(&paths(&sections), &loft(8, 2, false)).unwrap();
    let cage = along(&sections, &[rail], &loft(8, 2, false)).unwrap();
    assert_eq!((&cage.faces, &cage.creases), (&plain.faces, &plain.creases));
    let on = limit_points(&cage);
    let ring = [
        (-22.0, -22.0),
        (-1.6875, -21.6875),
        (19.0, -21.0),
        (19.6875, -0.3125),
        (20.0, 20.0),
        (-0.3125, 19.6875),
        (-21.0, 19.0),
        (-21.6875, -1.6875),
    ];
    for (station, (x, y)) in ring.into_iter().enumerate() {
        let got = on[8 + station];
        assert!(near(got, v(x, y, 15.0)), "station {station}: {got:?}");
    }
    // A rail on the corner that lies at (-19, -22) at height 15, 2 outside the side at
    // y = -20 and 1 along it: its place is the corner's station, and the sharp edge goes with
    // it along the side as well, by (1, -2). The other stations take the same shares of that.
    let rail = vec![
        v(-20.0, -20.0, 0.0),
        v(-19.0, -22.0, 15.0),
        v(-20.0, -20.0, 30.0),
    ];
    let on = limit_points(&along(&sections, &[rail], &loft(8, 2, false)).unwrap());
    let ring = [
        (-19.0, -22.0),
        (0.84375, -21.6875),
        (20.5, -21.0),
        (20.15625, -0.3125),
        (20.0, 20.0),
        (0.15625, 19.6875),
        (-19.5, 19.0),
        (-19.15625, -1.6875),
    ];
    for (station, (x, y)) in ring.into_iter().enumerate() {
        let got = on[8 + station];
        assert!(near(got, v(x, y, 15.0)), "station {station}: {got:?}");
    }
}

/// The point of the curve of the ring half-way up `cage`, a loft of two segments along, at
/// `place` segments round from its first station. Up a column the surface is a sixth of the
/// column's first and last controls and four sixths of its middle one there; round the ring
/// it is the uniform cubic B-spline over those points, which beside a station of `corners`
/// takes the mirror image of its neighbour for the control beyond.
fn half_way_at(cage: &ProfileCage, corners: &[usize], place: f64) -> Vec3 {
    let around = cage.around;
    let column = |index: usize| {
        let at = |ring: usize| cage.points[ring * around + index % around];
        (at(0) + at(1) * 4.0 + at(2)) * (1.0 / 6.0)
    };
    let place = place.rem_euclid(around as f64);
    let index = place.floor() as usize;
    let u = place - index as f64;
    let sharp = |index: usize| corners.contains(&(index % around));
    let (b, c) = (column(index), column(index + 1));
    let a = if sharp(index) {
        b * 2.0 - c
    } else {
        column(index + around - 1)
    };
    let d = if sharp(index + 1) {
        c * 2.0 - b
    } else {
        column(index + 2)
    };
    let w = 1.0 - u;
    let weighed = a * (w * w * w)
        + b * (3.0 * u * u * u - 6.0 * u * u + 4.0)
        + c * (-3.0 * u * u * u + 3.0 * u * u + 3.0 * u + 1.0)
        + d * (u * u * u);
    weighed * (1.0 / 6.0)
}

/// How near that curve comes to `point` between the places `from` and `to`: at the nearest
/// of 4000 places evenly between them, then between that place's two neighbours, narrowed by
/// thirds sixty times.
fn comes_to(cage: &ProfileCage, corners: &[usize], point: Vec3, from: f64, to: f64) -> f64 {
    let far = |place: f64| half_way_at(cage, corners, place).dist(point);
    let step = (to - from) / 4000.0;
    let places = (0..=4000).map(|count| from + step * f64::from(count));
    let best = places.min_by(|a, b| far(*a).total_cmp(&far(*b))).unwrap();
    let (mut low, mut high) = (best - step, best + step);
    for _ in 0..60 {
        let third = (high - low) / 3.0;
        if far(low + third) < far(high - third) {
            high -= third;
        } else {
            low += third;
        }
    }
    far(0.5 * (low + high))
}

/// A D at height `z`: half a circle of radius 10 about the Z axis on the side of +x, from
/// (0, -10) round to (0, 10) in 128 chords, and the straight side back.
fn d_section(z: f64) -> Vec<Vec<Vec3>> {
    let point = |step: u32| spoke(10.0, -90.0 + 180.0 * f64::from(step) / 128.0, z);
    vec![
        (0..=128).map(point).collect(),
        vec![v(0.0, 10.0, z), v(0.0, -10.0, z)],
    ]
}

#[test]
fn a_rail_that_passes_a_ring_near_a_corner_moves_the_ring_there_and_takes_the_corner_only_beyond_it()
 {
    // Two Ds at heights 0 and 30, sixteen segments: the arc is 31.4 of the 51.4 round, ten
    // segments of 18 degrees, and the side six. The corners are the stations at (0, -10) and
    // (0, 10).
    let sections = [d_section(0.0), d_section(30.0)];
    let plain = limit_points(&lofted(&paths(&sections), &loft(16, 2, false)).unwrap());
    let on_axis = |station: &usize| {
        let at = plain[16 + station];
        at.x.abs() < 1e-9 && (at.y.abs() - 10.0).abs() < 1e-9
    };
    let corners: Vec<usize> = (0..16).filter(on_axis).collect();
    assert_eq!(corners.len(), 2, "{corners:?}");
    let below = |station: &usize| plain[16 + station].y < 0.0;
    let low = corners.iter().copied().find(below).unwrap();
    // A rail that leaves the arc `at` degrees from the lower corner, lies `out` outside the
    // arc on the spoke `to` degrees from that corner at height 15 and comes back.
    let rail = |at: f64, to: f64, out: f64| {
        vec![
            spoke(10.0, at - 90.0, 0.0),
            spoke(10.0 + out, to - 90.0, 15.0),
            spoke(10.0, at - 90.0, 30.0),
        ]
    };
    // One segment from the corner, and at height 15 on the spoke 2.7 degrees from it, 2
    // outside: at 12 (sin 2.7, -cos 2.7) = (0.5653, -11.9867). The arc's point on that spoke
    // is the one that the rail's point lies square off, and it is not the corner: the arc
    // comes out to the rail there. The rail's move runs along that spoke and is little more
    // than 2 long, so the corner, which takes no more than all of it, moves no more than
    // 2.1 sin 2.7 = 0.099 along x. It does not go to the rail's point, 0.565 along x.
    let passed = spoke(12.0, -87.3, 15.0);
    assert!(passed.dist(v(0.5653, -11.9867, 15.0)) < 1e-4, "{passed:?}");
    let cage = along(&sections, &[rail(18.0, 2.7, 2.0)], &loft(16, 2, false)).unwrap();
    let corner = limit_points(&cage)[16 + low];
    assert!(corner.x > 0.0 && corner.x < 0.2, "{corner:?}");
    let missed = comes_to(&cage, &corners, passed, low as f64, low as f64 + 1.0);
    assert!(missed < 2e-7, "{missed}");
    // Further and further outside on that spoke, and on the spoke 1 degree from the corner,
    // from 0.5 to 3 in steps of 0.05: the loft is made every time, its ring passes the rail,
    // and no station moves further from one loft to the next than the rail's point does
    // and a third again, 0.067.
    for to in [2.7, 1.0] {
        let mut last: Option<Vec<Vec3>> = None;
        for step in 10..=60 {
            let out = 0.05 * f64::from(step);
            let cage = along(&sections, &[rail(18.0, to, out)], &loft(16, 2, false)).unwrap();
            let passed = spoke(10.0 + out, to - 90.0, 15.0);
            let missed = comes_to(&cage, &corners, passed, low as f64, low as f64 + 1.0);
            assert!(missed < 2e-7, "{to} {out}: {missed}");
            let ring = limit_points(&cage)[16..32].to_vec();
            for (station, before) in ring.iter().zip(last.iter().flatten()) {
                let moved = station.dist(*before);
                assert!(moved < 0.067, "{to} {out}: {station:?} {before:?}");
            }
            last = Some(ring);
        }
    }
    // A rail whose point lies at (-1, -12) at height 15: beyond the corner, where the arc ends
    // and the side as well. The corner goes onto it.
    let beyond = vec![
        spoke(10.0, -72.0, 0.0),
        v(-1.0, -12.0, 15.0),
        spoke(10.0, -72.0, 30.0),
    ];
    let cage = along(&sections, &[beyond], &loft(16, 2, false)).unwrap();
    let corner = limit_points(&cage)[16 + low];
    assert!(near(corner, v(-1.0, -12.0, 15.0)), "{corner:?}");
}

#[test]
fn a_rail_that_touches_a_section_within_its_reach_of_a_corner_is_on_the_corner() {
    // Squares of 40 at heights 0 and 30, eight stations from the corner at (-20, -20). A rail
    // that leaves the side at y = -20 at 0.005 from that corner touches the section within the
    // 0.01 of the corner by which a rail touches a section at all: it is the rail on the
    // corner. At height 15 it lies at (-19, -22), and the sharp edge goes there, by (1, -2):
    // the cage is that of the rail drawn from the corner itself, which the test above has
    // the ring of.
    let sections = [square(40.0, 0.0), square(40.0, 30.0)];
    let from = |beside: f64| {
        vec![
            v(-20.0 + beside, -20.0, 0.0),
            v(-19.0, -22.0, 15.0),
            v(-20.0 + beside, -20.0, 30.0),
        ]
    };
    let within = along(&sections, &[from(0.005)], &loft(8, 2, false)).unwrap();
    let on_it = along(&sections, &[from(0.0)], &loft(8, 2, false)).unwrap();
    let corner = limit_points(&within)[8];
    assert!(near(corner, v(-19.0, -22.0, 15.0)), "{corner:?}");
    for (got, want) in within.points.iter().zip(&on_it.points) {
        assert!(near(*got, *want), "{got:?} {want:?}");
    }
    // 0.02 from the corner it is a rail on the side. Its point lies square off the side at
    // (-19, -20), 0.05 of the segment of 20 from the corner: the side comes out to y = -22
    // there, and nothing moves along x, so the corner stays at x = -20.
    let cage = along(&sections, &[from(0.02)], &loft(8, 2, false)).unwrap();
    let corner = limit_points(&cage)[8];
    assert!((corner.x + 20.0).abs() < 1e-9, "{corner:?}");
    assert!(corner.y < -21.9, "{corner:?}");
    let got = half_way_at(&cage, &[0, 2, 4, 6], 0.05);
    assert!(got.dist(v(-19.0, -22.0, 15.0)) < 2e-7, "{got:?}");
}

#[test]
fn one_rail_beyond_the_tip_of_an_ellipse_is_followed_from_wherever_it_leaves_the_sections() {
    // Two ellipses 40 by 12 about the Z axis at heights 0 and 30, each drawn in 512 chords
    // from (20, 0). The rail lies at (-23.3, -1.4) at height 15, 3.3 beyond the tip at
    // (-20, 0), and leaves the sections at the ellipse's point of 150 to 210 degrees, up to
    // 2.7 before or behind the tip. A ring through that point there is, whatever the way
    // there: the loft is made and its ring half-way up passes the rail's point, half-way
    // round from its first station or near it.
    let ellipse = |z: f64| {
        let point = |step: u32| {
            let turn = (f64::from(step % 512) * 360.0 / 512.0).to_radians();
            let (sin, cos) = det::sin_cos(turn);
            v(20.0 * cos, 6.0 * sin, z)
        };
        vec![(0..=512).map(point).collect::<Vec<Vec3>>()]
    };
    let sections = [ellipse(0.0), ellipse(30.0)];
    let passed = v(-23.3, -1.4, 15.0);
    for segments in [16_u32, 32] {
        for step in 0..=8 {
            let turn = (150.0 + 7.5 * f64::from(step)).to_radians();
            let (sin, cos) = det::sin_cos(turn);
            let leaves = |z: f64| v(20.0 * cos, 6.0 * sin, z);
            let rail = vec![leaves(0.0), passed, leaves(30.0)];
            let cage = along(&sections, &[rail], &loft(segments as usize, 2, false));
            let cage = cage.unwrap_or_else(|refused| panic!("{segments} {step}: {refused:?}"));
            let half = 0.5 * f64::from(segments);
            let missed = comes_to(&cage, &[], passed, half - 3.0, half + 3.0);
            assert!(missed < 2e-7, "{segments} {step}: {missed}");
        }
    }
}

#[test]
fn rails_that_pass_a_ring_less_than_a_segment_apart_are_refused_though_they_touch_the_sections_apart()
 {
    // The tube with sixteen stations of 22.5 degrees. Two rails leave the circles at the
    // stations 0 and 1, a segment apart. At height 15 the one lies on the spoke at 11.24
    // degrees, 12 from the axis, and the other on the spoke at 11.26 degrees, 12.005 from it:
    // square off the ring their points lie 0.02 degrees apart, less than a thousandth of a
    // segment, and one stretch of the ring cannot be told to pass both.
    let sections = tube();
    let rail = |station: f64, turn: f64, reach: f64| {
        vec![
            spoke(10.0, 22.5 * station, 0.0),
            spoke(reach, turn, 15.0),
            spoke(10.0, 22.5 * station, 30.0),
        ]
    };
    let close = LoftRefused::RailsClose(0, 1);
    let rails = [rail(0.0, 11.24, 12.0), rail(1.0, 11.26, 12.005)];
    assert_eq!(
        along(&sections, &rails, &loft(16, 2, false)).unwrap_err(),
        close
    );
    // On one spoke, at 12 and at 12.5 from the axis, no ring passes both at all.
    let rails = [rail(0.0, 11.25, 12.0), rail(1.0, 11.25, 12.5)];
    assert_eq!(
        along(&sections, &rails, &loft(16, 2, false)).unwrap_err(),
        close
    );
    // Half a segment apart there, at 5.625 and 16.875 degrees, they are still too close;
    // a whole segment apart, at 0 and 22.5 degrees, each is passed.
    let rails = [rail(0.0, 5.625, 12.0), rail(1.0, 16.875, 12.5)];
    assert_eq!(
        along(&sections, &rails, &loft(16, 2, false)).unwrap_err(),
        close
    );
    let rails = [rail(0.0, 0.0, 12.0), rail(1.0, 22.5, 12.5)];
    let on = limit_points(&along(&sections, &rails, &loft(16, 2, false)).unwrap());
    assert!(near(on[16], spoke(12.0, 0.0, 15.0)), "{:?}", on[16]);
    assert!(near(on[17], spoke(12.5, 22.5, 15.0)), "{:?}", on[17]);
}

#[test]
fn rails_drawn_a_segment_apart_on_a_circle_read_as_chords_are_not_refused_as_too_close() {
    // The tube with six segments around, the stations every 60 degrees from +X, and a rail
    // on the middle of each segment, at 30, 90, ... 330 degrees, that bulges by 2: the rails
    // lie exactly a segment apart. The circles are 256 chords, and a rail's point on the
    // circle lies outside the chord it touches, so its place comes out a hair off the middle
    // and two of the rails a hair less than a segment apart: 1.7e-7 of a segment (measured).
    let sections = tube();
    let rails: Vec<Vec<Vec3>> = (0..6)
        .map(|rail| tent(30.0 + 60.0 * f64::from(rail), 2.0))
        .collect();
    let cage = along(&sections, &rails, &loft(6, 2, false)).unwrap();
    // The surface passes every rail's point at height 15, within the 1e-7 to which a ring is
    // moved onto its rails, near the middle of the rail's segment.
    for rail in 0..6 {
        let want = spoke(12.0, 30.0 + 60.0 * f64::from(rail), 15.0);
        let off = passes(&cage, 0.5 + f64::from(rail), want);
        assert!(off < 2e-7, "rail {rail}: {off}");
    }
    // The ring through six points p on a circle of radius r, every 60 degrees: its controls
    // are c = k p, where (c before + 4 c + c after) / 6 = p, and the points before and after
    // add up to p, so (1 + 4) k / 6 = 1 and k = 6/5. Half-way between two stations the curve
    // takes 1, 23, 23 and 1 of the four controls about it, over 48: seen from that middle the
    // first and last lie at 90 degrees and the inner two at 30, so it passes
    // 6/5 x 23 x 2 cos 30 / 48 r = 23 root 3 / 40 r from the axis. Through the rails' 12 the
    // stations lie at 12 x 40 / (23 root 3) = 160 root 3 / 23 = 12.049049 from the axis. The
    // ring the rails start from has its stations on the chords, up to 10 (1 - cos(180 / 256
    // degrees)) = 0.00075 inside the circle, and is moved by about 1.2 times: within 0.001.
    let reach = 160.0 * 3.0_f64.sqrt() / 23.0;
    let on = limit_points(&cage);
    for station in 0..6 {
        let got = on[6 + station];
        let want = spoke(reach, 60.0 * station as f64, 15.0);
        assert!(got.dist(want) < 1e-3, "station {station}: {got:?} {want:?}");
    }
    // Five segments around and a rail on the middle of each, two of them 9.4e-8 of a segment
    // less than a segment apart (measured): each is passed too.
    let rails: Vec<Vec<Vec3>> = (0..5)
        .map(|rail| tent(36.0 + 72.0 * f64::from(rail), 2.0))
        .collect();
    let cage = along(&sections, &rails, &loft(5, 2, false)).unwrap();
    for rail in 0..5 {
        let want = spoke(12.0, 36.0 + 72.0 * f64::from(rail), 15.0);
        let off = passes(&cage, 0.5 + f64::from(rail), want);
        assert!(off < 2e-7, "rail {rail}: {off}");
    }
}

/// How near the surface of `cage`, an open tube without corners, passes `point` on its ring
/// 1, looked for within a tenth of a segment of `place` by halving the stretch by thirds.
fn passes(cage: &ProfileCage, place: f64, point: Vec3) -> f64 {
    let off = |at: f64| surface(cage, 1.0, at).dist(point);
    let (mut low, mut high) = (place - 0.1, place + 0.1);
    for _ in 0..200 {
        let (a, b) = (low + (high - low) / 3.0, high - (high - low) / 3.0);
        if off(a) < off(b) {
            high = b;
        } else {
            low = a;
        }
    }
    off(0.5 * (low + high))
}

#[test]
fn rails_that_lie_beyond_one_corner_of_a_ring_at_two_points_are_refused_as_too_close() {
    // Squares of 40 at heights 0 and 30, eight stations. One rail leaves the side at y = -20
    // at (-10, -20), half-way between the corner at (-20, -20) and the side's middle, and lies
    // at (-22, -22) at height 15; another leaves the side at x = -20 at (-20, -10) and lies at
    // (-23, -23). Both lie beyond that corner, where their sides end, and both have the corner
    // for their place on the ring: one corner cannot go to both, and they are refused as two
    // rails at one place.
    let sections = [square(40.0, 0.0), square(40.0, 30.0)];
    let below = vec![
        v(-10.0, -20.0, 0.0),
        v(-22.0, -22.0, 15.0),
        v(-10.0, -20.0, 30.0),
    ];
    let beside = vec![
        v(-20.0, -10.0, 0.0),
        v(-23.0, -23.0, 15.0),
        v(-20.0, -10.0, 30.0),
    ];
    let refused = along(&sections, &[below.clone(), beside], &loft(8, 2, false));
    assert_eq!(refused.unwrap_err(), LoftRefused::RailsClose(0, 1));
    // The first rail alone takes the corner onto itself.
    let on = limit_points(&along(&sections, &[below], &loft(8, 2, false)).unwrap());
    assert!(near(on[8], v(-22.0, -22.0, 15.0)), "{:?}", on[8]);
}

#[test]
fn a_rail_that_turns_about_the_loft_keeps_to_the_shorter_way_round() {
    // The rail leaves the first circle at its station 15, 22.5 degrees before +X, and meets the
    // second at its station 1, 22.5 degrees after: a straight line. Its place on the ring
    // between them is half-way from 15 to 1 the shorter way, station 0, and not station 8 the
    // long way round. The line passes the ring's plane at height 15 half-way between its ends,
    // at (10 cos 22.5, 0, 15) = (9.238795, 0, 15): the ring comes in to it there, and the far
    // side stays.
    let sections = tube();
    let rail = vec![spoke(10.0, -22.5, 0.0), spoke(10.0, 22.5, 30.0)];
    let on = limit_points(&along(&sections, &[rail], &loft(16, 2, false)).unwrap());
    assert!(on[16].dist(v(9.238_795, 0.0, 15.0)) < 1e-6, "{:?}", on[16]);
    assert!(near(on[24], v(-10.0, 0.0, 15.0)), "{:?}", on[24]);
}

#[test]
fn between_sections_that_face_different_ways_a_rail_is_met_in_the_plane_turned_between_them() {
    // A square of 20 about the origin in the plane z = 0, and one about (30, 0, 30) in the
    // plane x = 30: the loft turns a quarter from +Z to +X. Eight stations are the corners and
    // the middles of the sides; station 1 is the middle of the side at y = -10, (0, -10, 0) on
    // the first and (30, -10, 30) on the second, and (15, -10, 15) on the ring between them.
    let low = square(20.0, 0.0);
    let turned = |p: &Vec3| v(30.0 + p.z, p.y, 30.0 - p.x);
    let high: Vec<Vec<Vec3>> = low
        .iter()
        .map(|side| side.iter().map(turned).collect())
        .collect();
    let sections = [low, high];
    let plain = limit_points(&lofted(&paths(&sections), &loft(8, 2, false)).unwrap());
    assert!(near(plain[9], v(15.0, -10.0, 15.0)), "{:?}", plain[9]);
    // Half-way, the plane across the loft faces between +Z and +X: through (15, -10, 15) it
    // is x + z = 30, and the ring's side at y = -10 runs in it from the corner at
    // (10, -10, 20) by that station to the corner at (20, -10, 10). The rail runs from
    // (0, -10, 0) by (0, -15, 10) to (30, -10, 30) and passes that plane on its second line,
    // 0.4 of the way: at (12, -13, 18). The plane of the first section's facing, z = 15, it
    // would pass at (7.5, -13.75, 15), beyond the corner. Its point lies square off the side
    // at (12, -10, 18), 0.4 of the way from the corner to station 1: its place slides there
    // from station 1, and there the side comes out by 3 along y.
    //
    // Half-way round from the place 0.4 is four stations off. Station 0, 0.4 before it,
    // takes 1 - (3 t^2 - 2 t^3) at t = 0.1 of the rail's move, 0.972; station 1, 0.6 after,
    // at t = 0.15, 0.93925; station 2 at t = 0.4, 0.648; station 5, 3.4 before, at t = 0.85,
    // 0.06075. The curve from the corner to station 2 through those shares takes the control
    // (6 x 0.93925 - 0.972 - 0.648) / 4 = 1.003875 at station 1 and the corners' own; before
    // the corner lies the mirror image 2 x 0.972 - 1.003875 = 0.940125. At 0.4 of its first
    // span it is (0.216 x 0.940125 + 3.232 x 0.972 + 2.488 x 1.003875 + 0.064 x 0.648) / 6
    // = 0.980614, so the rail's move is 3 / 0.980614 = 3.059308, and the stations 0, 1, 2
    // and 5 move by 2.973647, 2.873455, 1.982431 and 0.185853 along -y.
    let rail = vec![
        v(0.0, -10.0, 0.0),
        v(0.0, -15.0, 10.0),
        v(30.0, -10.0, 30.0),
    ];
    let on = limit_points(&along(&sections, &[rail], &loft(8, 2, false)).unwrap());
    let moved = [
        (0, v(10.0, -12.973_647, 20.0)),
        (1, v(15.0, -12.873_455, 15.0)),
        (2, v(20.0, -11.982_431, 10.0)),
        (5, v(15.0, 9.814_147, 15.0)),
    ];
    for (station, want) in moved {
        let got = on[8 + station];
        assert!(got.dist(want) < 1e-6, "station {station}: {got:?} {want:?}");
    }
    // With four segments along the loft the first ring lies a quarter of the way, and the
    // plane across the loft there has turned a quarter of the quarter turn, 22.5 degrees
    // from +Z towards +X. The middle of the side at x = 10, station 3, lies at (15, 0, 5) on
    // that ring, and the side runs along y there: through it the plane is
    // sin 22.5 (x - 15) + cos 22.5 (z - 5) = 0. A rail from (10, 0, 0) by (24, 0, 4) to
    // (30, 0, 20) passes it on its first line at (10 + 14 t, 0, 4 t), where
    // t (14 tan 22.5 + 4) = 5 (tan 22.5 + 1), and tan 22.5 is root 2 less 1:
    // t = 5 root 2 / (14 root 2 - 10) = 0.721612, at (20.102567, 0, 2.886448). That lies
    // square off the side, and the station comes out to it. A normal that is the straight
    // blend of +Z and +X, (0.25, 0, 0.75), turns by 18.4 degrees there and would put it at
    // t = 5 / 6.5 = 0.769231.
    let rail = vec![v(10.0, 0.0, 0.0), v(24.0, 0.0, 4.0), v(30.0, 0.0, 20.0)];
    let on = limit_points(&along(&sections, &[rail], &loft(8, 4, false)).unwrap());
    let root = 2.0_f64.sqrt();
    let t = 5.0 * root / (14.0 * root - 10.0);
    assert!((t - 0.721_612).abs() < 1e-6, "{t}");
    let want = v(10.0 + 14.0 * t, 0.0, 4.0 * t);
    assert!(near(on[11], want), "{:?} {want:?}", on[11]);
}

#[test]
fn the_plane_across_the_loft_turns_by_even_angles_from_one_section_to_the_next() {
    let (x, z) = (v(1.0, 0.0, 0.0), v(0.0, 0.0, 1.0));
    // A quarter of the way through a quarter turn: 22.5 degrees from the first.
    let (sin, cos) = det::sin_cos(22.5_f64.to_radians());
    let quarter = rails::turned(z, x, 0.25).unwrap();
    assert!(near(quarter, v(sin, 0.0, cos)), "{quarter:?}");
    assert!(near(rails::turned(z, x, 0.0).unwrap(), z));
    assert!(near(rails::turned(z, x, 1.0).unwrap(), x));
    // Sections that face the same way, or as good as: that way.
    assert!(near(rails::turned(z, z, 0.3).unwrap(), z));
    let leaning = v(1e-8, 0.0, 1.0);
    let between = rails::turned(z, leaning, 0.5).unwrap();
    assert!(near(between, v(0.5e-8, 0.0, 1.0)), "{between:?}");
    // Sections that face against each other have no plane between them.
    assert_eq!(rails::turned(z, v(0.0, 0.0, -1.0), 0.5), None);
}

#[test]
fn with_rails_every_two_sections_have_a_ring_between_them_for_the_rails_to_shape() {
    // Eight circles about the Z axis, a nose of radius 5 at height 0 and a tail of radius 10
    // at 650. Sixteen segments along the loft are shared out by distance, one at the least
    // for each gap: the gaps of 50, 100, 150, 150, 100, 70 and 30 take 1, 2, 4, 4, 2, 2 and 1,
    // and the first ring after the nose is the second section. With rails every gap takes two
    // at the least, and the two left over go to the widest, the gaps of 150: 2, 2, 3, 3, 2, 2
    // and 2, seventeen rings, of which each second, or third, lies on a section.
    let outline = [
        (5.0, 0.0),
        (20.0, 50.0),
        (30.0, 150.0),
        (35.0, 300.0),
        (35.0, 450.0),
        (30.0, 550.0),
        (20.0, 620.0),
        (10.0, 650.0),
    ];
    let sections: Vec<Vec<Vec<Vec3>>> = outline
        .iter()
        .map(|(radius, z)| circle(*radius, *z, 0.0))
        .collect();
    let plain = limit_points(&lofted(&paths(&sections), &loft(16, 16, false)).unwrap());
    assert_eq!(plain.len(), 17 * 16);
    assert!(near(plain[16], v(20.0, 0.0, 50.0)), "{:?}", plain[16]);
    assert!(near(plain[256], v(10.0, 0.0, 650.0)), "{:?}", plain[256]);
    // The rail runs along +X in straight lines through each section's point there and, at
    // the height of each ring between two sections, a point of its own: the ring lies as far
    // between the two sections' heights as it lies between the sections. In the nose gap
    // that is (16, 0, 25), where a straight line from the nose to the second section would
    // pass at 12.5.
    let rings = [
        (5.0, 0.0),
        (16.0, 25.0),
        (20.0, 50.0),
        (27.0, 100.0),
        (30.0, 150.0),
        (33.0, 200.0),
        (34.5, 250.0),
        (35.0, 300.0),
        (36.0, 350.0),
        (36.0, 400.0),
        (35.0, 450.0),
        (33.5, 500.0),
        (30.0, 550.0),
        (26.0, 585.0),
        (20.0, 620.0),
        (16.0, 635.0),
        (10.0, 650.0),
    ];
    let rail: Vec<Vec3> = rings.iter().map(|(x, z)| v(*x, 0.0, *z)).collect();
    let cage = along(&sections, std::slice::from_ref(&rail), &loft(16, 16, false)).unwrap();
    let on = limit_points(&cage);
    assert_eq!(on.len(), 17 * 16);
    for (ring, (x, z)) in rings.into_iter().enumerate() {
        let got = on[16 * ring];
        assert!(near(got, v(x, 0.0, z)), "ring {ring}: {got:?}");
    }
    // Fourteen segments are two for each of the seven gaps, and thirteen are too few for
    // rails, though enough without them.
    assert!(along(&sections, std::slice::from_ref(&rail), &loft(16, 14, false)).is_ok());
    assert_eq!(
        along(&sections, &[rail], &loft(16, 13, false)).unwrap_err(),
        LoftRefused::RailLayers(14)
    );
    assert!(lofted(&paths(&sections), &loft(16, 13, false)).is_ok());
}

#[test]
fn a_rail_that_does_not_touch_the_sections_in_turn_is_refused_with_its_reason() {
    let sections = tube();
    let refused = |rails: &[Vec<Vec3>], layers: usize| {
        along(&sections, rails, &loft(16, layers, false)).unwrap_err()
    };
    // Half a millimetre outside the first circle: 500 thousandths.
    let outside = vec![v(10.5, 0.0, 0.0), v(10.5, 0.0, 30.0)];
    let misses = LoftRefused::RailMisses {
        rail: 0,
        section: 0,
        thousandths: 500,
    };
    assert_eq!(refused(&[outside], 2), misses);
    // Twice the reach of 0.01 outside it: 20 thousandths.
    let beside = vec![v(10.02, 0.0, 0.0), v(10.02, 0.0, 30.0)];
    let misses = LoftRefused::RailMisses {
        rail: 0,
        section: 0,
        thousandths: 20,
    };
    assert_eq!(refused(&[beside], 2), misses);
    // The second rail leaves the first circle and ends 0.1 inside the second.
    let inside = vec![v(-10.0, 0.0, 0.0), v(-9.9, 0.0, 30.0)];
    let misses = LoftRefused::RailMisses {
        rail: 1,
        section: 1,
        thousandths: 100,
    };
    assert_eq!(refused(&[straight(0.0), inside], 2), misses);
    // It starts 5 above the first section's plane.
    let short = vec![v(10.0, 0.0, 5.0), v(10.0, 0.0, 30.0)];
    let wanted = LoftRefused::RailShort {
        rail: 0,
        section: 0,
    };
    assert_eq!(refused(&[short], 2), wanted);
    // A triangle closes on itself, and one point is no curve.
    let closed = vec![
        v(10.0, 0.0, 0.0),
        v(10.0, 0.0, 30.0),
        v(20.0, 0.0, 15.0),
        v(10.0, 0.0, 0.0),
    ];
    assert_eq!(refused(&[closed], 2), LoftRefused::RailClosed(0));
    let point = vec![v(10.0, 0.0, 0.0)];
    assert_eq!(
        refused(&[straight(0.0), point], 2),
        LoftRefused::Rail(1, Refused::Source)
    );
    // Up to height 20, back down to 10 and up again: it passes the plane of the ring at 15
    // three times.
    let back = vec![
        v(10.0, 0.0, 0.0),
        v(11.0, 0.0, 20.0),
        v(12.0, 0.0, 10.0),
        v(10.0, 0.0, 30.0),
    ];
    let wanted = LoftRefused::RailTurnsBack {
        rail: 0,
        section: 0,
    };
    assert_eq!(refused(&[back], 2), wanted);
    // Two rails half a segment apart, nine rails, and rails with one segment along the loft.
    assert_eq!(
        refused(&[straight(0.0), straight(11.25)], 2),
        LoftRefused::RailsClose(0, 1)
    );
    let nine: Vec<Vec<Vec3>> = (0..9)
        .map(|rail| straight(22.5 * f64::from(rail)))
        .collect();
    assert_eq!(refused(&nine, 2), LoftRefused::Rails(9));
    assert_eq!(nine.len(), MAX_RAILS + 1);
    assert!(along(&sections, &nine[..8], &loft(16, 2, false)).is_ok());
    assert_eq!(refused(&[tent(0.0, 2.0)], 1), LoftRefused::RailLayers(2));
    // Up and down through the first section's plane at its outline: nine times is more than
    // the eight a rail may cross a plane, and eight times is a rail that touches the section
    // where it first crosses.
    let weave = |crossings: u32| {
        // One below the plane and one above it by turns, the last above.
        let height = |step: u32| f64::from((-1_i32).pow(crossings - step));
        let woven = |step: u32| v(10.0, 0.0, height(step));
        let mut rail: Vec<Vec3> = (0..=crossings).map(woven).collect();
        rail.push(v(10.0, 0.0, 30.0));
        rail
    };
    let wanted = LoftRefused::RailShort {
        rail: 0,
        section: 0,
    };
    assert_eq!(refused(&[weave(9)], 2), wanted);
    assert_eq!(MAX_RAIL_CROSSINGS, 8);
    let woven = along(&sections, &[weave(8)], &loft(16, 2, false)).unwrap();
    let plain = lofted(&paths(&sections), &loft(16, 2, false)).unwrap();
    for (a, b) in woven.points.iter().zip(&plain.points) {
        assert!(near(*a, *b), "{a:?} {b:?}");
    }
    // Three sections at heights 0, 10 and 20. The rail leaves the first, passes the plane of
    // the second 40 outside it, touches the third at (10, 0, 20) and comes back down onto the
    // second: it touches the third before the second.
    let sections = [
        circle(10.0, 0.0, 0.0),
        circle(10.0, 10.0, 0.0),
        circle(10.0, 20.0, 0.0),
    ];
    let astray = vec![
        v(10.0, 0.0, 0.0),
        v(50.0, 0.0, 5.0),
        v(50.0, 0.0, 15.0),
        v(10.0, 0.0, 20.0),
        v(10.0, 0.0, 10.0),
    ];
    let wanted = LoftRefused::RailOrder {
        rail: 0,
        section: 2,
    };
    assert_eq!(
        along(&sections, &[astray], &loft(16, 4, false)).unwrap_err(),
        wanted
    );
}
