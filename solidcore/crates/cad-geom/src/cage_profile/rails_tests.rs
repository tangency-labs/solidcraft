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
    // is x + z = 30. The rail runs from (0, -10, 0) by (0, -15, 10) to (30, -10, 30) and
    // passes that plane on its second line, 0.4 of the way: at (12, -13, 18). The plane of the
    // first section's facing, z = 15, it would pass at (7.5, -13.75, 15), and that of the
    // second's, x = 15, at (15, -12.5, 20).
    let rail = vec![
        v(0.0, -10.0, 0.0),
        v(0.0, -15.0, 10.0),
        v(30.0, -10.0, 30.0),
    ];
    let on = limit_points(&along(&sections, &[rail], &loft(8, 2, false)).unwrap());
    assert!(near(on[9], v(12.0, -13.0, 18.0)), "{:?}", on[9]);
    // The far side of the ring, the middle of the side at y = 10, stays.
    assert!(near(on[13], v(15.0, 10.0, 15.0)), "{:?}", on[13]);
    // With four segments along the loft the first ring lies a quarter of the way, its station
    // 1 at (7.5, -10, 7.5), and the plane across the loft there has turned a quarter of the
    // quarter turn, 22.5 degrees from +Z towards +X: sin 22.5 (x - 7.5) + cos 22.5 (z - 7.5)
    // = 0. A rail from (0, -10, 0) by (5, -14, 15) passes it on its first line at t (5, -4,
    // 15), where t (5 tan 22.5 + 15) = 7.5 (tan 22.5 + 1), and tan 22.5 is root 2 less 1:
    // t = 1.5 (root 2 - 1) = 0.621320, at (3.106602, -12.485281, 9.319805). A normal that is
    // the straight blend of +Z and +X, (0.25, 0, 0.75), turns by 18.4 degrees there and
    // would put it at t = 0.6: (3, -12.4, 9).
    let rail = vec![
        v(0.0, -10.0, 0.0),
        v(5.0, -14.0, 15.0),
        v(30.0, -10.0, 30.0),
    ];
    let on = limit_points(&along(&sections, &[rail], &loft(8, 4, false)).unwrap());
    let t = 1.5 * (2.0_f64.sqrt() - 1.0);
    assert!((t - 0.621_320).abs() < 1e-6, "{t}");
    let want = v(5.0 * t, -10.0 - 4.0 * t, 15.0 * t);
    assert!(near(on[9], want), "{:?} {want:?}", on[9]);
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
