//! Expected controls, points on the surface, counts and volumes are worked out by hand in each
//! test.
use super::revolve_tests::{TIPS, limit_points};
use super::tests::{forward, open_edges, sides, volume};
use super::*;
use std::f64::consts::PI;

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn near(a: Vec3, b: Vec3) -> bool {
    a.dist(b) < 1e-9
}

/// A sweep with corners above 30 degrees, no twist, no end scale, closed ends and any number of
/// quads.
fn along(segments: usize, along: usize) -> Sweep {
    Sweep {
        segments,
        along,
        corner_angle: 30.0,
        twist: 0.0,
        scale: 1.0,
        caps: true,
        faces: usize::MAX,
    }
}

/// The closed polygon through `corners` swept along the polyline through `path`.
fn sweep(corners: &[Vec3], path: &[Vec3], settings: &Sweep) -> Result<ProfileCage, Refused> {
    let profile = sides(corners);
    let path = vec![path.to_vec()];
    swept(&forward(&profile), &forward(&path), settings)
}

/// The square of side 10 centred at the origin in the plane z = 0, anticlockwise about +Z.
fn square() -> [Vec3; 4] {
    [
        v(-5.0, -5.0, 0.0),
        v(5.0, -5.0, 0.0),
        v(5.0, 5.0, 0.0),
        v(-5.0, 5.0, 0.0),
    ]
}

/// The path up the Z axis to 40 and on along X to 30: one right angle.
fn right_angle() -> [Vec3; 3] {
    [v(0.0, 0.0, 0.0), v(0.0, 0.0, 40.0), v(30.0, 0.0, 40.0)]
}

/// The index in the first ring of `cage` of the control at `point`.
fn column(cage: &ProfileCage, point: Vec3) -> usize {
    (0..cage.around)
        .find(|&index| near(cage.points[index], point))
        .unwrap_or_else(|| panic!("no control at {point:?}"))
}

/// The outward normal of a flat quad of `cage`, unit.
fn normal(cage: &ProfileCage, face: &[usize]) -> Vec3 {
    let at = |index: usize| cage.points[face[index]];
    (at(1) - at(0)).cross(at(2) - at(0)).normalized().unwrap()
}

#[test]
fn a_straight_path_carries_the_profile_as_an_extrusion_does_wherever_the_path_lies() {
    let rectangle = [
        v(0.0, 0.0, 0.0),
        v(40.0, 0.0, 0.0),
        v(40.0, 30.0, 0.0),
        v(0.0, 30.0, 0.0),
    ];
    let extrusion = Extrusion {
        distance: 30.0,
        symmetric: false,
        segments: 14,
        layers: 3,
        corner_angle: 30.0,
        caps: true,
    };
    let expected = extruded(&forward(&sides(&rectangle)), Some(Vec3::Z), &extrusion).unwrap();
    // Up the middle of the rectangle; drawn the other way, which is turned to start at the end
    // nearer the profile; and beside the profile, where the path is only the motion.
    for path in [
        [v(20.0, 15.0, 0.0), v(20.0, 15.0, 30.0)],
        [v(20.0, 15.0, 30.0), v(20.0, 15.0, 0.0)],
        [v(100.0, 0.0, 0.0), v(100.0, 0.0, 30.0)],
    ] {
        let cage = sweep(&rectangle, &path, &along(14, 3)).unwrap();
        assert_eq!(cage.points.len(), expected.points.len(), "{path:?}");
        let same = cage.points.iter().zip(&expected.points);
        assert!(same.clone().all(|(a, b)| near(*a, *b)), "{path:?}");
        assert_eq!(
            (&cage.faces, &cage.creases, &cage.corners, cage.around),
            (
                &expected.faces,
                &expected.creases,
                &expected.corners,
                expected.around
            ),
            "{path:?}"
        );
    }
}

/// The regular polygon of `count` corners and radius `radius` about `centre`, its first corner
/// at `centre + radius * first`, turning from `first` toward `second`.
fn polygon(centre: Vec3, radius: f64, first: Vec3, second: Vec3, count: u32) -> Vec<Vec3> {
    (0..count)
        .map(|step| {
            let (sin, cos) = det::sin_cos(2.0 * PI * f64::from(step) / f64::from(count));
            centre + (first * cos + second * sin) * radius
        })
        .collect()
}

#[test]
fn a_polygon_path_without_corners_carries_the_profile_as_a_turn_about_its_centre() {
    // A sixteen-sided profile of radius 5 about (30, 0, 0) across the plane y = 0, and a
    // sixteen-sided path of radius 30 about the Z axis that starts at (30, 0, 0) and turns 22.5
    // degrees at each corner, below the corner angle.
    let profile = polygon(v(30.0, 0.0, 0.0), 5.0, Vec3::X, Vec3::Z, 16);
    let mut path = polygon(Vec3::ZERO, 30.0, Vec3::X, Vec3::Y, 16);
    // Each frame along it turns 22.5 degrees about Z from the one before and comes back round
    // to the first: its first direction across the path stays -Z.
    let plain: Vec<[f64; 3]> = path.iter().map(|&point| point.into()).collect();
    let frames = crate::frame::minimal_frames(&plain, true).unwrap();
    for (step, [up, _, tangent]) in frames.into_iter().enumerate() {
        let (sin, cos) = det::sin_cos(2.0 * PI * step as f64 / 16.0);
        assert!(
            Vec3::from(up).dist(v(0.0, 0.0, -1.0)) < 1e-12,
            "{step} {up:?}"
        );
        assert!(
            Vec3::from(tangent).dist(v(-sin, cos, 0.0)) < 1e-12,
            "{step} {tangent:?}"
        );
    }
    path.extend(path.first().copied());
    let cage = sweep(&profile, &path, &along(16, 16)).unwrap();
    let turn = Turn {
        origin: Vec3::ZERO,
        direction: Vec3::Z,
        angle: 360.0,
        symmetric: false,
        segments: 16,
        around: 16,
        corner_angle: 30.0,
        caps: true,
        faces: usize::MAX,
        tips: TIPS,
    };
    let expected = revolved(&forward(&sides(&profile)), None, &turn).unwrap();
    // The same controls, in another order where the two run the profile the other way round.
    assert_eq!(
        (cage.points.len(), cage.faces.len()),
        (expected.points.len(), expected.faces.len())
    );
    for point in &cage.points {
        assert!(
            expected.points.iter().any(|other| near(*point, *other)),
            "{point:?}"
        );
    }
    let (ours, theirs) = (volume(&cage), volume(&expected));
    assert!(
        ours > 0.0 && (ours - theirs).abs() < 1e-9 * theirs,
        "{ours} {theirs}"
    );
    assert_eq!(open_edges(&cage), 0);
    assert!(cage.creases.is_empty() && cage.corners.is_empty());
}

/// Where the corner `(x, y)` of the square lands in ring `ring` of its sweep in seven segments
/// around [`right_angle`], from the corner's setback `x` at the mitre (tan 45 degrees times its
/// reach x into the bend): up the first leg the ring at 10 ring falls back by ring / 4 of it,
/// the mitre at 40 - x has it all, and along the second leg the ring at 10 (ring - 4) moves on
/// by the share of it that is left, 1 - (ring - 4) / 3.
///
/// A corner drawn at the height `lift` instead of 0 starts its column there: the first ring
/// keeps all of the lift and the mitre none of it, and along the second leg the rings take it
/// on again until the last one is `lift` further along. Both legs stay straight at equal
/// steps, and the mitre stays where it is.
fn mitred(ring: usize, x: f64, y: f64, lift: f64) -> Vec3 {
    let ring = ring as f64;
    if ring <= 4.0 {
        v(
            x,
            y,
            10.0 * ring + (1.0 - ring / 4.0) * lift - ring / 4.0 * x,
        )
    } else {
        let on = (ring - 4.0) / 3.0;
        v(
            10.0 * (ring - 4.0) + (1.0 - on) * x + on * lift,
            y,
            40.0 - x,
        )
    }
}

#[test]
fn a_sharp_corner_of_the_path_is_a_creased_mitre_between_straight_legs() {
    let path = right_angle();
    let open = Sweep {
        caps: false,
        ..along(4, 7)
    };
    let cage = sweep(&square(), &path, &open).unwrap();
    // Eight rings of the four corners: stations every 10 mm, four up the first leg and three
    // along the second.
    assert_eq!(
        (cage.points.len(), cage.faces.len(), cage.around),
        (32, 28, 4)
    );
    let corners = square();
    for ring in 0..8 {
        for corner in corners {
            let index = ring * 4 + column(&cage, corner);
            let expected = mitred(ring, corner.x, corner.y, 0.0);
            // Every column runs straight from mitre to end at equal steps, so its controls are
            // the points it passes through.
            assert!(
                near(cage.points[index], expected),
                "{ring} {corner:?} {:?}",
                cage.points[index]
            );
        }
    }
    // The ring at the mitre is stretched across the bend by the square root of 2.
    let at = |x: f64, y: f64| cage.points[16 + column(&cage, v(x, y, 0.0))];
    assert!(near(at(5.0, 5.0), v(5.0, 5.0, 35.0)) && near(at(-5.0, 5.0), v(-5.0, 5.0, 45.0)));
    assert!(near(at(5.0, -5.0), v(5.0, -5.0, 35.0)) && near(at(-5.0, -5.0), v(-5.0, -5.0, 45.0)));
    // Sharp: the four columns at the square's corners, seven edges each, and the ring round
    // the mitre.
    assert_eq!(cage.creases.len(), 4 * 7 + 4);
    for side in 0..4 {
        let edge = [16 + side, 16 + (side + 1) % 4];
        assert!(cage.creases.contains(&edge), "{edge:?}");
    }
    assert_eq!(open_edges(&cage), 8);
    // Closed ends: a quad at each end, and the faces enclose the bar's section times its centre
    // line, 100 x 70.
    let closed = sweep(&square(), &path, &along(4, 7)).unwrap();
    assert_eq!((closed.points.len(), closed.faces.len()), (32, 30));
    assert_eq!(open_edges(&closed), 0);
    assert!(
        (volume(&closed) - 7000.0).abs() < 1e-9,
        "{}",
        volume(&closed)
    );
    // The start faces down the first leg and the end out along the second, and both rims are
    // sharp.
    let start = &closed.faces[28];
    assert!(
        start
            .iter()
            .all(|&index| closed.points[index].z.abs() < 1e-12)
    );
    assert!(normal(&closed, start).dist(v(0.0, 0.0, -1.0)) < 1e-12);
    let end = &closed.faces[29];
    assert!(
        end.iter()
            .all(|&index| (closed.points[index].x - 30.0).abs() < 1e-12)
    );
    assert!(normal(&closed, end).dist(Vec3::X) < 1e-12);
    assert_eq!(closed.creases.len(), 4 * 7 + 4 + 2 * 4);
}

#[test]
fn a_profile_drawn_up_the_path_or_slanted_across_it_still_meets_the_mitre_with_straight_legs() {
    // The square at the height 20, half way up the first leg, where a plane along the path
    // puts it; and the square slanted across the path, its corners at 20 + x / 2.
    let lifts: [fn(f64) -> f64; 2] = [|_| 20.0, |x| 20.0 + 0.5 * x];
    for lift in lifts {
        let drawn = square().map(|corner| corner + v(0.0, 0.0, lift(corner.x)));
        let open = Sweep {
            caps: false,
            ..along(4, 7)
        };
        let cage = sweep(&drawn, &right_angle(), &open).unwrap();
        assert_eq!((cage.points.len(), cage.around), (32, 4));
        for ring in 0..8 {
            for corner in drawn {
                let index = ring * 4 + column(&cage, corner);
                let expected = mitred(ring, corner.x, corner.y, lift(corner.x));
                assert!(
                    near(cage.points[index], expected),
                    "{ring} {corner:?} {:?}",
                    cage.points[index]
                );
            }
        }
        // The mitre ring is the one of the square drawn at 0, in the plane x + z = 40.
        for corner in square() {
            let at = cage.points[16 + column(&cage, corner + v(0.0, 0.0, lift(corner.x)))];
            assert!(near(at, v(corner.x, corner.y, 40.0 - corner.x)), "{at:?}");
        }
        // Closed ends: each column runs from the drawn square up to the mitre, 20 - 1.5 x long
        // on the slant, and on to the end ring, lift(x) past 30 along X, 50 - x / 2 long on the
        // slant: 20 and 50 on average over the square, so the faces enclose 100 x (20 + 50).
        let closed = sweep(&drawn, &right_angle(), &along(4, 7)).unwrap();
        assert_eq!(open_edges(&closed), 0);
        assert!(
            (volume(&closed) - 7000.0).abs() < 1e-9,
            "{}",
            volume(&closed)
        );
    }
}

#[test]
fn a_profile_drawn_at_a_corner_of_a_closed_path_is_the_section_of_the_leg_it_lies_across() {
    // The path round a 40 mm square in z = 0, which turns 90 degrees at each corner; the
    // profile a 10 mm square about the corner at the origin, where the path starts. The path
    // leaves along +X and arrives along -Y.
    let path = [
        v(0.0, 0.0, 0.0),
        v(40.0, 0.0, 0.0),
        v(40.0, 40.0, 0.0),
        v(0.0, 40.0, 0.0),
        v(0.0, 0.0, 0.0),
    ];
    // Across the leg that leaves, in x = 0, a corner (0, c, z) runs along that leg as (s, c, z);
    // across the leg that arrives, in y = 0, a corner (c, 0, z) runs along it as (c, s, z) and
    // on round the corner as (s, c, z). Each column meets the mitre at the corner, the plane
    // x = y, at (c, c, z), and the one at the next corner, x + y = 40, at x = 40 - c: on the
    // first leg the ring at 10 k lies at x = 10 k + (1 - k / 2) c.
    let leaves = [
        v(0.0, -5.0, -5.0),
        v(0.0, 5.0, -5.0),
        v(0.0, 5.0, 5.0),
        v(0.0, -5.0, 5.0),
    ];
    let arrives = [
        v(-5.0, 0.0, -5.0),
        v(5.0, 0.0, -5.0),
        v(5.0, 0.0, 5.0),
        v(-5.0, 0.0, 5.0),
    ];
    // The same turned onto the plane x = 0, X to Y, Y to Z and Z to X, where the first
    // direction across the path at the corner lies in the plane of the path and turns with the
    // tangent onto the leg, as it does not about Z.
    let turns: [fn(Vec3) -> Vec3; 2] = [|point| point, |point| v(point.z, point.x, point.y)];
    for turn in turns {
        for (section, reach) in [
            (leaves, (|corner: Vec3| corner.y) as fn(Vec3) -> f64),
            (arrives, |corner: Vec3| corner.x),
        ] {
            let cage = sweep(&section.map(turn), &path.map(turn), &along(4, 16)).unwrap();
            assert_eq!((cage.points.len(), cage.faces.len()), (64, 64));
            for corner in section {
                let c = reach(corner);
                let first = column(&cage, turn(v(c, c, corner.z)));
                for ring in 0..5 {
                    let k = ring as f64;
                    let expected = turn(v(10.0 * k + (1.0 - k / 2.0) * c, c, corner.z));
                    assert!(
                        near(cage.points[4 * ring + first], expected),
                        "{corner:?} {ring} {:?}",
                        cage.points[4 * ring + first]
                    );
                }
            }
            assert_eq!(open_edges(&cage), 0);
            // The section times the centre line, 100 x 160.
            assert!((volume(&cage) - 16000.0).abs() < 1e-9, "{}", volume(&cage));
        }
    }
}

#[test]
fn a_profile_that_reaches_further_into_the_bend_than_a_leg_is_long_is_refused() {
    let rectangle = |width: f64| {
        let half = width / 2.0;
        [
            v(-half, -5.0, 0.0),
            v(half, -5.0, 0.0),
            v(half, 5.0, 0.0),
            v(-half, 5.0, 0.0),
        ]
    };
    // How far the profile reaches into the path, and the room there, within `slack`.
    let too_wide = |built: Result<ProfileCage, Refused>, reach: f64, room: f64, slack: f64| {
        let refused = built.err();
        let Some(Refused::TooWide {
            reach: got,
            room: has,
        }) = refused
        else {
            panic!("{refused:?}");
        };
        assert!(
            (got - reach).abs() < slack && (has - room).abs() < slack,
            "{got} {has}"
        );
    };
    let path = right_angle();
    // 100 wide sets its inner side back 50 from the corner, more than the first leg's 40; 60
    // wide sets it back 30, all of the second leg; 50 wide leaves 15 and 5 of them.
    too_wide(
        sweep(&rectangle(100.0), &path, &along(4, 7)),
        50.0,
        40.0,
        1e-9,
    );
    too_wide(
        sweep(&rectangle(60.0), &path, &along(4, 7)),
        30.0,
        30.0,
        1e-9,
    );
    assert!(sweep(&rectangle(50.0), &path, &along(4, 7)).is_ok());
    // 20 wide and drawn at 31 up the first leg, still nearer its start than its end, the inner
    // side starts 31 along the leg and sets back 10 from the corner: 41 of the leg's 40. At 25
    // it takes 35.
    let high = |height: f64| rectangle(20.0).map(|corner| corner + v(0.0, 0.0, height));
    too_wide(sweep(&high(31.0), &path, &along(4, 7)), 41.0, 40.0, 1e-9);
    assert!(sweep(&high(25.0), &path, &along(4, 7)).is_ok());
    // Round a 40 mm square path from the middle of a side, a profile 44 wide in the plane of
    // the path sets its inner side back 22 from each corner of that side, from the one the path
    // reaches last round the loop and the one it reaches first: 44 of the side's 40. 36 wide
    // takes 36.
    let frame = [
        v(0.0, 0.0, 0.0),
        v(40.0, 0.0, 0.0),
        v(40.0, 40.0, 0.0),
        v(0.0, 40.0, 0.0),
        v(0.0, 0.0, 0.0),
    ];
    let band = |width: f64| {
        let half = width / 2.0;
        [
            v(20.0, -half, -2.0),
            v(20.0, half, -2.0),
            v(20.0, half, 2.0),
            v(20.0, -half, 2.0),
        ]
    };
    too_wide(sweep(&band(44.0), &frame, &along(4, 8)), 44.0, 40.0, 1e-9);
    assert!(sweep(&band(36.0), &frame, &along(4, 8)).is_ok());
    // A smooth bend: a quarter circle of radius 10 about (10, 0, 0) in 64 chords, each turning
    // by 1.4 degrees. The profile's side towards the centre runs round a circle of radius 10
    // less half the width: 24 wide, that side would run backwards round the far side of the
    // centre; 16 wide, it runs forwards round a circle of radius 2. The radius is measured
    // between the first two of seven stations on the chords, which turn 9 chords' worth and lie
    // 9.14 chords apart: 10 x sin(9.14 x 0.7 degrees) / sin(9 x 0.7 degrees), 10.16.
    let bend: Vec<Vec3> = (0..=64)
        .map(|step| {
            let (sin, cos) = det::sin_cos(f64::from(step) * PI / 128.0);
            v(10.0 - 10.0 * cos, 0.0, 10.0 * sin)
        })
        .collect();
    too_wide(
        sweep(&rectangle(24.0), &bend, &along(4, 7)),
        12.0,
        10.16,
        0.01,
    );
    assert!(sweep(&rectangle(16.0), &bend, &along(4, 7)).is_ok());
}

#[test]
fn a_twist_turns_each_ring_about_the_path_in_proportion_to_the_length_travelled() {
    let path = [v(0.0, 0.0, 0.0), v(0.0, 0.0, 40.0)];
    let twisted = Sweep {
        twist: 90.0,
        caps: false,
        ..along(4, 4)
    };
    let cage = sweep(&square(), &path, &twisted).unwrap();
    let corner = column(&cage, v(5.0, 5.0, 0.0));
    // The last ring is the square turned 90 degrees about +Z, held where the tube ends.
    assert!(near(cage.points[16 + corner], v(-5.0, 5.0, 40.0)));
    // Half way the corner has turned 45 degrees, onto the Y axis: the surface passes there.
    let limits = limit_points(&cage);
    let half = 50.0_f64.sqrt();
    assert!(
        near(limits[8 + corner], v(0.0, half, 20.0)),
        "{:?}",
        limits[8 + corner]
    );
    // Turned the other way, the corner goes the other way round.
    let back = Sweep {
        twist: -90.0,
        ..twisted
    };
    let cage = sweep(&square(), &path, &back).unwrap();
    assert!(near(cage.points[16 + corner], v(5.0, -5.0, 40.0)));
}

#[test]
fn a_twist_of_a_half_turn_or_more_from_one_ring_to_the_next_is_refused() {
    let path = [v(0.0, 0.0, 0.0), v(0.0, 0.0, 40.0)];
    let twisted = |twist: f64, segments: usize| Sweep {
        twist,
        caps: false,
        ..along(4, segments)
    };
    let refused =
        |corners: &[Vec3], path: &[Vec3], settings: Sweep| sweep(corners, path, &settings).err();
    // In one segment every column runs straight from the first ring to the last. A half turn
    // puts each corner of the last ring opposite where it started, so the four columns would
    // cross at (0, 0, 20), and within 1e-9 degrees of it they as good as do. A whole turn puts
    // the last ring where no twist puts it, and a turn and a half where a half does: the
    // twist would be lost. 190 degrees would show as 170 the other way.
    for twist in [180.0, -180.0, 180.0 - 1e-12, 190.0, 360.0, 540.0] {
        assert_eq!(
            refused(&square(), &path, twisted(twist, 1)),
            Some(Refused::WideStep),
            "{twist}"
        );
    }
    // Short of a half turn the twist is taken, either way.
    for twist in [179.9, -179.9] {
        assert_eq!(
            refused(&square(), &path, twisted(twist, 1)),
            None,
            "{twist}"
        );
    }
    // A third of a turn in one segment: the corner (5, 5) ends turned 120 degrees about +Z, at
    // (5 cos 120 - 5 sin 120, 5 sin 120 + 5 cos 120), which is
    // (-5 (1 + sqrt 3) / 2, 5 (sqrt 3 - 1) / 2).
    let cage = sweep(&square(), &path, &twisted(120.0, 1)).unwrap();
    let corner = column(&cage, v(5.0, 5.0, 0.0));
    let root = 3.0_f64.sqrt();
    let turned = v(-2.5 * (1.0 + root), 2.5 * (root - 1.0), 40.0);
    assert!(
        near(cage.points[4 + corner], turned),
        "{:?}",
        cage.points[4 + corner]
    );
    // The four turns of the largest twist turn each ring by a whole turn in four segments and
    // by a half turn in eight.
    for segments in [4, 8] {
        assert_eq!(
            refused(&square(), &path, twisted(1440.0, segments)),
            Some(Refused::WideStep),
            "{segments}"
        );
    }
    // What counts is how far the rings lie apart, not the twist over the number of segments.
    // Round the right angle of 40 and 30 in a segment each, the mitre lies at 4/7 of the path:
    // there 322 degrees have turned by 184, and 308 by 176 and by 132 more to the end.
    let bent = right_angle();
    assert_eq!(
        refused(&square(), &bent, twisted(322.0, 2)),
        Some(Refused::WideStep)
    );
    assert_eq!(refused(&square(), &bent, twisted(308.0, 2)), None);
    // Round a closed path the last ring turns on into the first. A rectangle with sides of 10,
    // 40, 10 and 40 in that order from the corner it starts at, in five segments, of which the
    // first side of 40 takes two: two turns of twist turn the rings by 72, 144, 144, 72 and,
    // back to the first, 288 degrees. With a sixth segment the last side takes two as well,
    // and they turn by 144 each.
    let rectangle = [
        v(0.0, 0.0, 0.0),
        v(10.0, 0.0, 0.0),
        v(10.0, 40.0, 0.0),
        v(0.0, 40.0, 0.0),
        v(0.0, 0.0, 0.0),
    ];
    let across = [
        v(0.0, -1.0, -1.0),
        v(0.0, 1.0, -1.0),
        v(0.0, 1.0, 1.0),
        v(0.0, -1.0, 1.0),
    ];
    assert_eq!(
        refused(&across, &rectangle, twisted(720.0, 5)),
        Some(Refused::WideStep)
    );
    assert_eq!(refused(&across, &rectangle, twisted(720.0, 6)), None);
}

/// A closed path of seven legs at right angles, from the origin along +X: round a rectangle in
/// the plane z = 0, `2 * long` by `short`, and back to the origin over a handle that stands
/// `lift` out of that plane, in the plane y = 0. Its corners are (0, 0, 0), (long, 0, 0),
/// (long, short, 0), (-long, short, 0), (-long, 0, 0), (-long, 0, lift) and (0, 0, lift). Each
/// leg has its middle point too, so that the path's frames are carried along every leg's own
/// direction from one corner to the next.
fn handle(long: f64, short: f64, lift: f64) -> Vec<Vec3> {
    let corners = [
        v(0.0, 0.0, 0.0),
        v(long, 0.0, 0.0),
        v(long, short, 0.0),
        v(-long, short, 0.0),
        v(-long, 0.0, 0.0),
        v(-long, 0.0, lift),
        v(0.0, 0.0, lift),
    ];
    let legs = corners.iter().zip(corners.iter().cycle().skip(1));
    let mut path: Vec<Vec3> = legs
        .flat_map(|(&from, &to)| [from, (from + to) * 0.5])
        .collect();
    path.extend(path.first().copied());
    path
}

#[test]
fn a_path_out_of_one_plane_turns_its_rings_and_that_turn_counts_with_the_twist() {
    // A square of side 0.2 across the first leg at the origin, where the path starts, and a
    // ring at each of the path's seven corners.
    let across = [
        v(0.0, -0.1, -0.1),
        v(0.0, 0.1, -0.1),
        v(0.0, 0.1, 0.1),
        v(0.0, -0.1, 0.1),
    ];
    let refused = |path: &[Vec3], twist: f64| {
        let settings = Sweep {
            twist,
            ..along(4, 7)
        };
        sweep(&across, path, &settings).err()
    };
    // Carried round the path from its first leg, a direction across it turns at each corner
    // about the normal of the plane the corner lies in. +Z is that normal at the first three
    // corners, round the rectangle, and stays as it is. Where the path turns from -Y up to +Z,
    // about X, +Z goes over to +Y, and +Y is the normal at the last three corners, round the
    // handle, and stays. So +Z comes back to the first leg as +Y, a quarter turn short,
    // right-handed about that leg's direction +X: the frames take up that quarter turn in
    // proportion to the length travelled, and the rings turn as if by 90 degrees more twist.
    //
    // Legs of 9, 1, 18, 1, 1, 9 and 1 make 40, so the long side is 0.45 of the path. Its two
    // corners lie in one plane, so the shortest turn from one corner's tangent to the other's
    // is the turn along the leg. A whole turn of twist is 0.45 x 360 = 162 degrees along it,
    // short of a half turn, but with the path's quarter turn the ring turns 0.45 x 450 = 202.5
    // degrees. A whole turn the other way leaves 0.45 x 270 = 121.5 degrees. The other legs
    // turn their rings by less: one of 9 by half as much, and any by asin(1 / 3), 19.5
    // degrees, more or less where its two corners lie in two planes. There the shortest turn
    // between the corners' tangents cuts off the triangle that those two and the leg's
    // direction span on the unit sphere, which has two sides of 45 degrees about a right
    // angle.
    let up = handle(9.0, 1.0, 1.0);
    assert_eq!(refused(&up, 360.0), Some(Refused::WideStep));
    assert_eq!(refused(&up, -360.0), None);
    assert_eq!(refused(&up, 0.0), None);
    // With the handle below the plane the path is the mirror image, and its frames turn the
    // other way.
    let down = handle(9.0, 1.0, -1.0);
    assert_eq!(refused(&down, -360.0), Some(Refused::WideStep));
    assert_eq!(refused(&down, 360.0), None);
    // Legs of 6, 5, 12, 5, 5, 6 and 5 make 44. Two turns of twist are 12 / 44 x 720 = 196.4
    // degrees along the long side, but against the path's quarter turn the ring turns
    // 12 / 44 x 630 = 171.8 degrees, and with it 12 / 44 x 810 = 220.9.
    let wide = handle(6.0, 5.0, 5.0);
    assert_eq!(refused(&wide, -720.0), None);
    assert_eq!(refused(&wide, 720.0), Some(Refused::WideStep));
    // The two ends of a U in one segment, its right angles below a corner angle of 180
    // degrees, face opposite ways, and no turn from one to the other is the shortest: there
    // the twist alone counts, a quarter turn here, and the sweep is refused for folding and
    // not for its twist.
    let hairpin = [
        v(0.0, 0.0, 0.0),
        v(0.0, 0.0, 40.0),
        v(20.0, 0.0, 40.0),
        v(20.0, 0.0, 0.0),
    ];
    let quarter = Sweep {
        corner_angle: 180.0,
        twist: 90.0,
        ..along(4, 1)
    };
    assert!(matches!(
        sweep(&square(), &hairpin, &quarter),
        Err(Refused::TooWide { .. })
    ));
}

#[test]
fn an_end_scale_grows_the_profile_across_the_path_in_proportion_to_the_length_travelled() {
    let path = [v(0.0, 0.0, 0.0), v(0.0, 0.0, 40.0)];
    let shrinking = Sweep {
        scale: 0.5,
        ..along(4, 4)
    };
    let cage = sweep(&square(), &path, &shrinking).unwrap();
    let corner = column(&cage, v(5.0, 5.0, 0.0));
    // Each column runs straight at equal steps, from 5 to 2.5 across the path.
    for (ring, size) in [5.0, 4.375, 3.75, 3.125, 2.5].into_iter().enumerate() {
        let expected = v(size, size, 10.0 * ring as f64);
        assert!(near(cage.points[4 * ring + corner], expected), "{ring}");
    }
    // A frustum of a square pyramid: 40 / 3 x (100 + 25 + sqrt(100 x 25)).
    let frustum = 40.0 / 3.0 * (100.0 + 25.0 + 50.0);
    assert!((volume(&cage) - frustum).abs() < 1e-9, "{}", volume(&cage));
}

#[test]
fn a_closed_path_makes_a_ring_that_takes_whole_turns_of_twist_only() {
    // A circle of radius 5 about (30, 0, 0) across the plane y = 0, as 32 chords, along the
    // circle of radius 30 about the Z axis as 512 chords.
    let profile = polygon(v(30.0, 0.0, 0.0), 5.0, Vec3::X, Vec3::Z, 32);
    let mut path = polygon(Vec3::ZERO, 30.0, Vec3::X, Vec3::Y, 512);
    path.extend(path.first().copied());
    let plain = along(16, 32);
    let cage = sweep(&profile, &path, &plain).unwrap();
    assert_eq!((cage.points.len(), cage.faces.len()), (32 * 16, 32 * 16));
    assert_eq!(open_edges(&cage), 0);
    assert!(cage.creases.is_empty() && cage.corners.is_empty());
    // The surface passes through the profile where it is drawn, and half way round through the
    // profile turned 180 degrees about Z.
    let limits = limit_points(&cage);
    let first: Vec<Vec3> = limits.iter().take(16).copied().collect();
    for point in &first {
        let reach = (*point - v(30.0, 0.0, 0.0)).len();
        assert!(
            point.y.abs() < 1e-9 && (reach - 5.0).abs() < 1e-9,
            "{point:?}"
        );
    }
    for (index, point) in first.iter().enumerate() {
        assert!(
            near(limits[16 * 16 + index], v(-point.x, 0.0, point.z)),
            "{index}"
        );
    }
    // A whole turn of twist turns the ring half way round by half a turn about the path there,
    // which runs along -Y: (x, z) about (-30, 0) goes to (-60 - x, -z).
    let twisted = Sweep {
        twist: 360.0,
        ..plain
    };
    let limits = limit_points(&sweep(&profile, &path, &twisted).unwrap());
    for (index, point) in first.iter().enumerate() {
        let expected = v(point.x - 60.0, 0.0, -point.z);
        assert!(
            near(limits[16 * 16 + index], expected),
            "{index} {:?}",
            limits[16 * 16 + index]
        );
    }
    // The last ring would not meet the first.
    for wrong in [
        Sweep {
            twist: 90.0,
            ..plain
        },
        Sweep {
            scale: 2.0,
            ..plain
        },
    ] {
        assert_eq!(sweep(&profile, &path, &wrong), Err(Refused::ClosedTwist));
    }
}

#[test]
fn a_closed_path_with_corners_starts_beside_the_profile_and_mitres_every_corner() {
    // A square frame: the path round a 40 mm square in z = 0, the profile a 4 mm square across
    // it at the middle of its first side, where the path starts although it has no point there.
    let path = [
        v(0.0, 0.0, 0.0),
        v(40.0, 0.0, 0.0),
        v(40.0, 40.0, 0.0),
        v(0.0, 40.0, 0.0),
        v(0.0, 0.0, 0.0),
    ];
    let section = [
        v(20.0, -2.0, -2.0),
        v(20.0, 2.0, -2.0),
        v(20.0, 2.0, 2.0),
        v(20.0, -2.0, 2.0),
    ];
    let cage = sweep(&section, &path, &along(4, 8)).unwrap();
    // A ring every 20 mm, the first where the profile is drawn, every second one a mitre.
    assert_eq!((cage.points.len(), cage.faces.len()), (32, 32));
    for corner in section {
        assert!(
            cage.points.iter().take(4).any(|point| near(*point, corner)),
            "{corner:?}"
        );
    }
    assert_eq!(open_edges(&cage), 0);
    assert_eq!(cage.creases.len(), 4 * 8 + 4 * 4);
    // The section times the centre line, 16 x 160.
    assert!((volume(&cage) - 2560.0).abs() < 1e-9, "{}", volume(&cage));
}

#[test]
fn an_arc_that_runs_straight_into_a_corner_leans_toward_the_mitre_in_proportion_to_its_length() {
    // A quarter circle of radius 20 about (20, 0, 0) in the plane y = 0, from the origin up and
    // over to (20, 0, 20), as four chords that each turn 22.5 degrees, below the corner angle;
    // then a sharp corner up +Z for two chords' length, 80 sin 11.25 degrees.
    let (sin, cos) = det::sin_cos(11.25_f64.to_radians());
    let chord = 40.0 * sin;
    let angles = [180.0_f64, 157.5, 135.0, 112.5, 90.0].map(f64::to_radians);
    let mut path: Vec<Vec3> = angles
        .iter()
        .map(|&angle| {
            let (sin, cos) = det::sin_cos(angle);
            v(20.0 + 20.0 * cos, 0.0, 20.0 * sin)
        })
        .collect();
    path.push(v(20.0, 0.0, 20.0 + 2.0 * chord));
    // The path starts along its first chord, 11.25 degrees off +Z toward +X, and the profile
    // is a 6 mm square across it there. In the plane of the path every frame keeps +Y as its
    // first direction, so (x, y) across the path at a tangent t = (a, 0, b) lies at
    // (x b, y, -x a).
    let across = |x: f64, y: f64, [a, b]: [f64; 2]| v(x * b, y, -x * a);
    let start = [sin, cos];
    let section = [(-3.0, -3.0), (3.0, -3.0), (3.0, 3.0), (-3.0, 3.0)];
    let drawn = section.map(|(x, y)| across(x, y, start));
    let open = Sweep {
        caps: false,
        ..along(4, 6)
    };
    let cage = sweep(&drawn, &path, &open).unwrap();
    assert_eq!((cage.points.len(), cage.around), (28, 4));
    // Four stations on the arc, one at each of its points, and two up the last leg. The corner
    // turns from the last chord, 11.25 degrees above +X, to +Z: 78.75 degrees, and a point x
    // across the path lies x on the outside of it. Its column up the last leg meets the plane
    // that bisects the corner at 20 - x tan 39.375 degrees: it sets back -x tan 39.375 degrees.
    let lean = |x: f64| -x * det::tan(39.375_f64.to_radians());
    // The surface passes through each carried point of the profile.
    let limits = limit_points(&cage);
    for (corner, (x, y)) in drawn.iter().zip(section) {
        let first = column(&cage, *corner);
        let at = |ring: usize| limits[4 * ring + first];
        // On the arc the ring at station k is the profile carried rigidly there, leaned toward
        // the mitre by k / 4 of the setback along the tangent: the bisector of the chords at
        // the arc's points, the first chord at its start.
        for (ring, &angle) in angles.iter().take(4).enumerate() {
            let (sin_at, cos_at) = det::sin_cos(angle);
            let tangent = if ring == 0 { start } else { [sin_at, -cos_at] };
            let station = v(20.0 + 20.0 * cos_at, 0.0, 20.0 * sin_at);
            let share = ring as f64 / 4.0;
            let ahead = v(tangent[0], 0.0, tangent[1]) * (-share * lean(x));
            let expected = station + across(x, y, tangent) + ahead;
            assert!(
                near(at(ring), expected),
                "{ring} {:?} {expected:?}",
                at(ring)
            );
        }
        // The mitre, and the last leg straight up from it at equal steps to the end, where the
        // ring is the profile across +Z.
        assert!(near(at(4), v(20.0 + x, y, 20.0 + lean(x))), "{:?}", at(4));
        for step in [1.0, 2.0] {
            let height = 20.0 + step * chord + (1.0 - step / 2.0) * lean(x);
            assert!(near(at(4 + step as usize), v(20.0 + x, y, height)));
        }
    }
}

#[test]
fn an_open_profile_on_a_closed_path_is_a_band_without_corners() {
    // A 4 mm line across the middle of the first side of a 40 mm square path, in the plane the
    // path turns in, so that it leans into every mitre.
    let path = vec![vec![
        v(0.0, 0.0, 0.0),
        v(40.0, 0.0, 0.0),
        v(40.0, 40.0, 0.0),
        v(0.0, 40.0, 0.0),
        v(0.0, 0.0, 0.0),
    ]];
    let line = vec![vec![v(20.0, -2.0, 0.0), v(20.0, 2.0, 0.0)]];
    let cage = swept(&forward(&line), &forward(&path), &along(2, 8)).unwrap();
    // Three controls a ring, eight rings round, a quad between each two: a band with its two
    // edges open and no corners.
    assert_eq!((cage.points.len(), cage.faces.len()), (24, 16));
    assert_eq!(open_edges(&cage), 16);
    assert!(cage.corners.is_empty());
    // The first ring is the line where it is drawn: half way along the side it leans toward
    // both corners alike.
    for point in [v(20.0, -2.0, 0.0), v(20.0, 0.0, 0.0), v(20.0, 2.0, 0.0)] {
        assert!(
            cage.points.iter().take(3).any(|at| near(*at, point)),
            "{point:?}"
        );
    }
    // The second ring is the mitre at (40, 0, 0), in the plane x + y = 40.
    for at in &cage.points[3..6] {
        assert!(
            (at.x + at.y - 40.0).abs() < 1e-9 && at.z.abs() < 1e-12,
            "{at:?}"
        );
    }
}

#[test]
fn an_open_profile_along_an_open_path_is_a_sheet_whose_corners_stay() {
    let profile = vec![vec![v(0.0, -5.0, 0.0), v(0.0, 5.0, 0.0)]];
    let path = vec![vec![v(0.0, 0.0, 0.0), v(0.0, 0.0, 10.0)]];
    let cage = swept(&forward(&profile), &forward(&path), &along(2, 2)).unwrap();
    assert_eq!((cage.points.len(), cage.faces.len()), (9, 4));
    assert_eq!(cage.corners, [0, 6, 2, 8]);
    assert_eq!(open_edges(&cage), 8);
    assert!(cage.creases.is_empty());
}

#[test]
fn an_open_profile_with_a_strip_along_the_path_is_refused() {
    let open = |segments: usize, corner_angle: f64| Sweep {
        corner_angle,
        caps: false,
        ..along(segments, 1)
    };
    let built_on = |path: &[Vec3], profile: &[Vec3], settings: Sweep| {
        let (profile, path) = (vec![profile.to_vec()], vec![path.to_vec()]);
        swept(&forward(&profile), &forward(&path), &settings)
    };
    let straight = [v(0.0, 0.0, 0.0), v(0.0, 0.0, 40.0)];
    let built = |profile: &[Vec3], settings: Sweep| built_on(&straight, profile, settings);
    // An elbow: 10 up the path, then 10 across it, which is extent enough across the path for
    // the profile as a whole. With a segment on each leg the elbow is a station, and the
    // first strip would lie between the columns of (0, 0, 0) and (0, 0, 10), which are one
    // line, x = 0 and y = 0: its quad would have its four points in that line. With two
    // segments on each leg, so would the two quads of the first leg.
    let elbow = [v(0.0, 0.0, 0.0), v(0.0, 0.0, 10.0), v(10.0, 0.0, 10.0)];
    for segments in [2, 4] {
        assert_eq!(
            built(&elbow, open(segments, 30.0)).err(),
            Some(Refused::AlongPath),
            "{segments}"
        );
    }
    // With no corner the elbow is still the station half way along the profile's length of
    // 20, and the surface passes through it, though its control there is no longer the elbow.
    assert_eq!(
        built(&elbow, open(2, 180.0)).err(),
        Some(Refused::AlongPath)
    );
    // A first leg that leans 1 in 2000 across the path shows less than a thousandth of itself.
    let upright = [v(0.0, 0.0, 0.0), v(0.005, 0.0, 10.0), v(10.0, 0.0, 10.0)];
    assert_eq!(
        built(&upright, open(2, 30.0)).err(),
        Some(Refused::AlongPath)
    );
    // In one segment, and with no corner, the stations are the elbow's two ends, 10 apart
    // across the path: the leg along the path makes no strip of its own, and the sheet is one
    // quad from the profile's ends to where they lie 40 further along.
    let cage = built(&elbow, open(1, 180.0)).unwrap();
    let ends = [
        v(0.0, 0.0, 0.0),
        v(10.0, 0.0, 10.0),
        v(0.0, 0.0, 40.0),
        v(10.0, 0.0, 50.0),
    ];
    assert_eq!((cage.points.len(), cage.faces.len()), (4, 1));
    for (index, end) in ends.into_iter().enumerate() {
        assert!(near(cage.points[index], end), "{:?}", cage.points[index]);
    }
    // A first leg that leans 1 in 10 across the path makes a strip 1 wide: two rings of the
    // three points, where they are drawn and 40 further along.
    let leaning = [v(0.0, 0.0, 0.0), v(1.0, 0.0, 10.0), v(10.0, 0.0, 10.0)];
    let cage = built(&leaning, open(2, 30.0)).unwrap();
    assert_eq!((cage.points.len(), cage.faces.len()), (6, 2));
    for (index, drawn) in leaning.into_iter().enumerate() {
        assert!(near(cage.points[index], drawn), "{index}");
        let carried = drawn + v(0.0, 0.0, 40.0);
        assert!(near(cage.points[3 + index], carried), "{index}");
    }
    // So does one that leans 1 in 500, which shows two thousandths of itself.
    let slight = [v(0.0, 0.0, 0.0), v(0.02, 0.0, 10.0), v(10.0, 0.0, 10.0)];
    let cage = built(&slight, open(2, 30.0)).unwrap();
    assert_eq!((cage.points.len(), cage.faces.len()), (6, 2));
    // The leg along the path may be any of the profile's: the middle one of a step, between
    // (10, 0, 0) and (10, 0, 10), or the last one of a hook.
    let step = [
        v(0.0, 0.0, 0.0),
        v(10.0, 0.0, 0.0),
        v(10.0, 0.0, 10.0),
        v(20.0, 0.0, 10.0),
    ];
    assert_eq!(built(&step, open(3, 30.0)).err(), Some(Refused::AlongPath));
    assert_eq!(
        built(&step[..3], open(2, 30.0)).err(),
        Some(Refused::AlongPath)
    );
    // Where the stations fall decides it. A shallow V with no corner, its ends 0.005 apart
    // across the path and 10 along it: in one segment the stations are the two ends, which show
    // 1 in 2000 of their distance, and in two the tip between them is one, 5 across the path
    // from either end.
    let wedge = [v(0.0, 0.0, 0.0), v(0.0025, 5.0, 5.0), v(0.005, 0.0, 10.0)];
    assert_eq!(
        built(&wedge, open(1, 180.0)).err(),
        Some(Refused::AlongPath)
    );
    let cage = built(&wedge, open(2, 180.0)).unwrap();
    assert_eq!((cage.points.len(), cage.faces.len()), (6, 2));
    // What counts is the way the path starts, +Z here, whichever way it bends later, by 11.6
    // and 11.8 degrees toward +X: every ring keeps the two ends of the elbow's first leg in
    // one line along the path there.
    let bending = [
        v(0.0, 0.0, 0.0),
        v(0.0, 0.0, 40.0),
        v(8.0, 0.0, 79.0),
        v(24.0, 0.0, 116.0),
    ];
    assert_eq!(
        built_on(&bending, &elbow, open(2, 30.0)).err(),
        Some(Refused::AlongPath)
    );
    let cage = built_on(&bending, &leaning, open(2, 30.0)).unwrap();
    assert_eq!((cage.points.len(), cage.faces.len()), (6, 2));
}

#[test]
fn a_profile_at_the_far_end_of_the_path_is_carried_back_toward_its_start() {
    let high = square().map(|corner| corner + v(0.0, 0.0, 40.0));
    let cage = sweep(&high, &[v(0.0, 0.0, 0.0), v(0.0, 0.0, 40.0)], &along(4, 4)).unwrap();
    // The first ring is the profile at 40 and the last lies at 0; the faces still point out of
    // the bar of 100 x 40.
    assert!(
        cage.points
            .iter()
            .take(4)
            .all(|point| (point.z - 40.0).abs() < 1e-12)
    );
    assert!(
        cage.points[16..20]
            .iter()
            .all(|point| point.z.abs() < 1e-12)
    );
    assert!((volume(&cage) - 4000.0).abs() < 1e-9, "{}", volume(&cage));
}

#[test]
fn refusals_say_what_is_wrong_with_the_settings_the_profile_or_the_path() {
    let up = [v(0.0, 0.0, 0.0), v(0.0, 0.0, 30.0)];
    let refused =
        |corners: &[Vec3], path: &[Vec3], settings: Sweep| sweep(corners, path, &settings).err();
    for wrong in [
        Sweep {
            along: 0,
            ..along(4, 4)
        },
        Sweep {
            along: 257,
            ..along(4, 4)
        },
        Sweep {
            segments: 0,
            ..along(4, 4)
        },
        Sweep {
            segments: 2,
            ..along(4, 4)
        },
        Sweep {
            corner_angle: 0.5,
            ..along(4, 4)
        },
        Sweep {
            twist: 1440.5,
            ..along(4, 4)
        },
        Sweep {
            twist: -1440.5,
            ..along(4, 4)
        },
        Sweep {
            scale: 0.0,
            ..along(4, 4)
        },
        Sweep {
            scale: 100.5,
            ..along(4, 4)
        },
    ] {
        assert_eq!(
            refused(&square(), &up, wrong),
            Some(Refused::Settings),
            "{wrong:?}"
        );
    }
    // The limits themselves are taken: four turns in nine segments, 160 degrees each.
    for right in [
        Sweep {
            twist: 1440.0,
            caps: false,
            ..along(4, 9)
        },
        Sweep {
            scale: 0.01,
            ..along(4, 4)
        },
        Sweep {
            scale: 100.0,
            ..along(4, 4)
        },
    ] {
        assert_eq!(refused(&square(), &up, right), None, "{right:?}");
    }
    // A closed path takes three segments.
    let round = [
        v(0.0, 0.0, 0.0),
        v(10.0, 0.0, 0.0),
        v(10.0, 10.0, 0.0),
        v(0.0, 0.0, 0.0),
    ];
    let across = [
        v(0.0, -1.0, -1.0),
        v(0.0, 1.0, -1.0),
        v(0.0, 1.0, 1.0),
        v(0.0, -1.0, 1.0),
    ];
    assert_eq!(
        refused(&across, &round, along(4, 2)),
        Some(Refused::Settings)
    );
    // The path's curves leave a gap; it has two sharp corners and so three parts for two
    // segments; it turns straight back.
    let profile = sides(&square());
    let gap = vec![
        vec![v(0.0, 0.0, 0.0), v(0.0, 0.0, 10.0)],
        vec![v(0.0, 0.0, 10.001), v(0.0, 0.0, 20.0)],
    ];
    assert_eq!(
        swept(&forward(&profile), &forward(&gap), &along(4, 4)).err(),
        Some(Refused::PathGap)
    );
    let zigzag = [
        v(0.0, 0.0, 0.0),
        v(0.0, 0.0, 10.0),
        v(10.0, 0.0, 10.0),
        v(10.0, 0.0, 20.0),
    ];
    assert_eq!(
        refused(&square(), &zigzag, along(4, 2)),
        Some(Refused::PathCorners(3))
    );
    let back = [v(0.0, 0.0, 0.0), v(0.0, 0.0, 10.0), v(0.0, 0.0, 5.0)];
    assert_eq!(
        refused(&square(), &back, along(4, 4)),
        Some(Refused::Reverses)
    );
    // Round a closed path the point it starts at cuts it too: the 40 mm square path, its four
    // corners and the start half way along a side make five parts; from a corner, four.
    let frame = [
        v(0.0, 0.0, 0.0),
        v(40.0, 0.0, 0.0),
        v(40.0, 40.0, 0.0),
        v(0.0, 40.0, 0.0),
        v(0.0, 0.0, 0.0),
    ];
    let beside = across.map(|corner| corner + v(20.0, 0.0, 0.0));
    assert_eq!(
        refused(&beside, &frame, along(4, 4)),
        Some(Refused::PathCorners(5))
    );
    assert_eq!(refused(&across, &frame, along(4, 4)), None);
    // A path point that is not finite, or lies beyond 100000; a path that has no length, its
    // second point within the repeat tolerance (1e-10) of its first, and closes on itself over
    // one point; and one that repeats a point on the way, which is left out.
    let infinite = [v(0.0, 0.0, 0.0), v(f64::NAN, 0.0, 10.0)];
    let far = [v(0.0, 0.0, 0.0), v(0.0, 0.0, 2e5)];
    assert_eq!(
        refused(&square(), &infinite, along(4, 4)),
        Some(Refused::PathSource)
    );
    assert_eq!(
        refused(&square(), &far, along(4, 4)),
        Some(Refused::PathSource)
    );
    let none = [v(0.0, 0.0, 0.0), v(0.0, 0.0, 1e-11)];
    assert_eq!(
        refused(&square(), &none, along(4, 4)),
        Some(Refused::Reverses)
    );
    let repeated = [v(0.0, 0.0, 0.0), v(0.0, 0.0, 1e-11), v(0.0, 0.0, 30.0)];
    assert_eq!(refused(&square(), &repeated, along(4, 4)), None);
    // A path 1e-6 long in 16 segments: its rings 6.25e-8 apart, within the join tolerance
    // (1e-7) of each other; in 8, 1.25e-7 apart.
    let short = [v(0.0, 0.0, 0.0), v(0.0, 0.0, 1e-6)];
    assert_eq!(
        refused(&square(), &short, along(4, 16)),
        Some(Refused::PathCrowded)
    );
    assert_eq!(refused(&square(), &short, along(4, 8)), None);
    // A closed profile that is not flat, and one whose plane holds the path.
    let bent = [
        v(0.0, 0.0, 0.0),
        v(10.0, 0.0, 0.0),
        v(10.0, 10.0, 1.0),
        v(0.0, 10.0, 0.0),
    ];
    assert_eq!(refused(&bent, &up, along(4, 4)), Some(Refused::NotFlat));
    let lengthwise = [
        v(0.0, 0.0, 0.0),
        v(0.0, 10.0, 0.0),
        v(0.0, 10.0, 10.0),
        v(0.0, 0.0, 10.0),
    ];
    assert_eq!(
        refused(&lengthwise, &up, along(4, 4)),
        Some(Refused::AlongPath)
    );
    // An open profile that runs along the path.
    let line = vec![vec![v(0.0, 0.0, 1.0), v(0.0, 0.0, 5.0)]];
    let path = vec![up.to_vec()];
    assert_eq!(
        swept(&forward(&line), &forward(&path), &along(2, 4)).err(),
        Some(Refused::AlongPath)
    );
    // More quads than allowed: the 28 sides are counted before anything is solved, the 30 with
    // the two ends once the cage is stacked.
    let path = right_angle();
    let budget = |faces: usize| Sweep {
        faces,
        ..along(4, 7)
    };
    assert_eq!(
        refused(&square(), &path, budget(27)),
        Some(Refused::Faces(28))
    );
    assert_eq!(
        refused(&square(), &path, budget(29)),
        Some(Refused::Faces(30))
    );
    assert_eq!(refused(&square(), &path, budget(30)), None);
}
