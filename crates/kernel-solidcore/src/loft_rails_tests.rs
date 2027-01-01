//! Guide rails on lofts (#201), checked against analytic solids: a rail bulging out from a loft
//! between two equal circles makes the solid of revolution of the rail, a stretching rail widens
//! squares one way only, two rails carry the sections between them, a sheet loft of lines follows
//! its rail, six rails around a cylinder make their solid of revolution, six rails carry a square
//! into a slot, a loft along a body's curved side cuts, joins and intersects it; and rails the loft cannot follow are refused.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cad_geom::det::DetMath;
use solidcraft_geom::ArcMap;
use solidcraft_geom::prelude::*;
use std::f64::consts::PI;

use solidcore_record::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

use crate::{KernelError, RailFit, extrude, loft, loft_sheet_with_rails, loft_with_rails, measure};

fn at(z: f64) -> Plane {
    Plane { origin: Vec3::new(0.0, 0.0, z), x: Vec3::X, y: Vec3::Y }
}

fn circle(r: f64) -> Loop2 {
    Loop2::circle(Vec2::ZERO, r)
}

fn square(h: f64) -> Loop2 {
    Loop2::polygon(&[Vec2::new(-h, -h), Vec2::new(h, -h), Vec2::new(h, h), Vec2::new(-h, h)])
}

/// The bulge of the rails: 0 at both ends, 1 halfway up the 40 mm loft.
fn bulge(z: f64) -> f64 {
    (PI * z / 40.0).det_sin()
}

/// A rail at angle `a` about the z axis, `r(z)` out from it, from z = 0 to z = 40.
fn around(a: f64, r: impl Fn(f64) -> f64) -> Vec<Vec3> {
    (0..=80).map(|i| f64::from(i) * 0.5).map(|z| Vec3::new(r(z) * a.det_cos(), r(z) * a.det_sin(), z)).collect()
}

/// A rail in the XZ plane at `x(z)`, from z = 0 to z = 40.
fn rail(x: impl Fn(f64) -> f64) -> Vec<Vec3> {
    (0..=80).map(|i| f64::from(i) * 0.5).map(|z| Vec3::new(x(z), 0.0, z)).collect()
}

fn close(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * b.abs()
}

/// The body's volume from a fine mesh.
fn volume(b: &crate::Body) -> f64 {
    b.volume_at(1e-4).unwrap()
}

#[test]
fn two_level_guides_beside_a_kept_side_do_not_enlarge_the_loft() {
    for mirror in [1.0, -1.0] {
        let outline =
            |h: f64| Loop2::polygon(&[Vec2::new(mirror * h, -h), Vec2::new(mirror * h, h), Vec2::new(-mirror * h, h), Vec2::new(-mirror * h, -h)]);
        let sections = [(at(0.0), outline(100.0)), (at(400.0), outline(60.0))];
        let rails = [
            vec![Vec3::new(mirror * 72.0, 100.0, 0.0), Vec3::new(-mirror * 14.4, -60.0, 400.0)],
            vec![Vec3::new(-mirror * 100.0, -48.0, 0.0), Vec3::new(-mirror * 60.0, -6.0, 400.0)],
        ];
        for fit in [RailFit::Scale, RailFit::Stretch] {
            let body = loft_with_rails(&sections, &rails, fit).unwrap_or_else(|e| panic!("mirror {mirror}, {fit:?}: {e:?}"));
            let got = measure(&body).unwrap_or_else(|e| panic!("mirror {mirror}, {fit:?}: measure: {e:?}")).volume;
            // For scale, A(f)=4|r|²/(X²+Y²); the three rational pieces and
            // their integral are derived in solidcore/tests/loft_rails.rs. Each area
            // is <= 200², so V <= 200²*400. Stretch has determinant |r|/|a|,
            // the geometric mean of the plain and scaled areas, also <= 200².
            assert!(got > 0.0 && got < 16_000_000.0, "mirror {mirror}, {fit:?}: volume {got}");
        }
    }
}

/// Two equal trapezoids 200 mm apart, the upper one moved aside. The first rail's guided point
/// goes round the corner from the top edge onto the slanted side (wire parameter 2.22 to 3.25),
/// past the second one's (2.58 to 2.91), at 0.36 / 0.70 = 18/35 of the height. The rails are
/// 9.79 mm apart there, so the stretch, |r| / |a| for the chords r between the rails and a between
/// their points, has no size: a thousandth of the height to either side it is 254, turned half
/// round from one side to the other. It is refused by name whichever way the outline runs,
/// mirrored or not, and in either order of the rails. One of the eight built a body of
/// 4,065,990 mm³ that passed every check, in a box round everything of
/// 104.9 x 72.5 x 200 = 1,521,050 mm³.
#[test]
fn stretch_rails_whose_guided_points_pass_apart_stay_refused() {
    for (mirror, turned, swapped) in [1.0, -1.0].into_iter().flat_map(|m| [(m, false, false), (m, false, true), (m, true, false), (m, true, true)]) {
        let outline = |mut corners: [[f64; 2]; 4]| {
            if turned {
                corners.reverse();
            }
            Loop2::polygon(&corners.map(|[x, y]| Vec2::new(mirror * x, y)))
        };
        let sections = [
            (at(0.0), outline([[-50.0, -35.0], [50.0, -35.0], [30.0, 35.0], [-25.0, 35.0]])),
            (at(200.0), outline([[-45.1, -32.5], [54.9, -32.5], [34.9, 37.5], [-20.1, 37.5]])),
        ];
        let mut rails = [
            vec![Vec3::new(mirror * 17.9, 35.0, 0.0), Vec3::new(-mirror * 26.35, 20.0, 200.0)],
            vec![Vec3::new(-mirror * 1.9, 35.0, 0.0), Vec3::new(-mirror * 15.15, 37.5, 200.0)],
        ];
        if swapped {
            rails.reverse();
        }
        for (fit, why) in [
            (RailFit::Scale, "guide rails pass each other round the sections between sections 1 and 2"),
            (RailFit::Stretch, "guide rails guide pass each other on the outline between section 1 and section 2 while the rails are apart"),
        ] {
            // checked as a feature's result is at its end
            let (made, _) = crate::validating(crate::Validation::EachStep, || loft_with_rails(&sections, &rails, fit));
            match made {
                Err(KernelError::Invalid(m)) => assert!(m.contains(why), "mirror {mirror}, turned {turned}, swapped {swapped}, {fit:?}: {m}"),
                Err(e) => panic!("mirror {mirror}, turned {turned}, swapped {swapped}, {fit:?}: {e:?}"),
                Ok(body) => panic!("mirror {mirror}, turned {turned}, swapped {swapped}, {fit:?}: a sound body of {} mm³", volume(&body)),
            }
        }
    }
}

/// Squares of 20 mm, 40 mm apart. One rail's point goes round a corner at half the height (wire
/// parameter 0.5 + f), after the other's on the side beyond it (1.75 to 1.6): they come within 2 mm
/// at the top and keep their order, so the stretch builds. The points are a = (10 - 20f, 15 - 3f)
/// apart, from f = 1/2 on (0, 25 - 23f), and the rails r = (10 - 10f, 15 - 13f). A stretch has the
/// plain area, 400, times |r| / |a|, so the volume is `16000 integral_0^1 |r| / |a| df` =
/// 13,419.70 mm³ (Simpson's rule on each half).
///
/// With the second rail ending 2.5 mm lower the points pass each other: 0.5 + f = 1.75 - 0.275f at
/// f = 50/51, where the rails are 10/51 (1, -1), 0.277 mm, apart. That is refused.
#[test]
fn stretch_rails_build_until_their_guided_points_pass() {
    for (mirror, turned, swapped) in [(1.0, false, false), (1.0, true, true), (-1.0, false, true), (-1.0, true, false)] {
        let mut corners = [[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]];
        if turned {
            corners.reverse();
        }
        let outline = Loop2::polygon(&corners.map(|[x, y]| Vec2::new(mirror * x, y)));
        let sections = [(at(0.0), outline.clone()), (at(40.0), outline)];
        let made = |end: f64| {
            let mut rails = [
                vec![Vec3::new(0.0, -10.0, 0.0), Vec3::new(mirror * 10.0, 0.0, 40.0)],
                vec![Vec3::new(mirror * 10.0, 5.0, 0.0), Vec3::new(mirror * 10.0, end, 40.0)],
            ];
            if swapped {
                rails.reverse();
            }
            loft_with_rails(&sections, &rails, RailFit::Stretch)
        };
        let before = made(2.0).unwrap_or_else(|e| panic!("mirror {mirror}, turned {turned}, swapped {swapped}: {e:?}"));
        let got = measure(&before).unwrap().volume;
        assert!(close(got, 13_419.70, 0.01), "mirror {mirror}, turned {turned}, swapped {swapped}: volume {got}");
        match made(-0.5) {
            Err(KernelError::Invalid(m)) => assert!(m.contains("pass each other on the outline"), "{m}"),
            other => panic!("mirror {mirror}, turned {turned}, swapped {swapped}: {other:?}"),
        }
    }
}

/// The volume between a polygon at z = 0 and the same one scaled and moved at z = `height`, turned
/// and stretched in between along two straight rails, worked out by hand. At the fraction f of the
/// height the plain section is the blend of the two, of area `A (1 - f + k f)²` for the first one's
/// area A and the scale k. Its two guided points, at the wire parameters `g` (straight from one end
/// to the other, on past 0 round the outline), are a apart and the rails r. Turned and stretched in
/// its plane so that the points land on the rails it has the area times |r| / |a|, so the volume is
/// `height integral_0^1 A (1 - f + k f)² |r| / |a| df` (the midpoint rule on 20,000 parts).
fn stretched_volume(sections: [&[[f64; 2]]; 2], height: f64, rails: [[[f64; 2]; 2]; 2], g: [[f64; 2]; 2]) -> f64 {
    let blend = |[p, q]: [[f64; 2]; 2], f: f64| Vec2::new(p[0] + f * (q[0] - p[0]), p[1] + f * (q[1] - p[1]));
    let n = sections[0].len();
    let corner = |k: usize, f: f64| blend([sections[0][k % n], sections[1][k % n]], f);
    let guided = |[start, end]: [f64; 2], f: f64| {
        let at = (start + f * (end - start)).rem_euclid(n as f64);
        let (side, along) = (at as usize, at.fract());
        corner(side, f) * (1.0 - along) + corner(side + 1, f) * along
    };
    let area = |f: f64| {
        let twice: f64 = (0..n).map(|k| (corner(k, f), corner(k + 1, f))).map(|(p, q)| p.x * q.y - p.y * q.x).sum();
        0.5 * twice.abs()
    };
    let parts = 20_000;
    let sum: f64 = (0..parts)
        .map(|i| (f64::from(i) + 0.5) / f64::from(parts))
        .map(|f| {
            let between = (blend(rails[1], f) - blend(rails[0], f)).len();
            area(f) * between / (guided(g[1], f) - guided(g[0], f)).len()
        })
        .sum();
    height * sum / f64::from(parts)
}

/// The loft of [`stretched_volume`].
fn stretched(sections: [&[[f64; 2]]; 2], height: f64, rails: [[[f64; 2]; 2]; 2]) -> crate::Body {
    let outline = |s: &[[f64; 2]]| Loop2::polygon(&s.iter().map(|&[x, y]| Vec2::new(x, y)).collect::<Vec<_>>());
    let sections = [(at(0.0), outline(sections[0])), (at(height), outline(sections[1]))];
    let rails = rails.map(|[[a, b], [c, d]]| vec![Vec3::new(a, b, 0.0), Vec3::new(c, d, height)]);
    loft_with_rails(&sections, &rails, RailFit::Stretch).unwrap()
}

/// Two lofts whose rails turn the section by 55 and 70 degrees, much of it back again near the top.
/// Stations turned about the loft's direction, which leans 16 and 10 degrees from the sections'
/// normal, tipped out of the sections' planes: the walls went past the top section, and the
/// volumes were 247,402 and 52,564,986 mm³. More such stations close in on 3 % too little and
/// 1 % too much; turned in the sections' planes they are right.
#[test]
fn stretch_rails_that_turn_the_loft_far_keep_its_sections_in_their_planes() {
    let triangles: [&[[f64; 2]]; 2] = [&[[-50.0, -40.0], [50.0, -40.0], [10.0, 45.0]], &[[-61.3, -16.9], [18.7, -16.9], [-13.3, 51.1]]];
    let squares: [&[[f64; 2]]; 2] = [
        &[[-200.0, -200.0], [200.0, -200.0], [200.0, 200.0], [-200.0, 200.0]],
        &[[-101.8, -201.8], [218.2, -201.8], [218.2, 118.2], [-101.8, 118.2]],
    ];
    let cases = [
        // Up the third side, from 26.82 / 60 to 25.392 / 48 of it, and from 54.3 / 100 of the first
        // side back round the corner to 27.648 / 48 of the third.
        (
            triangles,
            100.0,
            [[[-16.82, 7.005], [-38.692, 15.128]], [[4.3, -40.0], [-40.948, 11.932]]],
            [[2.0 + 26.82 / 60.0, 2.0 + 25.392 / 48.0], [0.543, 27.648 / 48.0 - 1.0]],
            255_221.0,
        ),
        // Along the first side, and from the second round the corner onto the first.
        (
            squares,
            400.0,
            [[[136.8, -200.0], [79.0, -201.8]], [[200.0, -11.2], [85.08, -201.8]]],
            [[336.8 / 400.0, 180.8 / 320.0], [1.0 + 188.8 / 400.0, 186.88 / 320.0]],
            51_874_191.0,
        ),
    ];
    for (sections, height, rails, g, said) in cases {
        let by_hand = stretched_volume(sections, height, rails, g);
        assert!(close(by_hand, said, 1e-5), "by hand {by_hand}, {said}");
        let body = stretched(sections, height, rails);
        let got = measure(&body).unwrap().volume;
        assert!(close(got, by_hand, 0.01), "volume {got}, by hand {by_hand}");
        assert_eq!(crate::validity::crossing(&body).unwrap(), None, "no edge runs through a wall");
    }
}

/// A triangle whose rails turn it by up to 0.71 radians from one even station to the next, and whose
/// stations turned about the loft's direction would be 0.85 % off its volume: each just within its
/// own limit. The skin through those stations would be 1.5 % off, so the loft is turned in its
/// sections' planes, through the 31 stations at each 1/32 of the height and the one at 3/5 of it,
/// where the second rail reaches a corner.
#[test]
fn stretch_rails_that_both_lean_and_turn_the_loft_keep_its_sections_in_their_planes() {
    let sections: [&[[f64; 2]]; 2] = [&[[-60.0, 190.0], [-200.0, 40.0], [-80.0, -175.0]], &[[-59.0, 216.0], [-185.0, 81.0], [-77.0, -112.5]]];
    // Along the first side, and from the second round the corner onto the first.
    let rails = [[[-172.0, 70.0], [-103.1, 168.75]], [[-92.0, -153.5], [-109.4, 162.0]]];
    let by_hand = stretched_volume(sections, 200.0, rails, [[0.8, 0.35], [1.9, 0.4]]);
    assert!(close(by_hand, 4_758_234.19, 1e-5), "{by_hand}");
    let body = stretched(sections, 200.0, rails);
    let got = measure(&body).unwrap().volume;
    assert!(close(got, by_hand, 0.005), "volume {got}, by hand {by_hand}");
    let rows = stretched_rows([sections[0].to_vec(), sections[1].to_vec()], 200.0, rails);
    assert_eq!((rows.curves.len(), rows.contacts.as_slice()), (34, [20].as_slice()));
}

/// The rows the loft of [`stretched_volume`] is made through, each side a curve of its own.
fn stretched_rows(sections: [Vec<[f64; 2]>; 2], height: f64, rails: [[[f64; 2]; 2]; 2]) -> crate::loft_rails::RailedRows {
    let section = |z: f64, s: &[[f64; 2]]| {
        let outline = Loop2::polygon(&s.iter().map(|&[x, y]| Vec2::new(x, y)).collect::<Vec<_>>());
        crate::loft_rails::Section::of(&at(z), &outline.segs, (0..s.len()).map(|k| vec![k]).collect()).unwrap()
    };
    let rails = rails.map(|[[a, b], [c, d]]| vec![Vec3::new(a, b, 0.0), Vec3::new(c, d, height)]);
    let both = [section(0.0, &sections[0]), section(height, &sections[1])];
    crate::loft_rails::railed_with_contacts(&both, true, false, &rails, RailFit::Stretch, false).unwrap()
}

/// The squares of [`stretch_rails_that_turn_the_loft_far_keep_its_sections_in_their_planes`], their
/// two sides no rail meets drawn in 125 pieces each: 252 curves. Its 66 rows would be 16,632 curves,
/// more than the 16,384 a loft takes, so it gets every other one of them. That leaves the 31 even
/// ones without the one at 17/32, which is 0.0003 of the height from the one at 59/111, where the
/// second rail reaches a corner, and the two sections.
#[test]
fn stretch_rails_add_no_more_stations_than_a_loft_takes() {
    let drawn = |[a, b, c, d]: [[f64; 2]; 4]| {
        let pieces =
            |p: [f64; 2], q: [f64; 2]| (0..125).map(move |i| f64::from(i) / 125.0).map(move |f| [p[0] + (q[0] - p[0]) * f, p[1] + (q[1] - p[1]) * f]);
        [a, b].into_iter().chain(pieces(c, d)).chain(pieces(d, a)).collect::<Vec<_>>()
    };
    let sections = [
        drawn([[-200.0, -200.0], [200.0, -200.0], [200.0, 200.0], [-200.0, 200.0]]),
        drawn([[-101.8, -201.8], [218.2, -201.8], [218.2, 118.2], [-101.8, 118.2]]),
    ];
    assert_eq!(sections[0].len(), 252);
    let rows = stretched_rows(sections, 400.0, [[[136.8, -200.0], [79.0, -201.8]], [[200.0, -11.2], [85.08, -201.8]]]);
    assert_eq!((rows.curves.len(), rows.contacts.as_slice()), (33, [17].as_slice()));
}

/// Where the rails turn the stretched stations over the whole height, a skin refused because its
/// walls run through each other is refused by the names of the sections. Another refusal keeps its
/// words, a sound loft stays, and so does everything where the rails turn nothing.
#[test]
fn stretched_walls_that_cross_are_refused_by_the_names_of_their_sections() {
    let rows = |turned: Option<&str>| crate::loft_rails::RailedRows {
        curves: Vec::new(),
        contacts: Vec::new(),
        numbers: Vec::new(),
        along: Vec::new(),
        turned: turned.map(String::from),
    };
    let crossed = || Err(KernelError::Failed(format!("loft: skin: {}", solidcore_ops::sweep::WALLS_CROSS)));
    let turned = rows(Some("section 1 and section 2"));
    for sheet in [false, true] {
        match turned.refuse_crossed(crossed(), sheet) {
            Err(KernelError::Invalid(m)) => assert!(m.contains("between section 1 and section 2 that its walls run through each other"), "{m}"),
            other => panic!("{other:?}"),
        }
        match turned.refuse_crossed(Err(KernelError::Failed("loft: another reason".into())), sheet) {
            Err(KernelError::Failed(m)) => assert_eq!(m, "loft: another reason"),
            other => panic!("{other:?}"),
        }
        assert!(matches!(rows(None).refuse_crossed(crossed(), sheet), Err(KernelError::Failed(_))));
    }
    let sound = loft(&[(at(0.0), square(10.0)), (at(40.0), square(10.0))]).unwrap();
    assert!(turned.refuse_crossed(Ok(sound), false).is_ok());
}

/// Squares of 100 and 80 mm, 200 mm apart and 5 mm aside, turned by no more than 4 degrees. The
/// stations are enough, so they stay as they were: the 15 even ones and the one at 4/5 of the
/// height, where the second rail reaches a corner, turned about the loft's direction. That loft is
/// 1,600,166 mm³, within 1/10,000 of the 1,600,022.68 mm³ by hand.
#[test]
fn stretch_rails_that_turn_the_loft_gently_keep_its_stations() {
    let sections: [&[[f64; 2]]; 2] =
        [&[[-50.0, -50.0], [50.0, -50.0], [50.0, 50.0], [-50.0, 50.0]], &[[-35.0, -40.0], [45.0, -40.0], [45.0, 40.0], [-35.0, 40.0]]];
    let rails = [[[-30.0, -50.0], [-15.0, -40.0]], [[50.0, -30.0], [41.0, -40.0]]];
    let by_hand = stretched_volume(sections, 200.0, rails, [[0.2, 0.25], [1.2, 0.95]]);
    assert!(close(by_hand, 1_600_022.68, 1e-6), "{by_hand}");
    let got = measure(&stretched(sections, 200.0, rails)).unwrap().volume;
    assert!((got - 1_600_166.0).abs() < 20.0, "{got}");

    let rows = stretched_rows([sections[0].to_vec(), sections[1].to_vec()], 200.0, rails);
    let want: Vec<f64> = (0..=12).map(|i| f64::from(i) / 16.0).chain([0.8]).chain((13..=16).map(|i| f64::from(i) / 16.0)).collect();
    assert_eq!(rows.contacts, [13]);
    assert_eq!(rows.along.len(), want.len());
    assert!(rows.along.iter().zip(&want).all(|(a, b)| (a - b).abs() < 1e-9), "{:?}", rows.along);
}

/// Three squares of 20 mm, 40 mm apart. Up to the middle one both rails run straight up; from there
/// one goes round the corner (wire parameter 0.5 + f) and the other down the side beyond it
/// (1.75 - 0.65f), so their points pass each other at f = 25/33, where the rails are
/// 80/33 (1, -1), 3.43 mm, apart. The refusal names those two sections by their numbers as given,
/// for the solid and the sheet, with the sections listed from either end.
///
/// Between two squares, rails along the lower side whose points meet at 0.4 of the height are
/// refused too where one of them is bent 0.96 mm outwards there.
#[test]
fn stretch_rails_that_pass_apart_name_the_sections_they_pass_between() {
    let refused = |made: crate::Result<crate::Body>, between: &str, case: &str| match made {
        Err(KernelError::Invalid(m)) => {
            assert!(m.contains(&format!("pass each other on the outline between {between} while the rails are apart")), "{case}: {m}");
        }
        other => panic!("{case}: {other:?}"),
    };
    let rails = [
        vec![Vec3::new(0.0, -10.0, 0.0), Vec3::new(0.0, -10.0, 40.0), Vec3::new(10.0, 0.0, 80.0)],
        vec![Vec3::new(10.0, 5.0, 0.0), Vec3::new(10.0, 5.0, 40.0), Vec3::new(10.0, -8.0, 80.0)],
    ];
    for (heights, between) in [([0.0, 40.0, 80.0], "section 2 and section 3"), ([80.0, 40.0, 0.0], "section 1 and section 2")] {
        let sections = heights.map(|z| (at(z), square(10.0)));
        refused(loft_with_rails(&sections, &rails, RailFit::Stretch), between, "solid");
        let sheet = heights.map(|z| (at(z), square(10.0).segs));
        refused(loft_sheet_with_rails(&sheet, &rails, RailFit::Stretch), between, "sheet");
    }

    let sections = [(at(0.0), square(10.0)), (at(40.0), square(10.0))];
    let along = vec![Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, -10.0, 40.0)];
    let bent = (0..=40).map(|i| f64::from(i) / 40.0).map(|f| Vec3::new(-5.0 * f, -10.0 - 4.0 * f * (1.0 - f), 40.0 * f)).collect();
    refused(loft_with_rails(&sections, &[along, bent], RailFit::Stretch), "section 1 and section 2", "bent");
}

/// Squares of 100 and 80 mm, 300 mm apart. The moving guide's wire parameter is 0.92 + 1.28 f,
/// so it reaches a corner at f = 1/16, where an even station stands too, but for rounding.
/// Two rows so close refused the loft.
///
/// The other guide is at 2.92 - 0.17 f. On a square of half width 1 the guides are
/// (X, Y) = (2, 1.68 + 2.22 f) apart, then (2.16 - 2.56 f, 1.84 - 0.34 f), then from f = 27/32
/// (0, 4 - 2.9 f), and the rails r = (100 - 100 f, 84 - 40 f). The volume is
/// `1200 integral_0^1 |r|²/(X²+Y²) df` = 2,116,202.28 mm³.
#[test]
fn a_guide_at_a_corner_on_an_even_station_still_lofts() {
    let outline = |h: f64| Loop2::polygon(&[Vec2::new(h, -h), Vec2::new(h, h), Vec2::new(-h, h), Vec2::new(-h, -h)]);
    let sections = [(at(0.0), outline(50.0)), (at(300.0), outline(40.0))];
    let rails = [vec![Vec3::new(50.0, 42.0, 0.0), Vec3::new(-40.0, 24.0, 300.0)], vec![Vec3::new(-50.0, -42.0, 0.0), Vec3::new(-40.0, -20.0, 300.0)]];
    let body = loft_with_rails(&sections, &rails, RailFit::Scale).unwrap();
    let got = measure(&body).unwrap().volume;
    assert!((got - 2_116_202.28).abs() < 2_000.0, "{got}");
}

/// How many walls run along each side of a loft's two square `sections`, every wall asked for its
/// line. A side of the first section runs to the same side of the last, so a wall's name is one side
/// of each: side `s` and side `s + 4`, the sides being numbered on through both.
///
/// The name has to come from how the skin was made. A strip between two contacts reaches neither
/// section, the sections turn on the way, and at a corner two strips meet, so what lies near a wall
/// can be another side's. A mirrored part has its sections the other way round, and the same names.
/// So the names are checked against how the walls join, all the way up:
/// - an edge on a section (or a sheet's free end) is that side as drawn,
/// - an edge between two strips of one side has the same name on both,
/// - any other edge between walls runs up a corner, between neighbouring sides.
fn walls_of_each_side(b: &crate::Body, sections: &[(Plane, Loop2)]) -> [usize; 4] {
    use crate::history::FaceOrigin;
    let sides: Vec<Option<usize>> = b
        .history()
        .unwrap()
        .faces
        .iter()
        .map(|f| match f.origins.as_slice() {
            [FaceOrigin::Cap { .. }] => None,
            [FaceOrigin::Profile { segment: first }, FaceOrigin::Profile { segment: last }] if *first < 4 && *last == first + 4 => Some(*first),
            other => panic!("a wall of one side of each section: {other:?}"),
        })
        .collect();
    let of_side = [0, 1, 2, 3].map(|s| sides.iter().filter(|side| **side == Some(s)).count());
    let record = b.record();
    let (mut on_sections, mut across, mut up) = (0, 0, 0);
    for e in &record.edges {
        let beside: Vec<usize> = e.uses.iter().filter_map(|u| sides[u.face as usize]).collect();
        match beside.as_slice() {
            [side] => {
                let [p, q] = e.vertices.map(|v| crate::body::v3(record.vertices[v as usize].point));
                let drawn = |(plane, outline): &(Plane, Loop2)| plane.to_world(outline.segs[*side].point_at(0.5));
                assert!(sections.iter().any(|s| drawn(s).dist((p + q) * 0.5) < 1e-6), "side {side}: {p:?} {q:?}");
                on_sections += 1;
            }
            [one, other] if one == other => across += 1,
            [one, other] => {
                assert!((one + 1) % 4 == *other || (other + 1) % 4 == *one, "sides {one} and {other} share an edge");
                up += 1;
            }
            _ => panic!("an edge of no wall: {beside:?}"),
        }
    }
    let walls: usize = of_side.iter().sum();
    assert_eq!((on_sections, across, up), (8, walls - 4, walls));
    of_side
}

/// Cyclically turn the axes of the reported part at one tenth size: (x,y,z)->(z,x,y), as made
/// and mirrored in x. Similarity preserves the area ratio 4|r|²/(X²+Y²), and volume scales by
/// 1/1000, so the scale volume stays below 16,000 mm³. The neighbouring fixed contacts give
/// `40 integral_0^1 4(10-4f)² df` = 31,360/3 mm³ exactly. Two contact events give
/// three strips per wall (twelve walls, two caps); the old smooth skin had four walls.
#[test]
fn a_turned_rail_loft_splits_at_contacts_and_keeps_its_neighbour() {
    for (mirror, neighbour) in [(1.0, false), (1.0, true), (-1.0, false), (-1.0, true)] {
        let point = |x: f64, y: f64, z: f64| Vec3::new(z, mirror * x, y);
        let plane = |z: f64| Plane { origin: point(0.0, 0.0, z), x: Vec3::Y, y: Vec3::Z };
        let outline =
            |h: f64| Loop2::polygon(&[Vec2::new(mirror * h, -h), Vec2::new(mirror * h, h), Vec2::new(-mirror * h, h), Vec2::new(-mirror * h, -h)]);
        let sections = [(plane(0.0), outline(10.0)), (plane(40.0), outline(6.0))];
        let moving_end = if neighbour { point(4.32, 6.0, 40.0) } else { point(-1.44, -6.0, 40.0) };
        let kept_end = if neighbour { point(-6.0, -2.88, 40.0) } else { point(-6.0, -0.6, 40.0) };
        // The rail order is exchanged too: it must not choose different corner events.
        let rails = [vec![point(-10.0, -4.8, 0.0), kept_end], vec![point(7.2, 10.0, 0.0), moving_end]];
        let body = loft_with_rails(&sections, &rails, RailFit::Scale).unwrap();
        assert_eq!(body.face_count(), if neighbour { 6 } else { 14 });
        // Every strip keeps the name of the side it runs along.
        let strips = if neighbour { 1 } else { 3 };
        assert_eq!(walls_of_each_side(&body, &sections), [strips; 4], "mirror {mirror}");
        let got = measure(&body).unwrap().volume;
        if neighbour {
            assert!(close(got, 31_360.0 / 3.0, 1e-6), "mirror {mirror}: {got}");
        } else {
            assert!(got > 0.0 && got < 16_000.0, "mirror {mirror}: {got}");
        }
        let sheet_sections: Vec<_> = sections.iter().map(|(plane, outline)| (*plane, outline.segs.clone())).collect();
        let sheet = loft_sheet_with_rails(&sheet_sections, &rails, RailFit::Scale).unwrap();
        assert_eq!(sheet.face_count(), if neighbour { 4 } else { 12 });
        assert_eq!(walls_of_each_side(&sheet, &sections), [strips; 4], "mirror {mirror}");
    }
}

/// The sheet of the part above leaves each section as its own end piece does, also where a guide
/// passes a corner just past the section (7/88 of the way up): a skin smooth across the corner
/// would leave it another way.
///
/// In the sections' plane, points as complex numbers, a station is the plain one, its half width
/// h = 10 - 4f, moved by z -> p + (r/a)(z - c): c and d are the points guided, a = c - d, and p and
/// q the rails' points, r = p - q. At a section p = c and q = d, so there a side's middle m moves at
/// p' - c' + (r' - a')/a (m - c) + m', with m' = -4m/h, and up at 40, all per the whole height.
/// The moving guide is at c = h (0.72 + 3.52f, 1) at the start and h (-0.24 + 3.52(1 - f), -1) at
/// the end, the kept one at d = h (-1, -0.48 + 0.38f).
#[test]
fn a_split_sheet_leaves_its_sections_as_its_end_pieces_do() {
    let outline = |h: f64| Loop2::polygon(&[Vec2::new(h, -h), Vec2::new(h, h), Vec2::new(-h, h), Vec2::new(-h, -h)]).segs;
    let sections = [(at(0.0), outline(10.0)), (at(40.0), outline(6.0))];
    let rails = [vec![Vec3::new(7.2, 10.0, 0.0), Vec3::new(-1.44, -6.0, 40.0)], vec![Vec3::new(-10.0, -4.8, 0.0), Vec3::new(-6.0, -0.6, 40.0)]];
    let frames = crate::loft_sheet_end_frames(&sections, &[], &rails, RailFit::Scale, &crate::LoftShape::default()).unwrap();
    let times = |a: Vec2, b: Vec2| Vec2::new(a.x * b.x - a.y * b.y, a.x * b.y + a.y * b.x);
    let over = |a: Vec2, b: Vec2| times(a, Vec2::new(b.x, -b.y)) * (1.0 / b.dot(b));
    let (p_, q_) = (Vec2::new(-8.64, -16.0), Vec2::new(4.0, 4.2));
    // The half width, into the loft (up or down), c, c', d and d'.
    let ends = [
        (10.0, 1.0, [Vec2::new(7.2, 10.0), Vec2::new(32.32, -4.0), Vec2::new(-10.0, -4.8), Vec2::new(4.0, 5.72)]),
        (6.0, -1.0, [Vec2::new(-1.44, -6.0), Vec2::new(-20.16, 4.0), Vec2::new(-6.0, -0.6), Vec2::new(4.0, 2.68)]),
    ];
    for (frame, (h, into, [c, c_, d, d_])) in frames.iter().zip(ends) {
        let m = Vec2::new(frame.foot.x, frame.foot.y);
        assert!((m.x.abs() + m.y.abs() - h).abs() < 1e-6 && m.x.abs().min(m.y.abs()) < 1e-6, "no side's middle: {m:?}");
        let turn = over((p_ - q_) - (c_ - d_), c - d);
        let moves = p_ - c_ + times(turn, m - c) + m * (-4.0 / h);
        let want = Vec3::new(moves.x, moves.y, 40.0) * into;
        let off = frame.leaving.dot(want.normalized().unwrap());
        assert!(off > 5.0_f64.to_radians().det_cos(), "h {h}: leaves along {:?}, {want:?}", frame.leaving);
        // The first piece is so short that its parameter runs as the height does. The last one's
        // runs by how far its rows are apart.
        if h > 6.0 {
            assert!(close(frame.speed, want.len(), 0.1), "speed {}, {}", frame.speed, want.len());
        }
    }
}

/// How far `p` is from the nearest face's surface of the body.
fn off(b: &crate::Body, p: Vec3) -> f64 {
    off_faces(b, p, |_| true)
}

/// How far `p` is from the nearest curved face's surface of the body: a loft's walls, its planar
/// caps left out.
pub(crate) fn off_walls(b: &crate::Body, p: Vec3) -> f64 {
    use solidcore_record::brep as rb;
    off_faces(b, p, |s| !matches!(s, rb::Surface::Plane { .. } | rb::Surface::PlaneThrough { .. }))
}

/// How far `p` is from the nearest surface of the body's faces that `keep` takes (by the face's
/// own surface, its NURBS where it has one).
fn off_faces(b: &crate::Body, p: Vec3, keep: impl Fn(&solidcore_record::brep::Surface) -> bool) -> f64 {
    b.record()
        .faces
        .iter()
        .filter(|f| keep(f.nurbs.as_deref().unwrap_or(&f.surface)))
        .filter_map(|f| {
            let s = solidcore_ops::eval_surface::ExactSurface::new(&f.surface).ok()?;
            let uv = s.project(p, None, f64::INFINITY)?;
            Some(s.point(uv)?.dist(p))
        })
        .fold(f64::INFINITY, f64::min)
}

/// A rail straight up the side of a loft between equal circles changes nothing: the plain loft
/// (the cylinder, to the accuracy of its fitted circles).
#[test]
fn a_straight_rail_up_a_cylinder_leaves_it_a_cylinder() {
    let sections = [(at(0.0), circle(10.0)), (at(40.0), circle(10.0))];
    let b = loft_with_rails(&sections, &[rail(|_| 10.0)], RailFit::Scale).unwrap();
    let m = measure(&b).unwrap();
    let plain = measure(&loft(&sections).unwrap()).unwrap();
    assert!(close(m.volume, 4000.0 * PI, 1e-3), "volume {} vs {}", m.volume, 4000.0 * PI);
    assert!(close(m.volume, plain.volume, 1e-6), "{} vs the plain loft's {}", m.volume, plain.volume);
}

/// A rail bulging out to radius 15 halfway up turns the loft into the rail's solid of
/// revolution: circles of radius r = 10 + 5 sin(πz/40), volume π∫r² = 4500π + 8000. The sections
/// stay exactly as drawn, and three sections give the same solid.
#[test]
fn a_bulging_rail_makes_the_solid_of_revolution_of_the_rail() {
    let want = 4500.0 * PI + 8000.0;
    let r = rail(|z| 10.0 + 5.0 * bulge(z));
    for sections in
        [vec![(at(0.0), circle(10.0)), (at(40.0), circle(10.0))], vec![(at(0.0), circle(10.0)), (at(20.0), circle(15.0)), (at(40.0), circle(10.0))]]
    {
        let b = loft_with_rails(&sections, std::slice::from_ref(&r), RailFit::Scale).unwrap();
        let m = measure(&b).unwrap();
        assert!(close(volume(&b), want, 1e-4), "{} sections: volume {} vs {want}", sections.len(), volume(&b));
        // The loft runs through the rail.
        let worst = r.iter().map(|p| off(&b, *p)).fold(0.0, f64::max);
        assert!(worst < 1e-3, "{} sections: the rail is {worst} mm off the loft", sections.len());
        assert!((m.bbox.max.x - 15.0).abs() < 1e-2 && (m.bbox.max.y - 15.0).abs() < 1e-2, "{:?}", m.bbox);
        assert!(m.bbox.min.z.abs() < 1e-9 && (m.bbox.max.z - 40.0).abs() < 1e-9, "{:?}", m.bbox);
    }
    // The sections given the other way round: the same solid.
    let flipped = [(at(40.0), circle(10.0)), (at(0.0), circle(10.0))];
    let v = volume(&loft_with_rails(&flipped, &[r], RailFit::Scale).unwrap());
    assert!(close(v, want, 1e-4), "reversed: volume {v} vs {want}");
}

/// The end on the first section wins even when the other rail end is closer to its centroid.
#[test]
fn a_rail_is_oriented_by_its_first_section_not_its_centroid() {
    let sections = [
        (Plane { origin: Vec3::new(100.0, 0.0, 0.0), x: Vec3::X, y: Vec3::Z }, circle(100.0)),
        (Plane { origin: Vec3::new(100.0, 27.0, 0.0), x: Vec3::X, y: Vec3::Z }, circle(75.0)),
    ];
    let r = [Vec3::ZERO, Vec3::new(25.0, 27.0, 0.0)];
    let b = loft_with_rails(&sections, &[r.to_vec()], RailFit::Scale).unwrap();
    let worst = r.iter().map(|p| off(&b, *p)).fold(0.0, f64::max);
    assert!(worst < 1e-2, "the rail is {worst} mm off the loft");
}

/// A rail from the middle of a square's side bulging out by 5: stretching widens the squares
/// only across to the rail (sections 2w × 10 with w = 5 + 5 sin, volume 4000 + 8000/π); scaling
/// grows them both ways (sections (2w)², volume 6000 + 16000/π).
#[test]
fn a_stretching_rail_widens_squares_one_way_and_a_scaling_one_both() {
    let sections = [(at(0.0), square(5.0)), (at(40.0), square(5.0))];
    let r = rail(|z| 5.0 + 5.0 * bulge(z));
    let b = loft_with_rails(&sections, std::slice::from_ref(&r), RailFit::Stretch).unwrap();
    let stretched = measure(&b).unwrap();
    let want = 4000.0 + 8000.0 / PI;
    assert!(close(volume(&b), want, 1e-4), "stretched: volume {} vs {want}", volume(&b));
    assert!((stretched.bbox.max.x - 10.0).abs() < 1e-2 && (stretched.bbox.max.y - 5.0).abs() < 1e-6, "{:?}", stretched.bbox);
    let b = loft_with_rails(&sections, &[r], RailFit::Scale).unwrap();
    let scaled = measure(&b).unwrap();
    let want = 6000.0 + 16000.0 / PI;
    assert!(close(volume(&b), want, 1e-4), "scaled: volume {} vs {want}", volume(&b));
    assert!((scaled.bbox.max.y - 10.0).abs() < 1e-2, "{:?}", scaled.bbox);
}

/// Two rails, one straight up a square's side and one bulging out from the opposite side: the
/// sections run between them, 10 + 5 sin wide. Stretching keeps their depth (volume
/// 4000 + 4000/π); scaling sizes it too (sections (10 + 5 sin)², volume 4500 + 8000/π).
#[test]
fn two_rails_carry_the_sections_between_them() {
    let sections = [(at(0.0), square(5.0)), (at(40.0), square(5.0))];
    let rails = [rail(|_| -5.0), rail(|z| 5.0 + 5.0 * bulge(z))];
    let b = loft_with_rails(&sections, &rails, RailFit::Stretch).unwrap();
    let stretched = measure(&b).unwrap();
    let want = 4000.0 + 4000.0 / PI;
    assert!(close(volume(&b), want, 1e-4), "stretched: volume {} vs {want}", volume(&b));
    for r in &rails {
        let worst = r.iter().map(|p| off(&b, *p)).fold(0.0, f64::max);
        assert!(worst < 1e-3, "a rail is {worst} mm off the loft");
    }
    assert!((stretched.bbox.min.x + 5.0).abs() < 1e-6 && (stretched.bbox.max.x - 10.0).abs() < 1e-2, "{:?}", stretched.bbox);
    let v = volume(&loft_with_rails(&sections, &rails, RailFit::Scale).unwrap());
    let want = 4500.0 + 8000.0 / PI;
    assert!(close(v, want, 1e-4), "scaled: volume {v} vs {want}");
}

/// Two rails that run 5 mm on past the last of three sections (#17238), bulging out to radius 15
/// halfway up: they meet the last section where they cross its plane, and the loft ends there,
/// the solid of revolution of the rails (volume 4500π + 8000), as rails that end at it make.
#[test]
fn rails_that_run_on_past_the_last_section_meet_it_where_they_cross_it() {
    let want = 4500.0 * PI + 8000.0;
    let sections = [(at(0.0), circle(10.0)), (at(20.0), circle(15.0)), (at(40.0), circle(10.0))];
    let longer =
        |side: f64| -> Vec<Vec3> { (0..=90).map(|i| f64::from(i) * 0.5).map(|z| Vec3::new(side * (10.0 + 5.0 * bulge(z)), 0.0, z)).collect() };
    let b = loft_with_rails(&sections, &[longer(1.0), longer(-1.0)], RailFit::Scale).unwrap();
    let ending = [rail(|z| 10.0 + 5.0 * bulge(z)), rail(|z| -10.0 - 5.0 * bulge(z))];
    let ended = volume(&loft_with_rails(&sections, &ending, RailFit::Scale).unwrap());
    assert!(close(volume(&b), want, 1e-4), "volume {} vs {want}", volume(&b));
    assert!(close(volume(&b), ended, 1e-9), "volume {} vs {ended} with rails that end at the last section", volume(&b));
    let m = measure(&b).unwrap();
    assert!(m.bbox.min.z.abs() < 1e-9 && (m.bbox.max.z - 40.0).abs() < 1e-9, "{:?}", m.bbox);
}

/// A sheet lofted between two 20 mm lines with a rail from one end bulging out by 5: the lines
/// between grow about their middles, 2(10 + 5 sin) long; area 800 + 800/π.
#[test]
fn a_sheet_loft_of_lines_follows_its_rail() {
    let line = vec![Seg2::Line { a: Vec2::new(-10.0, 0.0), b: Vec2::new(10.0, 0.0) }];
    let sections = [(at(0.0), line.clone()), (at(40.0), line)];
    let b = loft_sheet_with_rails(&sections, &[rail(|z| 10.0 + 5.0 * bulge(z))], RailFit::Scale).unwrap();
    let m = measure(&b).unwrap();
    let want = 800.0 + 800.0 / PI;
    let worst = rail(|z| 10.0 + 5.0 * bulge(z)).iter().map(|p| off(&b, *p)).fold(0.0, f64::max);
    assert!(worst < 1e-3, "the rail is {worst} mm off the sheet");
    assert!(close(m.area, want, 1e-3), "area {} vs {want}", m.area);
    assert!((m.bbox.max.x - 15.0).abs() < 1e-2 && (m.bbox.min.x + 15.0).abs() < 1e-2, "{:?}", m.bbox);
}

/// A section that is one straight line lies in every plane through it, so the plane of the
/// sketch it was drawn in says nothing about the loft. Here the bow's line is drawn on XZ, the
/// plane the keel rail lies in; the loft still follows both rails, from either end, and stays
/// between its two sections (#4056).
#[test]
fn a_line_section_drawn_in_a_rails_plane_still_takes_the_rail() {
    let stern = (
        Plane { origin: Vec3::new(100.0, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z },
        vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(30.0, 5.0) }, Seg2::Line { a: Vec2::new(30.0, 5.0), b: Vec2::new(40.0, 20.0) }],
    );
    // XZ's y runs down world Z: the bow line rises from the keel to the sheer at x = 0.
    let bow = (Plane::XZ, vec![Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(0.0, -20.0) }]);
    let keel: Vec<Vec3> = (0..=50).map(|i| Vec3::new(f64::from(i) * 2.0, 0.0, 0.0)).collect();
    let sheer: Vec<Vec3> = (0..=50).map(|i| Vec3::new(f64::from(i) * 2.0, (f64::from(i) * PI / 100.0).det_sin() * 40.0, 20.0)).collect();
    for sections in [[stern.clone(), bow.clone()], [bow.clone(), stern.clone()]] {
        let b = loft_sheet_with_rails(&sections, &[keel.clone(), sheer.clone()], RailFit::Scale).unwrap();
        let worst = keel.iter().chain(&sheer).map(|p| off(&b, *p)).fold(0.0, f64::max);
        assert!(worst < 1e-2, "a rail is {worst} mm off the sheet");
        let m = measure(&b).unwrap();
        assert!(m.bbox.min.x > -1e-3 && m.bbox.max.x < 100.0 + 1e-3, "{:?}", m.bbox);
    }
}

/// A rail that misses a section names it by its number as the sections are given, and names the
/// rail, whichever way the sections run (#36713): four circles going down are lofted last first,
/// and the refusal named the third one given as section 2.
#[test]
fn a_rail_that_misses_a_section_names_it_as_given() {
    for dz in [-20.0, 20.0] {
        let sections: Vec<(Plane, Loop2)> = (0..4).map(|k| (at(dz * f64::from(k)), circle(10.0))).collect();
        let miss = |k: i32| if k == 2 { 12.0 } else { 10.0 };
        let crossing: Vec<Vec3> = (0..4).map(|k| Vec3::new(miss(k), 0.0, dz * f64::from(k))).collect();
        // On the far side of every circle, so the two rails never meet a section at one point.
        let on: Vec<Vec3> = (0..=120).map(|i| Vec3::new(-10.0, 0.0, dz.signum() * f64::from(i) * 0.5)).collect();
        for (rails, which) in [(vec![crossing.clone()], 1), (vec![on.clone(), crossing.clone()], 2)] {
            match loft_with_rails(&sections, &rails, RailFit::Scale) {
                Err(KernelError::Invalid(m)) => {
                    assert!(m.contains(&format!("guide rail {which} crosses section 3's plane 2.000 mm")), "{dz} rail {which}: {m}");
                }
                other => panic!("{dz} rail {which}: {other:?}"),
            }
        }
    }
}

/// Rails the loft cannot follow are refused, saying why: one that starts off the first section,
/// one that stops short of the last, two of three rails on one point, seventeen rails, a third
/// rail off a section, and one up the middle of a sheet loft's lines.
#[test]
fn rails_the_loft_cannot_follow_are_refused() {
    let sections = [(at(0.0), circle(10.0)), (at(40.0), circle(10.0))];
    let refused = |rails: &[Vec<Vec3>]| match loft_with_rails(&sections, rails, RailFit::Scale) {
        Err(KernelError::Invalid(m)) => m,
        other => panic!("{other:?}"),
    };
    assert!(refused(&[rail(|_| 12.0)]).contains("section 1"), "{}", refused(&[rail(|_| 12.0)]));
    let short: Vec<Vec3> = rail(|_| 10.0).into_iter().filter(|p| p.z <= 30.0).collect();
    let m = refused(&[short]);
    assert!(m.contains("does not reach section 2"), "{m}");
    let m = refused(&[rail(|_| 10.0), rail(|_| -10.0), rail(|_| 10.0)]);
    assert!(m.contains("the guide rails meet a section at the same point"), "{m}");
    let many: Vec<Vec<Vec3>> = (0..17).map(|k| around(f64::from(k) * 2.0 * PI / 17.0, |_| 10.0)).collect();
    let m = refused(&many);
    assert!(m.contains("1…16"), "{m}");
    // With three or more, solidcore words the refusal (the rail is not numbered).
    let m = refused(&[around(0.0, |_| 10.0), around(2.0, |_| 10.0), around(4.0, |_| 12.0)]);
    assert!(m.contains("a guide rail crosses a section's plane away from its curves"), "{m}");
    let line = vec![Seg2::Line { a: Vec2::new(-10.0, 0.0), b: Vec2::new(10.0, 0.0) }];
    match loft_sheet_with_rails(&[(at(0.0), line.clone()), (at(40.0), line)], &[rail(|_| 0.0)], RailFit::Scale) {
        Err(KernelError::Invalid(m)) => assert!(m.contains("middle"), "{m}"),
        other => panic!("{other:?}"),
    }
}

/// The public sheet and solid entry points must both reach solidcore's span predicate, before
/// the finite station list misses the singular guided chord at two-thirds of the height.
#[test]
fn public_scale_lofts_name_rails_passing_round_sections() {
    let sections = [(at(0.0), square(10.0)), (at(40.0), square(10.0))];
    let rails = [vec![Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, 0.0, 40.0)], vec![Vec3::new(10.0, -10.0, 0.0), Vec3::new(10.0, -10.0, 40.0)]];
    let sheet: Vec<_> = sections.iter().map(|(plane, shape)| (*plane, shape.segs.clone())).collect();
    for made in [loft_with_rails(&sections, &rails, RailFit::Scale), loft_sheet_with_rails(&sheet, &rails, RailFit::Scale)] {
        match made {
            Err(KernelError::Invalid(m)) => assert!(m.contains("guide rails pass each other round the sections"), "{m}"),
            other => panic!("{other:?}"),
        }
    }
}

/// Rails that cross at one point keep their loft. One runs along the squares' lower side from
/// corner to corner, the other from its middle to a quarter: at 0.4 of the height both are at
/// (-2, -10, 16) and guide that point of the section, so every section stays where it is and the
/// loft is the plain prism, 20 · 20 · 40. The same second rail bent 2 mm outwards passes the first
/// 0.96 mm away and is refused.
#[test]
fn scale_rails_that_cross_at_one_point_keep_the_prism() {
    let sections = [(at(0.0), square(10.0)), (at(40.0), square(10.0))];
    let along = vec![Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, -10.0, 40.0)];
    let rails = [along.clone(), vec![Vec3::new(0.0, -10.0, 0.0), Vec3::new(-5.0, -10.0, 40.0)]];
    for order in [rails.clone(), [rails[1].clone(), rails[0].clone()]] {
        for fit in [RailFit::Scale, RailFit::Stretch] {
            let v = volume(&loft_with_rails(&sections, &order, fit).unwrap());
            assert!(close(v, 16_000.0, 1e-7), "{fit:?}: volume {v} vs 16000");
        }
    }
    let sheet: Vec<_> = sections.iter().map(|(plane, shape)| (*plane, shape.segs.clone())).collect();
    let area = measure(&loft_sheet_with_rails(&sheet, &rails, RailFit::Scale).unwrap()).unwrap().area;
    assert!(close(area, 3200.0, 1e-7), "area {area} vs 3200");

    let bent = (0..=40).map(|i| f64::from(i) / 40.0).map(|f| Vec3::new(-5.0 * f, -10.0 - 4.0 * f * (1.0 - f), 40.0 * f)).collect();
    match loft_with_rails(&sections, &[along, bent], RailFit::Scale) {
        Err(KernelError::Invalid(m)) => assert!(m.contains("guide rails pass each other round the sections"), "{m}"),
        other => panic!("{other:?}"),
    }
}

/// Three squares going down are lofted last first; the rails pass each other between the first two
/// as they are given, and the refusal says those two.
#[test]
fn rails_that_pass_name_the_sections_as_given() {
    let sections = [0.0, -40.0, -80.0].map(|z| (at(z), square(10.0)));
    let rails = [
        vec![Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, 0.0, -40.0), Vec3::new(10.0, 0.0, -80.0)],
        vec![Vec3::new(10.0, -10.0, 0.0), Vec3::new(10.0, -10.0, -40.0), Vec3::new(10.0, -10.0, -80.0)],
    ];
    match loft_with_rails(&sections, &rails, RailFit::Scale) {
        Err(KernelError::Invalid(m)) => assert!(m.contains("between sections 1 and 2:"), "{m}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn cancelled_span_check_keeps_the_stop() {
    let token = solidcore_ops::cancel::CancelToken::new();
    token.cancel();
    let result = solidcore_ops::cancel::within(&token, || solidcore_ops::sweep::railed::scale_rails_pass([[0.0, 1.5], [1.0, 1.0]], 4, true));
    assert!(matches!(result, Err(solidcore_ops::Error::Cancelled)));
}

/// Six rails around a loft between equal circles, all bulging out to radius 15 halfway up: the
/// rails' solid of revolution (as one rail makes it), and every rail on the loft.
#[test]
fn six_rails_around_a_cylinder_make_their_solid_of_revolution() {
    let want = 4500.0 * PI + 8000.0;
    let sections = [(at(0.0), circle(10.0)), (at(40.0), circle(10.0))];
    let rails: Vec<Vec<Vec3>> = (0..6).map(|k| around(f64::from(k) * PI / 3.0, |z| 10.0 + 5.0 * bulge(z))).collect();
    let b = loft_with_rails(&sections, &rails, RailFit::Scale).unwrap();
    assert!(close(volume(&b), want, 1e-3), "volume {} vs {want}", volume(&b));
    for (k, r) in rails.iter().enumerate() {
        let worst = r.iter().map(|p| off(&b, *p)).fold(0.0, f64::max);
        assert!(worst < 1e-3, "rail {} is {worst} mm off the loft", k + 1);
    }
}

/// A 40 mm square into an 18 × 6 mm slot, guided by six rails (from its corners and the middles
/// of two sides, each bowing out 3 mm on the way): the loft passes within 0.01 mm of every rail.
#[test]
fn six_rails_carry_a_square_into_a_slot() {
    let slot = Loop2::polygon(&[Vec2::new(-9.0, -3.0), Vec2::new(9.0, -3.0), Vec2::new(9.0, 3.0), Vec2::new(-9.0, 3.0)]);
    let sections = [(at(0.0), square(20.0)), (at(40.0), slot)];
    let ends = [
        ((20.0, 20.0), (9.0, 3.0)),
        ((-20.0, 20.0), (-9.0, 3.0)),
        ((-20.0, -20.0), (-9.0, -3.0)),
        ((20.0, -20.0), (9.0, -3.0)),
        ((0.0, 20.0), (0.0, 3.0)),
        ((0.0, -20.0), (0.0, -3.0)),
    ];
    let rails: Vec<Vec<Vec3>> = ends
        .iter()
        .map(|&((x0, y0), (x1, y1))| {
            (0..=80)
                .map(|i| {
                    let z = f64::from(i) * 0.5;
                    let f = z / 40.0;
                    let (x, y) = (x0 + (x1 - x0) * f, y0 + (y1 - y0) * f);
                    let out = Vec2::new(x, y).normalized().unwrap_or(Vec2::ZERO) * (3.0 * bulge(z));
                    Vec3::new(x + out.x, y + out.y, z)
                })
                .collect()
        })
        .collect();
    let b = loft_with_rails(&sections, &rails, RailFit::Scale).unwrap();
    let m = measure(&b).unwrap();
    assert!(m.volume > 0.0 && m.bbox.min.z.abs() < 1e-9 && (m.bbox.max.z - 40.0).abs() < 1e-9, "{m:?}");
    for (k, r) in rails.iter().enumerate() {
        let worst = r.iter().map(|p| off(&b, *p)).fold(0.0, f64::max);
        assert!(worst < 0.01, "rail {} is {worst} mm off the loft", k + 1);
    }
}

/// A pie of `sweep` radians and radius 10 about the origin: the arc, then two lines through the
/// centre.
fn pie(sweep: f64) -> Loop2 {
    let end = Vec2::new(10.0 * sweep.det_cos(), 10.0 * sweep.det_sin());
    Loop2 {
        segs: vec![
            Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: 0.0, sweep },
            Seg2::Line { a: end, b: Vec2::ZERO },
            Seg2::Line { a: Vec2::ZERO, b: Vec2::new(10.0, 0.0) },
        ],
    }
}

/// A rail straight up from `p` (x, y) from z = 0 to z = `top`.
fn straight(p: Vec2, top: f64) -> Vec<Vec3> {
    (0..=80).map(|i| f64::from(i) * top / 80.0).map(|z| Vec3::new(p.x, p.y, z)).collect()
}

/// Sections whose curves differ in kind take rails (#12512): a half-disc (an arc and a line)
/// lofted to itself along a straight rail up the arc is the plain loft, the half-cylinder, exactly
/// (its round wall is the circle at every height); and the half-disc lofts to a rectangle along a
/// bulging rail, which it follows (the rail's point on the sections drifts from the arc's top
/// to the middle of the rectangle's edge, so the scaled stations reach past the rail).
#[test]
fn sections_of_an_arc_and_a_line_take_rails() {
    let half = Loop2 {
        segs: vec![
            Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: 0.0, sweep: PI },
            Seg2::Line { a: Vec2::new(-10.0, 0.0), b: Vec2::new(10.0, 0.0) },
        ],
    };
    let sections = [(at(0.0), half.clone()), (at(40.0), half.clone())];
    let b = loft_with_rails(&sections, &[straight(Vec2::new(0.0, 10.0), 40.0)], RailFit::Scale).unwrap();
    let plain = volume(&loft(&sections).unwrap());
    assert!(close(volume(&b), 2000.0 * PI, 1e-3), "volume {} vs {}", volume(&b), 2000.0 * PI);
    assert!(close(volume(&b), plain, 1e-6), "{} vs the plain loft's {}", volume(&b), plain);
    for z in [5.0, 13.0, 20.0, 31.0] {
        for a in [0.3, 1.1, PI / 2.0, 2.4, 2.9] {
            let p = Vec3::new(10.0 * a.det_cos(), 10.0 * a.det_sin(), z);
            assert!(off(&b, p) < 1e-6, "{p:?} is {} mm off the half-cylinder", off(&b, p));
        }
    }
    // The reporter's case: the half-disc to a rectangle, with a rail bulging out from the arc.
    let rect = Loop2::polygon(&[Vec2::new(-20.0, -10.0), Vec2::new(20.0, -10.0), Vec2::new(20.0, 10.0), Vec2::new(-20.0, 10.0)]);
    let sections = [(at(0.0), half), (at(40.0), rect)];
    let r: Vec<Vec3> = (0..=80).map(|i| f64::from(i) * 0.5).map(|z| Vec3::new(0.0, 10.0 + 5.0 * bulge(z), z)).collect();
    let b = loft_with_rails(&sections, std::slice::from_ref(&r), RailFit::Scale).unwrap();
    let m = measure(&b).unwrap();
    let worst = r.iter().map(|p| off(&b, *p)).fold(0.0, f64::max);
    assert!(worst < 1e-3, "the rail is {worst} mm off the loft");
    // PROPOSED, for the maintainer to choose. The rectangle prism (40 x 800) was no derived cap:
    // each station is the plain section scaled about its middle until the guided point (the top
    // segment's middle) reaches the rail, which bulges 5 mm past the rectangle's top edge, so
    // the stations swell past the prism. Derived cap: the box around every face's and every
    // edge's control points bounds the solid (`control_box`), so its volume bounds the loft's.
    let (lo, hi) = control_box(&b);
    let d = hi - lo;
    let cap = d.x * d.y * d.z;
    assert!(m.volume > 40.0 * 50.0 * PI && m.volume < cap, "volume {} (control box {cap})", m.volume);
    // Reference, MEASURED, not a bound: a continuum-station model of this construction (the
    // exact affine station map, its volume by the divergence theorem, Richardson-extrapolated)
    // gives 33500.62 mm3; the kernel's 17 wires give 33502.97, 7.0e-5 relative. Within 2e-4
    // (about 6.7 mm3, three times that gap); main's partly twisted pairing gave 31319.95, 6.5% off.
    assert!(close(m.volume, 33500.62, 2e-4), "volume {} vs the continuum model's 33500.62", m.volume);
    assert!(m.bbox.max.y > 15.0 - 1e-2 && m.bbox.min.z.abs() < 1e-9 && (m.bbox.max.z - 40.0).abs() < 1e-9, "{:?}", m.bbox);
}

/// Sections whose curves differ in kind take three or more rails (#12512): the half-disc of the
/// test above to its rectangle, guided by four straight rails (the arc's top, its two shoulders
/// and the line's middle, each to the rectangle's edge). Every rail is within 0.01 mm of the loft.
#[test]
fn sections_of_an_arc_and_a_line_take_four_rails() {
    let half = Loop2 {
        segs: vec![
            Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: 0.0, sweep: PI },
            Seg2::Line { a: Vec2::new(-10.0, 0.0), b: Vec2::new(10.0, 0.0) },
        ],
    };
    let rect = Loop2::polygon(&[Vec2::new(-20.0, -10.0), Vec2::new(20.0, -10.0), Vec2::new(20.0, 10.0), Vec2::new(-20.0, 10.0)]);
    let sections = [(at(0.0), half), (at(40.0), rect)];
    let c = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
    let ends = [((0.0, 10.0), (0.0, 10.0)), ((c, c), (c, 10.0)), ((-c, c), (-c, 10.0)), ((5.0, 0.0), (5.0, -10.0))];
    let rails: Vec<Vec<Vec3>> = ends
        .iter()
        .map(|&((x0, y0), (x1, y1))| {
            (0..=80)
                .map(|i| {
                    let f = f64::from(i) / 80.0;
                    Vec3::new(x0 + (x1 - x0) * f, y0 + (y1 - y0) * f, 40.0 * f)
                })
                .collect()
        })
        .collect();
    let b = loft_with_rails(&sections, &rails, RailFit::Scale).unwrap();
    let m = measure(&b).unwrap();
    let worst = rails.iter().flatten().map(|p| off(&b, *p)).fold(0.0, f64::max);
    assert!(worst < 1e-2, "a rail is {worst} mm off the loft");
    assert!(m.volume > 40.0 * 50.0 * PI && m.volume < 40.0 * 800.0, "volume {}", m.volume);
    assert!(m.bbox.min.z.abs() < 1e-9 && (m.bbox.max.z - 40.0).abs() < 1e-9, "{:?}", m.bbox);
}

#[test]
fn three_polyline_rails_crossing_a_section_between_their_points_take_the_loft() {
    let r = |z: f64| 10.0 + 5.0 * bulge(z);
    let half = |z: f64| (at(z), vec![Seg2::Arc { center: Vec2::ZERO, radius: r(z), start: 0.0, sweep: PI }]);
    let sections = [half(0.0), half(20.0), half(40.0)];
    let rails: Vec<Vec<Vec3>> = [0.0, PI / 2.0, PI]
        .iter()
        .map(|&a| {
            let zs = std::iter::once(0.0).chain((0..80).map(|i| 0.25 + f64::from(i) * 0.5)).chain(std::iter::once(40.0));
            zs.map(|z| Vec3::new(r(z) * a.det_cos(), r(z) * a.det_sin(), z)).collect()
        })
        .collect();
    loft_sheet_with_rails(&sections, &[rails[0].clone(), rails[2].clone()], RailFit::Scale).unwrap();
    let b = loft_sheet_with_rails(&sections, &rails, RailFit::Scale).unwrap();
    let worst = rails.iter().flatten().map(|p| off(&b, *p)).fold(0.0, f64::max);
    assert!(worst < 1e-2, "a rail is {worst} mm off the sheet");
}

/// A cubic section and an arc section, guided by three rails (from the cubic's ends and its top to
/// the arc's ends and top): the cubic is not a line, so it may not take the arc's weights. Either
/// the loft is refused as curves that do not pair, or it passes through the drawn cubic.
#[test]
fn a_cubic_section_and_an_arc_section_take_three_rails() {
    let bow = Loop2 {
        segs: vec![
            cubics(&[[[-10.0, 0.0], [-5.0, 12.0], [5.0, 12.0], [10.0, 0.0]]]).remove(0),
            Seg2::Line { a: Vec2::new(10.0, 0.0), b: Vec2::new(-10.0, 0.0) },
        ],
    };
    let half = Loop2 {
        segs: vec![
            Seg2::Arc { center: Vec2::ZERO, radius: 10.0, start: 0.0, sweep: PI },
            Seg2::Line { a: Vec2::new(-10.0, 0.0), b: Vec2::new(10.0, 0.0) },
        ],
    };
    let sections = [(at(0.0), bow), (at(40.0), half)];
    let ends = [((-10.0, 0.0), (-10.0, 0.0)), ((10.0, 0.0), (10.0, 0.0)), ((0.0, 9.0), (0.0, 10.0))];
    let rails: Vec<Vec<Vec3>> = ends
        .iter()
        .map(|&((x0, y0), (x1, y1))| {
            (0..=80)
                .map(|i| {
                    let f = f64::from(i) / 80.0;
                    Vec3::new(x0 + (x1 - x0) * f, y0 + (y1 - y0) * f, 40.0 * f)
                })
                .collect()
        })
        .collect();
    match loft_with_rails(&sections, &rails, RailFit::Scale) {
        Err(KernelError::Invalid(m)) => assert!(m.contains("do not pair"), "{m}"),
        Err(e) => panic!("{e:?}"),
        Ok(b) => {
            for i in 0..=50 {
                let t = f64::from(i) / 50.0;
                let s = 1.0 - t;
                let x = s * s * s * -10.0 + 3.0 * s * s * t * -5.0 + 3.0 * s * t * t * 5.0 + t * t * t * 10.0;
                let y = 3.0 * s * s * t * 12.0 + 3.0 * s * t * t * 12.0;
                // The cap at z = 0 is planar and holds the cubic whatever the loft's curved faces
                // do there, so only the curved faces count.
                let worst = b
                    .record()
                    .faces
                    .iter()
                    .filter(|f| {
                        !matches!(f.surface, solidcore_record::brep::Surface::Plane { .. } | solidcore_record::brep::Surface::PlaneThrough { .. })
                    })
                    .filter_map(|f| {
                        let s = solidcore_ops::eval_surface::ExactSurface::new(&f.surface).ok()?;
                        let uv = s.project(Vec3::new(x, y, 0.0), None, f64::INFINITY)?;
                        Some(s.point(uv)?.dist(Vec3::new(x, y, 0.0)))
                    })
                    .fold(f64::INFINITY, f64::min);
                assert!(worst < 2e-5, "the drawn cubic at t = {t} is {worst} mm off the loft's curved faces");
            }
        }
    }
}

/// A square lofted to the same square with a vertex in the middle of its top side, along a
/// straight rail up that vertex (scaled to fit): the vertex splits the first square's top side
/// where it lines up, so every station is the square and the loft is the 20 x 20 x 40 box. (When
/// the square's first side was halved instead, the bottom's middle joined the top's and the walls
/// twisted.)
#[test]
fn a_vertex_only_one_section_has_takes_a_straight_rail() {
    let square = Loop2::polygon(&[Vec2::new(-10.0, -10.0), Vec2::new(10.0, -10.0), Vec2::new(10.0, 10.0), Vec2::new(-10.0, 10.0)]);
    let marked =
        Loop2::polygon(&[Vec2::new(-10.0, -10.0), Vec2::new(10.0, -10.0), Vec2::new(10.0, 10.0), Vec2::new(0.0, 10.0), Vec2::new(-10.0, 10.0)]);
    let r = straight(Vec2::new(0.0, 10.0), 40.0);
    let b = loft_with_rails(&[(at(0.0), square), (at(40.0), marked)], std::slice::from_ref(&r), RailFit::Scale).unwrap();
    assert!(close(volume(&b), 16_000.0, 1e-9), "volume {}", volume(&b));
    let worst = r.iter().map(|p| off(&b, *p)).fold(0.0, f64::max);
    assert!(worst < 1e-6, "the rail is {worst} mm off the loft");
}

/// Arcs of different turns (one piece against two, different weights) pair up too: a quarter pie
/// to a third-of-a-turn pie along a straight rail up their shared centre corner is the plain
/// loft to a tenth of a percent (the stations between two arcs of different weights are not
/// the ruled surface's sections exactly).
#[test]
fn arcs_of_different_turns_take_rails() {
    let sections = [(at(0.0), pie(PI / 2.0)), (at(40.0), pie(2.0 * PI / 3.0))];
    let r = straight(Vec2::ZERO, 40.0);
    let b = loft_with_rails(&sections, std::slice::from_ref(&r), RailFit::Scale).unwrap();
    let plain = volume(&loft(&sections).unwrap());
    assert!(close(volume(&b), plain, 1e-3), "{} vs the plain loft's {}", volume(&b), plain);
    assert!(volume(&b) > 40.0 * 25.0 * PI && volume(&b) < 40.0 * 100.0 * PI / 3.0, "volume {}", volume(&b));
    let worst = r.iter().map(|p| off(&b, *p)).fold(0.0, f64::max);
    assert!(worst < 1e-6, "the rail is {worst} mm off the loft");
}

/// The second section's plane of the lofts below: turned 20° about y from the first's.
fn turned_20() -> Plane {
    let t = 20f64.to_radians();
    Plane { origin: Vec3::new(-83.0, 0.0, -250.0), x: Vec3::new(t.det_cos(), 0.0, -t.det_sin()), y: Vec3::Y }
}

/// The volume of the loft of `sections` along `rails`, each segment drawn on its own.
fn volume_along(sections: &[(Plane, Loop2)], rails: &[Vec<Vec3>]) -> (crate::Body, f64) {
    let joins = vec![false; sections.iter().map(|(_, l)| l.segs.len()).sum()];
    let b = crate::loft_with_rails_joined(sections, &joins, rails, RailFit::Scale).unwrap_or_else(|e| panic!("{} rails: {e:?}", rails.len()));
    let v = measure(&b).unwrap().volume;
    (b, v)
}

/// A rail from `p` on the first section to `q` on [`turned_20`]'s, bent by `bend` halfway.
fn bent_rail(p: Vec2, q: Vec2, bend: Vec3) -> Vec<Vec3> {
    let second = turned_20();
    let (a, b) = (Vec3::new(p.x, p.y, 0.0), second.origin + second.x * q.x + second.y * q.y);
    (0..=80).map(|i| f64::from(i) / 80.0).map(|t| a + (b - a) * t + bend * (4.0 * t * (1.0 - t))).collect()
}

/// Straight rails up a loft's own corners leave it as it is without them, where its stations
/// are off their planes by about the tolerance (#41951, refused with status 1001).
///
/// Both sections are 10 mm strips bent by 1.5°: the first a 400 mm line, an arc (radius 800
/// below, 790 above) and a 250 mm line, square across at its end; the second two lines, 400 and
/// 350 mm, upright at its end, on a plane turned 20° about y. A point halfway between two
/// matching points is then not quite in one plane with the others: the stations are 0.012 mm
/// off, by half their thickness 0.009, either side of the 0.01 mm a section may be off a plane.
///
/// The volume, by hand. Matching points (x, y) of the first and (X, Y) of the second are joined
/// by lines, so the point at v is (1 - v)(x, y, 0) + v(-83 + cX, Y, -250 - sX), c = cos 20°,
/// s = sin 20°. The field (0, y, 0) has divergence 1 and runs along both end planes, so only the
/// walls count, and integrating over v from 0 to 1 leaves an integral round the outline:
///
///   V = |∮ (250 + sX)(y/3 + Y/6) dx + (250c + s(83 + x))(y/6 + Y/3) dX|.
///
/// The points match by their share of the length of each long side, cut at both sections'
/// corners: below, the first's 400 + 800a + 250 = 670.9440 mm (a = 1.5° = 0.0261799) to the
/// second's 750 mm, so x = 0, 357.8368, 400 go with X = 0, 400, 447.1151 and so on. On a pair of
/// lines the integrand is a cubic of the share, which Simpson's rule takes exactly, and on the
/// 1.5° arcs within 1e-3 mm³: over the ten walls, 2,686,000.116 mm³.
///
/// A bent rail on the same outline was refused alike. Bent 3 mm outwards it swells the
/// stations about their middles, more than 300 mm away, so the volume grows by less than
/// (1 + 3/300)² - 1.
#[test]
fn rails_up_a_loft_whose_stations_are_a_hair_off_their_planes() {
    let a = 1.5f64.to_radians();
    let (along, up) = (Vec2::new(a.det_cos(), a.det_sin()), Vec2::new(-a.det_sin(), a.det_cos()));
    let centre = Vec2::new(400.0, 800.0);
    let (low, high) = (centre - up * 800.0, centre - up * 790.0);
    let (low_end, high_end) = (low + along * 250.0, high + along * 250.0);
    let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
    let first = Loop2 {
        segs: vec![
            line(Vec2::ZERO, Vec2::new(400.0, 0.0)),
            Seg2::Arc { center: centre, radius: 800.0, start: -PI / 2.0, sweep: a },
            line(low, low_end),
            line(low_end, high_end),
            line(high_end, high),
            Seg2::Arc { center: centre, radius: 790.0, start: a - PI / 2.0, sweep: -a },
            line(Vec2::new(400.0, 10.0), Vec2::new(0.0, 10.0)),
            line(Vec2::new(0.0, 10.0), Vec2::ZERO),
        ],
    };
    let end = Vec2::new(400.0, 0.0) + along * 350.0;
    let end_up = end + Vec2::new(0.0, 10.0);
    let second = Loop2::polygon(&[Vec2::ZERO, Vec2::new(400.0, 0.0), end, end_up, Vec2::new(400.0, 10.0), Vec2::new(0.0, 10.0)]);
    let sections = [(at(0.0), first), (turned_20(), second)];
    let want = 2_686_000.116;

    let still = Vec3::ZERO;
    let rails =
        [bent_rail(Vec2::ZERO, Vec2::ZERO, still), bent_rail(low_end, end, still), bent_rail(Vec2::new(0.0, 10.0), Vec2::new(0.0, 10.0), still)];
    for n in 0..=rails.len() {
        let (b, v) = volume_along(&sections, &rails[..n]);
        assert!(close(v, want, 1e-7), "{n} rails: volume {v} vs {want}");
        assert_eq!(b.face_count(), 12, "{n} rails: ten walls and two ends");
    }

    let r = bent_rail(Vec2::ZERO, Vec2::ZERO, Vec3::new(-3.0, 0.0, 0.0));
    let (b, v) = volume_along(&sections, std::slice::from_ref(&r));
    let worst = r.iter().map(|p| off(&b, *p)).fold(0.0, f64::max);
    assert!(worst < 1e-2, "the bent rail is {worst} mm off the loft");
    assert!(v > want && v < want * 1.01 * 1.01, "bent rail: volume {v} vs {want}");
}

/// The same between sections of lines alone, a strip's joints and arcs left out: an outline with
/// a notch whose corner moves by 0.207 mm from one section to the other. Its stations are up to
/// 0.0090 mm off a plane by half their thickness and 0.0114 mm by their farthest corner.
/// Corner goes with corner, so the integral above over the five pairs of sides is a sum of
/// cubics: 5,516,018.7257 mm³.
#[test]
fn a_rail_up_a_notched_loft_whose_stations_are_a_hair_off_their_planes() {
    let notched = |x: f64| Loop2::polygon(&[Vec2::ZERO, Vec2::new(200.0, 0.0), Vec2::new(200.0, 100.0), Vec2::new(x, 90.0), Vec2::new(0.0, 100.0)]);
    let sections = [(at(0.0), notched(190.0)), (turned_20(), notched(190.207))];
    let rail = bent_rail(Vec2::ZERO, Vec2::ZERO, Vec3::ZERO);
    let (b, v) = volume_along(&sections, &[rail]);
    assert!(close(v, 5_516_018.725_7, 1e-8), "volume {v}");
    assert_eq!(b.face_count(), 7);
}

/// A section on the plane through the origin with axes `x` and `y` (normal x × y), with no curves:
/// enough for the normals.
fn facing(x: Vec3, y: Vec3) -> crate::loft_rails::Section {
    crate::loft_rails::Section {
        plane: Some(Plane { origin: Vec3::ZERO, x, y }),
        curves: Vec::new(),
        numbers: Vec::new(),
        segs: Vec::new(),
        pieces: Vec::new(),
    }
}

/// The sections' oriented normals, with the loft's direction `d(v)` at each section.
fn normals(sections: &[crate::loft_rails::Section], d: impl Fn(f64) -> Option<Vec3>) -> Vec<Vec3> {
    let along: Vec<f64> = (0..sections.len()).map(|i| i as f64 / (sections.len() - 1) as f64).collect();
    crate::loft_rails::section_normals(sections, d, &along)
}

fn same(a: Vec3, b: Vec3) -> bool {
    a.dist(b) < 1e-12
}

/// Section normals for the stations (#12031). A keel on a vertical plane and a sheer on a level
/// one, at 90°, face along the loft whichever way the keel's sketch faces. Sections within 60°
/// of each other turn the short way, even where the loft's direction reverses. A first section
/// that the loft can't decide, because its plane lies along the loft or the loft has no
/// direction there, takes its facing from the next section that the loft decides.
#[test]
fn section_normals_face_along_the_loft_and_turn_the_short_way() {
    let (x, y, z) = (Vec3::X, Vec3::Y, Vec3::new(0.0, 0.0, 1.0));
    let up_and_over = |_: f64| Some(Vec3::new(0.1, 0.6, 0.8));
    let level = facing(x, y);
    for keel in [facing(x, z), facing(z, x)] {
        let n = normals(&[keel, level.clone()], up_and_over);
        assert!(same(n[0], y) && same(n[1], z), "{n:?}");
    }
    // Three level sections, the loft rising to the second and falling to the third.
    let n = normals(&[level.clone(), facing(y, x), level.clone()], |v| Some(if v < 0.4 { z } else { z * -1.0 }));
    assert!(n.iter().all(|m| same(*m, n[0])), "{n:?}");
    // A first section along the loft (straight up), then one tilted 20° from level.
    let (c, s) = (20f64.to_radians().det_cos(), 20f64.to_radians().det_sin());
    let tilted = facing(x, Vec3::new(0.0, c, s));
    for first in [facing(x, z), facing(z, x)] {
        let n = normals(&[first, tilted.clone()], |_| Some(z));
        assert!(n[0].dot(n[1]) > 0.0 && n[1].dot(z) > 0.0, "{n:?}");
    }
    // No loft direction at the first section.
    for first in [facing(x, z), facing(z, x)] {
        let n = normals(&[first, tilted.clone()], |v| (v > 0.0).then_some(Vec3::new(0.0, 0.6, 0.8)));
        assert!(n[0].dot(n[1]) > 0.0 && n[1].dot(z) > 0.0, "{n:?}");
    }
}

// The hull side from #16754 as sketch splines draw it: the natural cubic through the issue's
// points with chord-length parameters, one cubic Bézier (its control points) per span. The keel's
// are in its sketch's (x, z), the sheer's in its sketch's (x, y), the rails' in world (x, y, z).
const KEEL: [[[f64; 2]; 4]; 2] = [
    [[0.0, -160.0], [1627.7635723078342, -388.7205147027603], [3255.527144615669, -617.4410294055205], [4880.0, -600.0]],
    [[4880.0, -600.0], [6589.094991330999, -581.6504314603769], [8294.5474956655, -290.82521573018846], [10000.0, 0.0]],
];
const SHEER: [[[f64; 2]; 4]; 2] = [
    [[0.0, 40.0], [1645.285360344809, 727.5583753839488], [3290.5707206896172, 1415.1167507678974], [5000.0, 1650.0]],
    [[5000.0, 1650.0], [6627.886455125052, 1873.6788994950143], [8313.943227562526, 1686.8394497475072], [10000.0, 1500.0]],
];
const STEM: [[[f64; 3]; 4]; 3] = [
    [
        [0.0, 40.0, 1200.0],
        [0.0, 44.00238687713236, 828.3597964181283],
        [0.0, 48.00477375426472, 456.7195928362564],
        [0.0, 45.373332545769244, -62.868622627622926],
    ],
    [
        [0.0, 45.373332545769244, -62.868622627622926],
        [0.0, 45.17215275750797, -102.59234772267868],
        [0.0, 44.93219852666387, -143.18082264512174],
        [0.0, 17.293450399707694, -155.24526595568008],
    ],
    [
        [0.0, 17.293450399707694, -155.24526595568008],
        [0.0, 12.159265663775223, -157.48636169590935],
        [0.0, 6.079632831887611, -158.74318084795468],
        [0.0, 0.0, -160.0],
    ],
];
const TRANSOM: [[[f64; 3]; 4]; 2] = [
    [
        [10000.0, 0.0, 0.0],
        [10000.0, 582.4951876137216, 23.059939931657393],
        [10000.0, 1164.990375227443, 46.11987986331485],
        [10000.0, 1377.2647194380875, 394.8316231623623],
    ],
    [
        [10000.0, 1377.2647194380875, 394.8316231623623],
        [10000.0, 1497.936056877575, 593.0633623827879],
        [10000.0, 1498.9680284387875, 896.5316811913939],
        [10000.0, 1500.0, 1200.0],
    ],
];

/// Cubic Béziers as a section's curves.
fn cubics(pieces: &[[[f64; 2]; 4]]) -> Vec<Seg2> {
    let v = |p: [f64; 2]| Vec2::new(p[0], p[1]);
    pieces.iter().map(|[a, b, c, d]| Seg2::Cubic { p0: v(*a), p1: v(*b), p2: v(*c), p3: v(*d) }).collect()
}

/// Cubic Béziers joined end to end as a rail: the B-spline they make, as solidcore's tessellation
/// samples a curve, every chord within a thousandth of a millimetre of it.
fn cubic_rail(pieces: &[[[f64; 3]; 4]]) -> Vec<Vec3> {
    let mut points: Vec<[f64; 3]> = pieces.first().map(|p| vec![p[0]]).unwrap_or_default();
    let mut knots = vec![0.0; 4];
    for (i, p) in pieces.iter().enumerate() {
        points.extend_from_slice(&p[1..]);
        knots.extend([(i + 1) as f64; 3]);
    }
    knots.push(pieces.len() as f64);
    let curve = solidcore_record::brep::Curve::Spline { knots, points };
    let tolerance = solidcore_tess::MeshTolerance::chord(1e-3);
    solidcore_tess::curve_points(&curve, [0.0, pieces.len() as f64], tolerance).unwrap().into_iter().map(|[x, y, z]| Vec3::new(x, y, z)).collect()
}

/// A 10 m hull side (#16754): a keel and a sheer as sections, the stem and the transom as rails.
/// The stem runs straight down from the sheer and then turns about 90° within some 120 mm into
/// the forefoot. The loft's edges follow both rails all along, not only at its stations: every
/// point of each rail is within 0.5 mm of the sheet, half the loft's tolerance (1e-4 of its size).
/// With only even stations the stem strayed 2.7 mm from the sheet in the forefoot.
#[test]
fn a_hull_side_follows_a_stem_that_turns_tightly() {
    let keel_plane = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::new(0.0, 0.0, 1.0) };
    let sections = [(keel_plane, cubics(&KEEL)), (at(1200.0), cubics(&SHEER))];
    let rails = [cubic_rail(&STEM), cubic_rail(&TRANSOM)];
    for fit in [RailFit::Scale, RailFit::Stretch] {
        let b = loft_sheet_with_rails(&sections, &rails, fit).unwrap();
        for (name, r) in ["stem", "transom"].iter().zip(&rails) {
            let (worst, p) = r.iter().map(|p| (off(&b, *p), *p)).fold((0.0, Vec3::ZERO), |a, b| if b.0 > a.0 { b } else { a });
            assert!(worst < 0.5, "{fit:?}: the {name} is {worst:.3} mm off the loft at {p:?}");
        }
    }
}

/// The sketch curve `seg` at height `z` as the rail a loft follows.
fn along(seg: Seg2, z: f64) -> Vec<Vec3> {
    crate::loft_rail_polyline(&[crate::PathSeg::Curve { plane: at(z), seg }]).unwrap()
}

/// A groove lofted along a board's curved side (#36616), its two rails drawn on the curve the
/// side is made from: a spline, and an arc. The loft lies inside the board, so joining it adds
/// nothing, cutting it takes its volume and what the two share is the loft; and every point of
/// the rails is on the loft's wall within the kernel's zone tolerance (1e-5 mm). With the rails
/// as chords 0.01 mm wide the wall wove about the side, some micrometres in and out, and the cut
/// was refused.
#[test]
fn a_loft_along_a_curved_side_cuts_joins_and_intersects_the_body_beside_it() {
    use crate::BoolOp;
    let v = Vec2::new;
    let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
    let upright = |origin: Vec2, x: Vec2| Plane { origin: Vec3::new(origin.x, origin.y, 0.0), x: Vec3::new(x.x, x.y, 0.0), y: Vec3::Z };
    let spline = Seg2::Cubic { p0: v(0.0, 0.0), p1: v(40.0, 0.0), p2: v(60.0, 30.0), p3: v(100.0, 30.0) };
    let board = vec![
        spline,
        line(v(100.0, 30.0), v(120.0, 30.0)),
        line(v(120.0, 30.0), v(120.0, 100.0)),
        line(v(120.0, 100.0), v(-20.0, 70.0)),
        line(v(-20.0, 70.0), v(-20.0, 0.0)),
        line(v(-20.0, 0.0), v(0.0, 0.0)),
    ];
    // Square to the spline at its start and at t = 0.7, where it is at (68.32, 23.52) and runs
    // along (0.928882, 0.370377).
    let on_spline = [upright(Vec2::ZERO, v(0.0, 1.0)), upright(v(68.32, 23.52), v(-0.370377, 0.928882))];
    let arc = Seg2::Arc { center: Vec2::ZERO, radius: 100.0, start: 0.0, sweep: PI / 2.0 };
    let quarter = vec![line(Vec2::ZERO, v(100.0, 0.0)), arc, line(v(0.0, 100.0), Vec2::ZERO)];
    let on_arc = [0.35f64, 1.2].map(|a| v(a.det_cos(), a.det_sin())).map(|out| upright(out * 100.0, out * -1.0));
    let section = Loop2::polygon(&[v(0.0, 0.0), v(12.0, 8.6), v(0.0, 8.6)]);
    // The spline's outline by the shoelace formula, its curve by the integral of the cubic.
    for (what, side, outline, planes, area) in [("spline", spline, board, on_spline, 9800.0), ("arc", arc, quarter, on_arc, 2500.0 * PI)] {
        let region = Region2 { outer: Loop2 { segs: outline }, holes: Vec::new() };
        let board = extrude(&at(0.0), &[region], 0.0, 8.6).unwrap().remove(0);
        let rails = [along(side, 0.0), along(side, 8.6)];
        let loft = loft_with_rails(&planes.map(|p| (p, section.clone())), &rails, RailFit::Scale).unwrap();
        let (low, high) = (planes[0].origin, planes[1].origin);
        let between = |p: &&Vec3| (p.x - low.x) * (p.x - high.x) <= 0.0;
        for p in rails.iter().flatten().filter(between).step_by(97) {
            assert!(off_walls(&loft, *p) < 1e-5, "{what}: the rail is {} mm off the wall at {p:?}", off_walls(&loft, *p));
        }
        let (whole, part) = (volume(&board), volume(&loft));
        assert!(close(whole, area * 8.6, 1e-6), "{what}: {whole}");
        for (op, want) in [(BoolOp::Cut, whole - part), (BoolOp::Union, whole), (BoolOp::Intersect, part)] {
            let got = crate::boolean(&board, &loft, op).unwrap_or_else(|e| panic!("{what}: {op:?}: {e}")).unwrap();
            assert!(close(volume(&got), want, 1e-6), "{what}: {op:?}: {} mm³, wanted {want}", volume(&got));
        }
    }
}

/// Grooves lofted along other boards' curved sides, each square to the spline (0, 0), (`x1`, 0),
/// (`x2`, `y`), (100, `y`) at its start and at `t`, `h` high and `w` wide. Along two rails the
/// second one was refused ("another entity is already related to the other one") while the wall
/// strayed from the side by almost the kernel's zone tolerance. Along one rail, the side's lower
/// edge, the wall leans off the side: these cut with the stations a railed loft always had, and
/// were refused ("the merge put a face in the wrong sector there") with more of them. What is left
/// of the board and what it shares with the groove add up to the board.
#[test]
fn grooves_along_curved_sides_cut_with_two_rails_and_with_one() {
    use crate::BoolOp;
    let v = Vec2::new;
    let line = |a: Vec2, b: Vec2| Seg2::Line { a, b };
    for (two, x1, x2, y, h, t, w) in [
        (true, 43.25, 57.04, 19.2, 12.5, 0.62, 6.42),
        (true, 43.13, 55.8, 27.98, 8.93, 0.94, 5.1),
        (false, 39.72, 53.27, 35.69, 11.18, 0.69, 7.13),
        (false, 40.92, 61.81, 35.84, 12.06, 0.86, 7.83),
        (false, 48.15, 61.53, 16.7, 8.1, 0.81, 4.41),
    ] {
        let what = format!("({x1}, 0), ({x2}, {y}), {h} high, t = {t}, {w} wide");
        let [p1, p2, p3] = [v(x1, 0.0), v(x2, y), v(100.0, y)];
        let side = Seg2::Cubic { p0: Vec2::ZERO, p1, p2, p3 };
        let round = [p3, v(120.0, y), v(120.0, 100.0), v(-20.0, 70.0), v(-20.0, 0.0), Vec2::ZERO];
        let segs = std::iter::once(side).chain(round.windows(2).map(|w| line(w[0], w[1]))).collect();
        let board = extrude(&at(0.0), &[Region2 { outer: Loop2 { segs }, holes: Vec::new() }], 0.0, h).unwrap().remove(0);
        let u = 1.0 - t;
        let on = p1 * (3.0 * u * u * t) + p2 * (3.0 * u * t * t) + p3 * (t * t * t);
        let d = p1 * (3.0 * u * u) + (p2 - p1) * (6.0 * u * t) + (p3 - p2) * (3.0 * t * t);
        let d = d * (1.0 / d.len());
        let upright = |o: Vec2, x: Vec2| Plane { origin: Vec3::new(o.x, o.y, 0.0), x: Vec3::new(x.x, x.y, 0.0), y: Vec3::Z };
        // The floor: the arc from the side's foot to the outer top corner, through a point below
        // their chord.
        let (top, mid) = (v(w, h), v(w * 0.5436, h * 0.3953));
        let (mm, tt) = (mid.x * mid.x + mid.y * mid.y, top.x * top.x + top.y * top.y);
        let den = 2.0 * (mid.x * top.y - top.x * mid.y);
        let center = v((mm * top.y - tt * mid.y) / den, (mid.x * tt - top.x * mm) / den);
        let start = (-center.y).det_atan2(-center.x);
        let sweep = ((top.y - center.y).det_atan2(top.x - center.x) - start).rem_euclid(2.0 * PI);
        let floor = Seg2::Arc { center, radius: center.len(), start, sweep };
        let section = Loop2 { segs: vec![floor, line(top, v(0.0, h)), line(v(0.0, h), Vec2::ZERO)] };
        let sections = [upright(Vec2::ZERO, v(0.0, 1.0)), upright(on, v(-d.y, d.x))].map(|p| (p, section.clone()));
        let rails = if two {
            vec![along(side, 0.0), along(side, h)]
        } else {
            vec![crate::path_polyline(&[crate::PathSeg::Curve { plane: at(0.0), seg: side }]).unwrap()]
        };
        let groove = loft_with_rails(&sections, &rails, RailFit::Scale).unwrap();
        let made = |op: BoolOp| volume(&crate::boolean(&board, &groove, op).unwrap_or_else(|e| panic!("{what}: {op:?}: {e}")).unwrap());
        let (whole, left, shared) = (volume(&board), made(BoolOp::Cut), made(BoolOp::Intersect));
        assert!(close(left + shared, whole, 1e-6), "{what}: {left} left and {shared} cut of {whole}");
        if two {
            assert!(close(shared, volume(&groove), 1e-6), "{what}: the groove lies in the board");
        }
    }
}

/// A rail drawn with a corner, or one long enough to need more points than a rail may have, is
/// still taken: its polyline keeps the corner, and a longer one is followed more loosely.
#[test]
fn a_rails_polyline_keeps_its_corners_and_stays_within_the_most_points() {
    let v = Vec2::new;
    let corner = [
        crate::PathSeg::Line { a: Vec3::ZERO, b: Vec3::new(0.0, 0.0, 10.0) },
        crate::PathSeg::Line { a: Vec3::new(0.0, 0.0, 10.0), b: Vec3::new(5.0, 0.0, 20.0) },
    ];
    let points = crate::loft_rail_polyline(&corner).unwrap();
    assert_eq!(points, [Vec3::ZERO, Vec3::new(0.0, 0.0, 10.0), Vec3::new(5.0, 0.0, 20.0)]);
    // Half turns of radius r: π / (2 acos(1 − tol / r)) chords. At 100 m that is 351 000 at
    // 1e-6 mm, 111 000 at 1e-5 and 35 125 at 1e-4, the first under the most points; at 10 km
    // even 1e-3 mm takes 111 000, so the path's own polyline is taken.
    for (radius, points) in [(1e5, 35_000..35_250), (1e7, 100..5_000)] {
        let long = along(Seg2::Arc { center: v(0.0, 0.0), radius, start: 0.0, sweep: PI }, 0.0);
        assert!(points.contains(&long.len()), "{radius}: {}", long.len());
        assert!(long.last().unwrap().dist(Vec3::new(-radius, 0.0, 0.0)) < 1e-6);
    }
    assert!(crate::loft_rail_polyline(&[]).is_err());
}

/// The box around the control points of every face's surface and every edge's curve of `b`'s
/// record (each face's NURBS form where it has one). A B-spline or NURBS surface with positive
/// weights lies in the convex hull of its control points, and a trimmed face in its surface, so
/// in that box; so does every B-spline or NURBS edge curve and every line between its ends. A
/// planar face lies in the convex hull of its boundary, its edges, so in the box too. Hence the
/// box holds the whole solid. Any other surface or curve kind panics: the argument does not
/// cover it.
fn control_box(b: &crate::Body) -> (Vec3, Vec3) {
    use solidcore_record::brep as rb;
    let (mut lo, mut hi) =
        (Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY), Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY));
    let mut add = |p: [f64; 3]| {
        lo = Vec3::new(lo.x.min(p[0]), lo.y.min(p[1]), lo.z.min(p[2]));
        hi = Vec3::new(hi.x.max(p[0]), hi.y.max(p[1]), hi.z.max(p[2]));
    };
    let unweight = |h: [f64; 4]| {
        assert!(h[3] > 0.0, "a weight {} is not positive", h[3]);
        [h[0] / h[3], h[1] / h[3], h[2] / h[3]]
    };
    for f in &b.record.faces {
        match f.nurbs.as_deref().unwrap_or(&f.surface) {
            rb::Surface::Spline { points, .. } => points.iter().flatten().for_each(|p| add(*p)),
            rb::Surface::RationalSpline { homogeneous, .. } => homogeneous.iter().flatten().for_each(|h| add(unweight(*h))),
            rb::Surface::Plane { .. } | rb::Surface::PlaneThrough { .. } => {}
            other => panic!("a face's surface the control box does not cover: {other:?}"),
        }
    }
    for e in &b.record.edges {
        match e.nurbs.as_deref().unwrap_or(&e.curve) {
            rb::Curve::Line { start, end } => {
                add(*start);
                add(*end);
            }
            rb::Curve::Polyline { points } | rb::Curve::Spline { points, .. } => points.iter().for_each(|p| add(*p)),
            rb::Curve::RationalSpline { homogeneous, .. } => homogeneous.iter().for_each(|h| add(unweight(*h))),
            other => panic!("an edge's curve the control box does not cover: {other:?}"),
        }
    }
    (lo, hi)
}

/// A rail to the apex of a loft to a point (#20985), from the section at z = 0 to (0, 0, 30), at
/// `x(z)` in the XZ plane.
fn rail_to_apex(x: impl Fn(f64) -> f64) -> Vec<Vec3> {
    (0..=60).map(|i| f64::from(i) * 0.5).map(|z| Vec3::new(if z >= 30.0 { 0.0 } else { x(z) }, 0.0, z)).collect()
}

/// A circle of radius 20 lofted to a point 30 mm above its centre along a straight rail up the
/// cone's side changes nothing: the cone, π r² h / 3 = 4000π, the base as drawn.
#[test]
fn a_straight_rail_to_the_apex_leaves_the_cone() {
    let apex = Vec3::new(0.0, 0.0, 30.0);
    let r = rail_to_apex(|z| 20.0 * (1.0 - z / 30.0));
    let b = crate::loft_to_point_with_rails(&at(0.0), &circle(20.0), apex, std::slice::from_ref(&r), RailFit::Scale).unwrap();
    let want = 4000.0 * PI;
    assert!(close(volume(&b), want, 1e-4), "volume {} vs {want}", volume(&b));
    let m = measure(&b).unwrap();
    assert!(m.bbox.min.z.abs() < 1e-9 && (m.bbox.max.z - 30.0).abs() < 1e-6, "{:?}", m.bbox);
    let worst = r.iter().map(|p| off(&b, *p)).fold(0.0, f64::max);
    assert!(worst < 1e-3, "the rail is {worst} mm off the loft");
}

/// A rail curving in to the apex, r = 20 (1 − (z/30)²), makes the rail's solid of revolution:
/// π∫₀³⁰ r² dz = 12000π ∫₀¹ (1 − t²)² dt = 6400π.
#[test]
fn a_curved_rail_to_the_apex_makes_the_solid_of_revolution_of_the_rail() {
    let apex = Vec3::new(0.0, 0.0, 30.0);
    let r = rail_to_apex(|z| 20.0 * (1.0 - (z / 30.0).det_powi(2)));
    let b = crate::loft_to_point_with_rails(&at(0.0), &circle(20.0), apex, std::slice::from_ref(&r), RailFit::Scale).unwrap();
    let want = 6400.0 * PI;
    assert!(close(volume(&b), want, 1e-3), "volume {} vs {want}", volume(&b));
    let worst = r.iter().map(|p| off(&b, *p)).fold(0.0, f64::max);
    assert!(worst < 1e-2, "the rail is {worst} mm off the loft");
}

/// Two straight rails up opposite corners of a square of half side 10 to the point 30 mm up: the
/// pyramid, 20² · 30 / 3 = 4000. The rails meet at the apex, which is where they have to.
#[test]
fn two_rails_to_the_apex_of_a_pyramid() {
    let apex = Vec3::new(0.0, 0.0, 30.0);
    let edge = |s: f64| -> Vec<Vec3> {
        (0..=60).map(|i| f64::from(i) / 60.0).map(|t| Vec3::new(s * 10.0 * (1.0 - t), s * 10.0 * (1.0 - t), 30.0 * t)).collect()
    };
    let b = crate::loft_to_point_with_rails(&at(0.0), &square(10.0), apex, &[edge(1.0), edge(-1.0)], RailFit::Scale).unwrap();
    assert!(close(volume(&b), 4000.0, 1e-4), "volume {}", volume(&b));
}

/// A rail up the side of a loft to the point 30 mm above the origin, from `(x, y)` on the base at
/// z = 0, `r(t)` of the way out at t = z / 30 (1 at the base, 0 at the apex).
fn to_apex_from(x: f64, y: f64, r: impl Fn(f64) -> f64) -> Vec<Vec3> {
    (0..=60).map(|i| f64::from(i) / 60.0).map(|t| Vec3::new(x * r(t), y * r(t), 30.0 * t)).collect()
}

/// Straight rails up all four corners of a square of half side 10 to the point 30 mm up: the
/// pyramid, 20² · 30 / 3 = 4000, as with two (#20985: more than two rails were refused).
#[test]
fn four_rails_to_the_apex_of_a_pyramid() {
    let apex = Vec3::new(0.0, 0.0, 30.0);
    let rails: Vec<Vec<Vec3>> =
        [(10.0, 10.0), (-10.0, 10.0), (-10.0, -10.0), (10.0, -10.0)].iter().map(|&(x, y)| to_apex_from(x, y, |t| 1.0 - t)).collect();
    let b = crate::loft_to_point_with_rails(&at(0.0), &square(10.0), apex, &rails, RailFit::Scale).unwrap();
    assert!(close(volume(&b), 4000.0, 1e-4), "volume {}", volume(&b));
    let worst = rails.iter().flatten().map(|p| off(&b, *p)).fold(0.0, f64::max);
    assert!(worst < 1e-3, "a rail is {worst} mm off the loft");
}

/// Three straight rails a third of a turn apart up a cone of radius 20 and height 30: the cone,
/// π r² h / 3 = 4000π.
#[test]
fn three_rails_up_a_cone_leave_the_cone() {
    let apex = Vec3::new(0.0, 0.0, 30.0);
    let rails: Vec<Vec<Vec3>> =
        (0..3).map(|i| 2.0 * PI * f64::from(i) / 3.0).map(|a| to_apex_from(20.0 * a.det_cos(), 20.0 * a.det_sin(), |t| 1.0 - t)).collect();
    let b = crate::loft_to_point_with_rails(&at(0.0), &circle(20.0), apex, &rails, RailFit::Scale).unwrap();
    let want = 4000.0 * PI;
    assert!(close(volume(&b), want, 1e-4), "volume {} vs {want}", volume(&b));
    let worst = rails.iter().flatten().map(|p| off(&b, *p)).fold(0.0, f64::max);
    assert!(worst < 1e-3, "a rail is {worst} mm off the loft");
}

/// Four rails curving in up the corners of a square of half side 10, each 1 − t² of the way out
/// at t = z / 30: each station is the square of half side 10 (1 − t²), so the volume is
/// 12000 ∫₀¹ (1 − t²)² dt = 6400.
#[test]
fn four_curved_rails_to_the_apex_shape_every_station() {
    let apex = Vec3::new(0.0, 0.0, 30.0);
    let rails: Vec<Vec<Vec3>> =
        [(10.0, 10.0), (-10.0, 10.0), (-10.0, -10.0), (10.0, -10.0)].iter().map(|&(x, y)| to_apex_from(x, y, |t| 1.0 - t * t)).collect();
    let b = crate::loft_to_point_with_rails(&at(0.0), &square(10.0), apex, &rails, RailFit::Scale).unwrap();
    assert!(close(volume(&b), 6400.0, 1e-3), "volume {}", volume(&b));
    let worst = rails.iter().flatten().map(|p| off(&b, *p)).fold(0.0, f64::max);
    assert!(worst < 1e-2, "a rail is {worst} mm off the loft");
}

/// Three rails of which two start at the same corner of the base cannot be told apart there:
/// refused, naming why.
#[test]
fn three_rails_two_from_one_point_are_refused() {
    let apex = Vec3::new(0.0, 0.0, 30.0);
    let rails: Vec<Vec<Vec3>> = [(10.0, 10.0), (10.0, 10.0), (-10.0, -10.0)].iter().map(|&(x, y)| to_apex_from(x, y, |t| 1.0 - t)).collect();
    let e = crate::loft_to_point_with_rails(&at(0.0), &square(10.0), apex, &rails, RailFit::Scale).unwrap_err();
    assert!(e.to_string().contains("meet a section at the same point"), "{e}");
}

/// A rail that ends beside the apex does not reach the point the loft goes to: refused.
#[test]
fn a_rail_that_misses_the_apex_is_refused() {
    let apex = Vec3::new(0.0, 0.0, 30.0);
    let r: Vec<Vec3> = (0..=60).map(|i| f64::from(i) * 0.5).map(|z| Vec3::new(20.0 - z * 0.5, 0.0, z)).collect();
    let e = crate::loft_to_point_with_rails(&at(0.0), &circle(20.0), apex, &[r], RailFit::Scale).unwrap_err();
    assert!(matches!(e, KernelError::Invalid(_)), "{e:?}");
}

/// A square of half side 10 lofted to a point 30 up along a rail from the middle of one side
/// curving in as x = 10 (1 − t²), t = z / 30. Stretching widens each section only across to the
/// rail: 2 · 10 (1 − t²) by 2 · 10 (1 − t), volume 12000 ∫₀¹ (1 − t²)(1 − t) dt = 5000. Scaling
/// grows it both ways: (2 · 10 (1 − t²))², volume 12000 ∫₀¹ (1 − t²)² dt = 6400.
#[test]
fn a_stretching_rail_to_the_apex_widens_one_way_and_a_scaling_one_both() {
    let apex = Vec3::new(0.0, 0.0, 30.0);
    let r = rail_to_apex(|z| 10.0 * (1.0 - (z / 30.0).det_powi(2)));
    for (fit, want) in [(RailFit::Stretch, 5000.0), (RailFit::Scale, 6400.0)] {
        let b = crate::loft_to_point_with_rails(&at(0.0), &square(10.0), apex, std::slice::from_ref(&r), fit).unwrap();
        assert!(close(volume(&b), want, 1e-3), "{fit:?}: volume {} vs {want}", volume(&b));
        let m = measure(&b).unwrap();
        assert!((m.bbox.max.y - 10.0).abs() < 1e-6 && (m.bbox.max.z - 30.0).abs() < 1e-6, "{fit:?}: {:?}", m.bbox);
    }
}

/// A closed loop of two cubic Béziers lofted to a point along a straight rail from one of its
/// points to the apex: the rail lies on the cone over the loop, so the loft is that cone, the
/// loft to the point without rails (exact ruled walls), area × h / 3.
#[test]
fn a_spline_profile_follows_a_straight_rail_to_the_apex() {
    let apex = Vec3::new(0.0, 0.0, 30.0);
    let (a, b) = (Vec2::new(-10.0, 0.0), Vec2::new(10.0, 0.0));
    let lp = Loop2 {
        segs: vec![
            Seg2::Cubic { p0: a, p1: Vec2::new(-10.0, 12.0), p2: Vec2::new(10.0, 12.0), p3: b },
            Seg2::Cubic { p0: b, p1: Vec2::new(10.0, -12.0), p2: Vec2::new(-10.0, -12.0), p3: a },
        ],
    };
    let r: Vec<Vec3> = (0..=60).map(|i| f64::from(i) / 60.0).map(|t| Vec3::new(10.0 * (1.0 - t), 0.0, 30.0 * t)).collect();
    let railed = crate::loft_to_point_with_rails(&at(0.0), &lp, apex, &[r], RailFit::Scale).unwrap();
    let plain = crate::loft_to_point(&at(0.0), &lp, apex).unwrap();
    let (v, want) = (volume(&railed), volume(&plain));
    assert!(close(v, want, 1e-6), "railed {v} vs plain {want}");
}

/// Surface loft through curved 3D sketch sections (and mixed planar + 3D sections) with 1, 2,
/// and 3 guide rails (#15367): both Scale and Stretch follow every section and guide rail.
#[test]
fn loft_sheet_space_follows_one_two_and_three_rails() {
    use crate::{PointPath, PointPiece, SpaceLoftSection, loft_sheet_space_with_rails};

    let s1 = SpaceLoftSection::Space(PointPath {
        pieces: vec![PointPiece::Spline {
            fit: vec![
                Vec3::new(-40.0, 0.0, -4.0),
                Vec3::new(-20.0, 0.0, -1.0),
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(20.0, 0.0, -1.0),
                Vec3::new(40.0, 0.0, -4.0),
            ],
            reversed: false,
        }],
    });
    let s2 = SpaceLoftSection::Space(PointPath {
        pieces: vec![PointPiece::Spline {
            fit: vec![
                Vec3::new(-40.0, 40.0, -4.0),
                Vec3::new(-20.0, 40.0, -1.0),
                Vec3::new(0.0, 40.0, 0.0),
                Vec3::new(20.0, 40.0, -1.0),
                Vec3::new(40.0, 40.0, -4.0),
            ],
            reversed: false,
        }],
    });
    let rail_pts = |x0: f64, x_mid: f64, z0: f64, z_mid: f64| -> Vec<Vec3> {
        (0..=40)
            .map(|i| {
                let t = f64::from(i) / 40.0;
                let b = (PI * t).det_sin();
                Vec3::new(x0 + (x_mid - x0) * b, 40.0 * t, z0 + (z_mid - z0) * b)
            })
            .collect()
    };
    let r_right = rail_pts(40.0, 55.0, -4.0, -4.0);
    let r_left = rail_pts(-40.0, -50.0, -4.0, -4.0);
    let r_mid = rail_pts(0.0, 0.0, 0.0, 6.0);

    // 1 rail: Scale and Stretch.
    for fit in [RailFit::Scale, RailFit::Stretch] {
        let b = loft_sheet_space_with_rails(&[s1.clone(), s2.clone()], std::slice::from_ref(&r_right), fit).unwrap();
        assert!(b.is_surface());
        let worst = r_right.iter().map(|p| off(&b, *p)).fold(0.0, f64::max);
        assert!(worst < 0.05, "1 rail {fit:?}: worst {worst}");
        assert!(off(&b, Vec3::new(0.0, 0.0, 0.0)) < 1e-4);
        assert!(off(&b, Vec3::new(0.0, 40.0, 0.0)) < 1e-4);
    }

    // 2 rails: Scale and Stretch.
    for fit in [RailFit::Scale, RailFit::Stretch] {
        let b = loft_sheet_space_with_rails(&[s1.clone(), s2.clone()], &[r_left.clone(), r_right.clone()], fit).unwrap();
        assert!(b.is_surface());
        for (idx, r) in [&r_left, &r_right].iter().enumerate() {
            let worst = r.iter().map(|p| off(&b, *p)).fold(0.0, f64::max);
            assert!(worst < 0.05, "2 rails {fit:?} rail {idx}: worst {worst}");
        }
    }

    // 3 rails (solidcore 3..=16 rails path).
    let b3 = loft_sheet_space_with_rails(&[s1.clone(), s2.clone()], &[r_left.clone(), r_mid.clone(), r_right.clone()], RailFit::Scale).unwrap();
    assert!(b3.is_surface());
    for (idx, r) in [&r_left, &r_mid, &r_right].iter().enumerate() {
        let worst = r.iter().map(|p| off(&b3, *p)).fold(0.0, f64::max);
        assert!(worst < 0.05, "3 rails rail {idx}: worst {worst}");
    }

    // Mixed planar + 3D sections with 2 rails.
    let xz = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let flat = SpaceLoftSection::Planar { plane: xz, segs: vec![Seg2::Line { a: Vec2::new(-40.0, -4.0), b: Vec2::new(40.0, -4.0) }] };
    let mixed = loft_sheet_space_with_rails(&[flat, s2], &[r_left.clone(), r_right.clone()], RailFit::Scale).unwrap();
    assert!(mixed.is_surface());
    for (idx, r) in [&r_left, &r_right].iter().enumerate() {
        let worst = r.iter().map(|p| off(&mixed, *p)).fold(0.0, f64::max);
        assert!(worst < 0.05, "mixed rail {idx}: worst {worst}");
    }
}

/// The largest angle (degrees) between the normals either side of any interior knot line of
/// `b`'s spline faces, and between the normals of two faces where they meet: where a loft's
/// walls crease. A smooth B-spline surface can turn a corner only on a knot line.
fn worst_crease(b: &crate::Body) -> f64 {
    let (inside, evals) = knot_creases(b);
    edge_creases(b, &evals).max(inside)
}

/// The largest angle (degrees) between the normals either side of any interior knot line of
/// `b`'s spline faces (its planar faces skipped), and each face's surface.
pub(crate) fn knot_crease(b: &crate::Body) -> f64 {
    knot_creases(b).0
}

/// The unit normal of `e` at (u, v), by solidcore's normal of a surface's partials.
fn surface_normal(e: &solidcore_ops::eval_surface::ExactSurface, u: f64, v: f64) -> Option<Vec3> {
    e.derivs(u, v).and_then(|(_, du, dv)| solidcore_ops::form_curves::selection_normal(du, dv))
}

fn normal_angle(a: Vec3, b: Vec3) -> f64 {
    a.dot(b).abs().min(1.0).det_acos().to_degrees()
}

fn knot_creases(b: &crate::Body) -> (f64, Vec<solidcore_ops::eval_surface::ExactSurface>) {
    use solidcore_ops::eval_surface::ExactSurface;
    use solidcore_record::brep as rb;
    let (normal, angle) = (surface_normal, normal_angle);
    let mut worst = 0.0f64;
    let mut evals = Vec::new();
    for f in &b.record().faces {
        let s = f.nurbs.as_deref().unwrap_or(&f.surface);
        if matches!(s, rb::Surface::Plane { .. } | rb::Surface::PlaneThrough { .. }) {
            continue;
        }
        let (uk, vk, rows, cols) = match s {
            rb::Surface::Spline { u_knots, v_knots, points } => (u_knots, v_knots, points.len(), points[0].len()),
            rb::Surface::RationalSpline { u_knots, v_knots, homogeneous } => (u_knots, v_knots, homogeneous.len(), homogeneous[0].len()),
            other => panic!("a loft face that is not a spline: {other:?}"),
        };
        let e = ExactSurface::new(s).unwrap();
        let range = |k: &Vec<f64>, n: usize| (k[k.len() - n - 1], k[n]);
        let (u0, u1) = range(uk, rows);
        let (v0, v1) = range(vk, cols);
        for (knots, lo, hi, across) in [(uk, u0, u1, (v0, v1)), (vk, v0, v1, (u0, u1))] {
            let mut lines: Vec<f64> = knots.iter().copied().filter(|k| *k > lo && *k < hi).collect();
            lines.dedup();
            let eps = 1e-7 * (hi - lo);
            // Each knot line with the knots (or ends) either side of it: its probes stay in the
            // two spans that meet there, however short, at most half way across each.
            let bounds: Vec<f64> = std::iter::once(lo).chain(lines.iter().copied()).chain(std::iter::once(hi)).collect();
            for w in bounds.windows(3) {
                let &[before, k, after] = w else { continue };
                let (below, above) = (k - eps.min(0.5 * (k - before)), k + eps.min(0.5 * (after - k)));
                for j in 1..64 {
                    let t = across.0 + (across.1 - across.0) * f64::from(j) / 64.0;
                    let (a, c) = if std::ptr::eq(knots, uk) { ((below, t), (above, t)) } else { ((t, below), (t, above)) };
                    if let (Some(na), Some(nc)) = (normal(&e, a.0, a.1), normal(&e, c.0, c.1)) {
                        worst = worst.max(angle(na, nc));
                    }
                }
            }
        }
        // A closed wall's seam: where its two ends in one direction are one curve, the normals at
        // the two ends.
        for (lo, hi, across, along_u) in [(u0, u1, (v0, v1), true), (v0, v1, (u0, u1), false)] {
            let at = |x: f64, t: f64| if along_u { (x, t) } else { (t, x) };
            let ts: Vec<f64> = (1..32).map(|j| across.0 + (across.1 - across.0) * f64::from(j) / 32.0).collect();
            let closed = ts.iter().all(|&t| {
                let (a, b) = (at(lo, t), at(hi, t));
                matches!((e.point([a.0, a.1]), e.point([b.0, b.1])), (Some(p), Some(q)) if p.dist(q) < 1e-6)
            });
            if closed {
                for &t in &ts {
                    let (a, b) = (at(lo, t), at(hi, t));
                    if let (Some(na), Some(nb)) = (normal(&e, a.0, a.1), normal(&e, b.0, b.1)) {
                        worst = worst.max(angle(na, nb));
                    }
                }
            }
        }
        evals.push(e);
    }
    (worst, evals)
}

/// The largest angle (degrees) between the normals of two of the surfaces `evals` where an edge
/// of `b` lies on both.
fn edge_creases(b: &crate::Body, evals: &[solidcore_ops::eval_surface::ExactSurface]) -> f64 {
    let (normal, angle) = (surface_normal, normal_angle);
    let mut worst = 0.0f64;
    // Where two faces meet: each edge's points with the normals of the faces they lie on.
    for edge in &b.record().edges {
        let curve = edge.nurbs.as_deref().unwrap_or(&edge.curve);
        let Ok(c) = solidcore_ops::eval_curve::ExactCurve::read(curve) else { continue };
        for j in 1..32 {
            let t = edge.interval[0] + (edge.interval[1] - edge.interval[0]) * f64::from(j) / 32.0;
            let Some(p) = c.point(t) else { continue };
            let ns: Vec<Vec3> = evals
                .iter()
                .filter_map(|e| {
                    let uv = e.project(p, None, 1e-3)?;
                    (e.point(uv)?.dist(p) < 1e-3).then(|| normal(e, uv[0], uv[1])).flatten()
                })
                .collect();
            for (i, a) in ns.iter().enumerate() {
                for c in &ns[i + 1..] {
                    worst = worst.max(angle(*a, *c));
                }
            }
        }
    }
    worst
}

/// The bow, middle and stern sections of a 10 m hull half (the reporter's design, #17014): the
/// bow one cubic of a control point spline, the middle a fit point spline through four points
/// (three spans), the stern one through three (two spans), on the planes x = 0, 5000 and 10000
/// mm. The sheer and the keel, fit point splines through three points each, are its rails.
const HULL_BOW: [[[f64; 2]; 4]; 1] =
    [[[73.46852648625567, 1200.0], [55.963416745851866, -59.9165686106924], [49.436456481958885, -160.0], [0.0, -160.0]]];
const HULL_MID: [[[f64; 2]; 4]; 3] = [
    [
        [0.0, -598.2672636640214],
        [223.18523582208115, -598.267263663996],
        [446.3704716441623, -598.2672636639707],
        [677.7819068022229, -566.2054570569107],
    ],
    [
        [677.7819068022229, -566.2054570569107],
        [870.6172209512551, -539.488330718556],
        [1069.164726315147, -490.5078039259713],
        [1217.1323203107595, -396.47147747198653],
    ],
    [[1217.1323203107595, -396.47147747198653], [1649.999999999049, -121.37552342306236], [1649.9999999995246, 539.3122382884688], [1650.0, 1200.0]],
];
const HULL_STERN: [[[f64; 2]; 4]; 2] = [
    [[0.0, 0.0], [597.0850021228213, 1.7053025658242404e-10], [1194.1700042456423, 3.410605131648481e-10], [1403.0067277448377, 341.9896159153306]],
    [[1403.0067277448377, 341.9896159153306], [1527.878325104152, 546.4785051492572], [1513.939162552076, 873.2392525746286], [1500.0, 1200.0]],
];
const HULL_SHEER: [[[f64; 3]; 4]; 2] = [
    [
        [0.0, 73.46852648625567, 1200.0],
        [1646.1718182804846, 746.8477244249918, 1200.0],
        [3292.3436365609696, 1420.2269223637281, 1200.0],
        [5000.0, 1650.0, 1200.0],
    ],
    [
        [5000.0, 1650.0, 1200.0],
        [6629.350027062898, 1869.2365971752206, 1200.0],
        [8314.675013531449, 1684.6182985876103, 1200.0],
        [10000.0, 1500.0, 1200.0],
    ],
];
const HULL_KEEL: [[[f64; 3]; 4]; 2] = [
    [[0.0, 0.0, -160.0], [1627.7635723078345, 0.0, -388.7205147027603], [3255.5271446156685, 0.0, -617.4410294055206], [4880.0, 0.0, -600.0]],
    [[4880.0, 0.0, -600.0], [6589.094991330999, 0.0, -581.650431460377], [8294.5474956655, 0.0, -290.8252157301885], [10000.0, 0.0, 0.0]],
];

/// Each of the hull's sections is one drawn spline: every span after the first joins the one
/// before.
fn hull_joins() -> Vec<Vec<bool>> {
    hull_sections().iter().map(|(_, segs)| (0..segs.len()).map(|i| i > 0).collect()).collect()
}

fn hull_sections() -> Vec<(Plane, Vec<Seg2>)> {
    let station = |x: f64| Plane { origin: Vec3::new(x, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
    vec![(station(0.0), cubics(&HULL_BOW)), (station(5000.0), cubics(&HULL_MID)), (station(10000.0), cubics(&HULL_STERN))]
}

/// A surface loft through sections drawn as one spline each is one face, as smooth as its
/// sections, with its rails and without (#17014): each spline's spans are one curve for the loft.
/// Before, the spans paired one by one (the bow's one span halved to match), the skin creased
/// between the sections where their spans' speed ratios differ, and the hull came out in three
/// faces meeting at 10.5° and 16.7°.
#[test]
fn a_loft_through_one_spline_a_section_is_one_smooth_face() {
    let sections = hull_sections();
    let rails = [cubic_rail(&HULL_SHEER), cubic_rail(&HULL_KEEL)];
    for rails in [&rails[..], &[]] {
        let b = crate::loft_sheet_with_rails_joined(&sections, &hull_joins(), rails, RailFit::Scale).unwrap();
        let crease = worst_crease(&b);
        eprintln!("rails {}: {} faces, worst crease {crease:.3e} deg", rails.len(), b.face_count());
        assert_eq!(b.face_count(), 1, "{} rails", rails.len());
        assert!(crease < 1e-3, "{} rails: the walls crease by {crease}°", rails.len());
        for r in rails {
            let worst = r.iter().map(|p| off(&b, *p)).fold(0.0, f64::max);
            assert!(worst < 1.0, "a rail is {worst} mm off the loft");
        }
    }
}

/// The number of distinct interior knots of `b`'s spline faces, in both directions: the knot
/// lines of a loft's walls.
fn knot_lines(b: &crate::Body) -> usize {
    use solidcore_record::brep as rb;
    let distinct = |k: &[f64]| {
        let (lo, hi) = (k[0], k[k.len() - 1]);
        let mut v: Vec<f64> = k.iter().copied().filter(|x| *x > lo && *x < hi).collect();
        v.dedup();
        v.len()
    };
    b.record()
        .faces
        .iter()
        .map(|f| match f.nurbs.as_deref().unwrap_or(&f.surface) {
            rb::Surface::Spline { u_knots, v_knots, .. } | rb::Surface::RationalSpline { u_knots, v_knots, .. } => {
                distinct(u_knots) + distinct(v_knots)
            }
            _ => 0,
        })
        .sum()
}

/// The sketch's fit point spline through `points`, open with natural ends or closed
/// (`periodic`), chord-length parametrised, as its cubic Bézier spans: the kernel's fit
/// (`solidcore_ops::fit_projection::fit_beziers`), which the sketch's spline is.
pub(crate) fn fit_cubics(points: &[Vec2], periodic: bool) -> Vec<Seg2> {
    // A closed fit takes its first point again at the end.
    let q: Vec<Vec2> = if periodic { points.iter().chain(points.first()).copied().collect() } else { points.to_vec() };
    solidcore_ops::fit_projection::fit_beziers(&q, periodic).unwrap().into_iter().map(|[p0, p1, p2, p3]| Seg2::Cubic { p0, p1, p2, p3 }).collect()
}

/// Every piece after the first of each section joins the one before: one drawn curve each.
fn all_joined(sections: &[(Plane, Vec<Seg2>)]) -> Vec<Vec<bool>> {
    sections.iter().map(|(_, segs)| (0..segs.len()).map(|i| i > 0).collect()).collect()
}

/// Sections alike to a millionth (#17014's review: half of a circle of radius 15 and half of
/// one of radius 20 made a millionth flatter, seven fit points each, the second's chords equal to
/// about 1e-7 where the first's are equal): their joint knots fall some 1e-8 apart, which would
/// put control points closer than the kernel holds them apart; they share one knot instead, and
/// the loft builds as one face.
#[test]
fn sections_alike_within_a_millionth_share_their_knots_and_build() {
    let round = [[0.0, 5.0], [7.5, 7.009618943], [12.990381057, 12.5], [15.0, 20.0], [12.990381057, 27.5], [7.5, 32.990381057], [0.0, 35.0]];
    let flatter =
        [[0.0, 2e-05], [10.0, 2.679509245], [17.320508076, 10.00001], [20.0, 20.0], [17.320508076, 29.99999], [10.0, 37.320490755], [0.0, 39.99998]];
    let pts = |p: &[[f64; 2]]| p.iter().map(|q| Vec2::new(q[0], q[1])).collect::<Vec<_>>();
    let sections = [(at(0.0), fit_cubics(&pts(&round), false)), (at(60.0), fit_cubics(&pts(&flatter), false))];
    let b = crate::loft_sheet_with_rails_joined(&sections, &all_joined(&sections), &[], RailFit::Scale).unwrap();
    assert_eq!(b.face_count(), 1);
    // One knot line at each of the five inner fit points, shared by both sections.
    assert_eq!(knot_lines(&b), 5);
}

/// Two cubics meeting tangent at the origin of a section plane, along the direction `ang` in it,
/// `la` and `lb` long, bending by `bend` (the design study's shapes).
fn tangent_cubics(ang: f64, la: f64, lb: f64, bend: f64) -> Vec<Seg2> {
    let t = Vec2::new(ang.det_cos(), ang.det_sin());
    let n = Vec2::new(-ang.det_sin(), ang.det_cos());
    let a0 = t * -la + n * (bend * la);
    let b1 = t * lb + n * (bend * lb);
    vec![
        Seg2::Cubic { p0: a0, p1: a0 + (t - n * (1.5 * bend)) * (la / 3.0), p2: t * (-la / 3.0), p3: Vec2::ZERO },
        Seg2::Cubic { p0: Vec2::ZERO, p1: t * (lb / 3.0), p2: b1 - (t + n * (1.5 * bend)) * (lb / 3.0), p3: b1 },
    ]
}

/// A line `a` long, a quarter arc of radius `r` and a line `b` long, each drawn on its own,
/// meeting tangent, turned by `ang` in the section plane.
fn line_arc_line(ang: f64, a: f64, r: f64, b: f64) -> Vec<Seg2> {
    let turn = |p: Vec2| Vec2::new(ang.det_cos() * p.x - ang.det_sin() * p.y, ang.det_sin() * p.x + ang.det_cos() * p.y);
    let e = Vec2::new(a + r, r);
    vec![
        Seg2::Line { a: turn(Vec2::ZERO), b: turn(Vec2::new(a, 0.0)) },
        Seg2::Arc { center: turn(Vec2::new(a, r)), radius: r, start: ang - std::f64::consts::FRAC_PI_2, sweep: std::f64::consts::FRAC_PI_2 },
        Seg2::Line { a: turn(e), b: turn(e + Vec2::new(0.0, b)) },
    ]
}

/// Tangent joints between separately drawn curves (#17014, the third part): two cubics turned
/// another way in each of three sections, and a line, a quarter arc and a line, turned, of other
/// proportions in each. Each section is tangent at its joints, each with its own speed ratio, so
/// the walls creased between the sections (some 27° and 25° in the design study). Each run
/// either side is reparametrised to one ratio (and an arc's weights made stationary at the joint,
/// without which the second still creases); the walls still meet at an edge there, now without
/// turning.
#[test]
fn tangent_joints_between_drawn_curves_do_not_crease() {
    let station = |k: f64| Plane { origin: Vec3::new(60.0 * k, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
    let cubics = [(0.0, 30.0, 20.0, 0.3), (0.5, 15.0, 40.0, 0.2), (-0.4, 25.0, 10.0, 0.4)];
    let lal = [(0.0, 30.0, 5.0, 20.0), (0.4, 20.0, 15.0, 25.0), (-0.3, 40.0, 2.0, 10.0)];
    let cubic_sections: Vec<(Plane, Vec<Seg2>)> =
        cubics.iter().enumerate().map(|(k, c)| (station(k as f64), tangent_cubics(c.0, c.1, c.2, c.3))).collect();
    // The second section's arc drawn as one arc held in two halves: a run of two spans.
    let lal_sections: Vec<(Plane, Vec<Seg2>)> = lal
        .iter()
        .enumerate()
        .map(|(k, c)| {
            let mut segs = line_arc_line(c.0, c.1, c.2, c.3);
            if k == 1 {
                let (a, b) = segs[1].split_half();
                segs.splice(1..2, [a, b]);
            }
            (station(k as f64), segs)
        })
        .collect();
    let lal_joins: Vec<Vec<bool>> = lal_sections.iter().map(|(_, s)| (0..s.len()).map(|i| s.len() == 4 && i == 2).collect()).collect();
    let cubic_joins: Vec<Vec<bool>> = cubic_sections.iter().map(|(_, s)| vec![false; s.len()]).collect();
    for (sections, joins, walls) in [(cubic_sections, cubic_joins, 2), (lal_sections, lal_joins, 3)] {
        let b = crate::loft_sheet_with_rails_joined(&sections, &joins, &[], RailFit::Scale).unwrap();
        // A wall per drawn curve: the joints stay edges.
        assert_eq!(b.face_count(), walls);
        // The crease measure's own floor is some 1e-5° (normals a breath either side of a knot
        // line, or at a projected point, on a curved wall).
        let crease = worst_crease(&b);
        assert!(crease < 1e-3, "the walls crease by {crease}°");
    }
}

/// The ellipse about `c` with half-axes `a` along the plane's x and `b` along its y, as the
/// sketch's ellipse goes to the loft: four quarter conics from the end of its major axis, one
/// drawn curve.
fn ellipse_quarters(c: Vec2, a: f64, b: f64) -> Vec<Seg2> {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    let at = |sx: f64, sy: f64| c + Vec2::new(sx * a, sy * b);
    // Each quarter's start, its corner (the conic's apex) and its end, counter-clockwise.
    [
        ((1.0, 0.0), (1.0, 1.0), (0.0, 1.0)),
        ((0.0, 1.0), (-1.0, 1.0), (-1.0, 0.0)),
        ((-1.0, 0.0), (-1.0, -1.0), (0.0, -1.0)),
        ((0.0, -1.0), (1.0, -1.0), (1.0, 0.0)),
    ]
    .iter()
    .map(|&(s, k, e)| Seg2::Conic { a: at(s.0, s.1), apex: at(k.0, k.1), b: at(e.0, e.1), w })
    .collect()
}

/// #25084: a fuselage of three sections (half-axes 22 by 20, then circles of radius 40 and 10)
/// along four fit point rails, over its top, its bottom and both its sides, each section one
/// drawn curve: an ellipse (four quarter conics), or a closed fit point spline through 8, 12 and
/// 16 points of it (as many cubic spans, the four where the rails cross among them). Along one
/// or two rails each drawn curve goes to the skin as one curve (#17014); along three or more it
/// does too now, so the wall is as smooth as its sections: no knot line of it and not its seam
/// turns.
#[test]
fn a_fuselage_of_one_curve_a_section_along_four_rails_does_not_crease() {
    let station = |x: f64| Plane { origin: Vec3::new(x, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
    // Each section's station, centre height, half-axes and fit point count.
    let shapes: [(f64, f64, f64, f64, u32); 3] = [(30.0, 0.0, 22.0, 20.0, 8), (150.0, 5.0, 40.0, 40.0, 12), (380.0, 5.0, 10.0, 10.0, 16)];
    let ellipses: Vec<(Plane, Loop2)> =
        shapes.iter().map(|&(x, z, a, b, _)| (station(x), Loop2 { segs: ellipse_quarters(Vec2::new(0.0, z), a, b) })).collect();
    // Each spline through the four points where the rails cross its section (its sides on the
    // plane z = 0, its top and bottom) and as many again between each two of them, counter-
    // clockwise from the side the ellipse starts at.
    let splines: Vec<(Plane, Loop2)> = shapes
        .iter()
        .map(|&(x, z, a, b, n)| {
            let side = (-z / b).det_asin();
            let marks = [side, 0.5 * PI, PI - side, 1.5 * PI, side + 2.0 * PI];
            let m = n / 4;
            let points: Vec<Vec2> = marks
                .windows(2)
                .flat_map(|w| (0..m).map(move |j| w[0] + (w[1] - w[0]) * f64::from(j) / f64::from(m)))
                .map(|t| Vec2::new(a * t.det_cos(), z + b * t.det_sin()))
                .collect();
            (station(x), Loop2 { segs: fit_cubics(&points, true) })
        })
        .collect();
    // Each rail a fit point spline in the XZ plane (over the top and the bottom) or the XY plane
    // (both sides).
    let rail = |points: &[[f64; 2]], xz: bool| {
        let pts: Vec<Vec2> = points.iter().map(|p| Vec2::new(p[0], p[1])).collect();
        let lift = |p: Vec2| if xz { [p.x, 0.0, p.y] } else { [p.x, p.y, 0.0] };
        let pieces: Vec<[[f64; 3]; 4]> = fit_cubics(&pts, false)
            .into_iter()
            .map(|s| match s {
                Seg2::Cubic { p0, p1, p2, p3 } => [lift(p0), lift(p1), lift(p2), lift(p3)],
                other => panic!("a fit that is not cubic: {other:?}"),
            })
            .collect();
        cubic_rail(&pieces)
    };
    let side = 1575f64.sqrt();
    let stern = 75f64.sqrt();
    let rails = [
        rail(&[[30.0, 20.0], [80.0, 42.0], [150.0, 45.0], [260.0, 35.0], [380.0, 15.0]], true),
        rail(&[[30.0, -20.0], [90.0, -38.0], [150.0, -35.0], [270.0, -15.0], [380.0, -5.0]], true),
        rail(&[[30.0, 22.0], [90.0, 40.0], [150.0, side], [260.0, 26.0], [380.0, stern]], false),
        rail(&[[30.0, -22.0], [90.0, -40.0], [150.0, -side], [260.0, -26.0], [380.0, -stern]], false),
    ];
    // Along the top and bottom rails alone each drawn curve already goes to the skin as one curve
    // (#17014): along all four the wall has as many faces as along those two.
    for (name, sections) in [("ellipses", &ellipses), ("splines", &splines)] {
        let joins: Vec<bool> = sections.iter().flat_map(|(_, l)| (0..l.segs.len()).map(|i| i > 0)).collect();
        let two = crate::loft_with_rails_joined(sections, &joins, &rails[..2], RailFit::Scale).unwrap();
        let b = crate::loft_with_rails_joined(sections, &joins, &rails, RailFit::Scale).unwrap();
        let crease = knot_crease(&b);
        eprintln!("{name}: {} faces ({} along two rails), worst crease {crease:.3e} deg", b.face_count(), two.face_count());
        assert_eq!(b.face_count(), two.face_count(), "{name}");
        // The crease measure's own floor is some 1e-5° (as in the test above).
        assert!(crease < 1e-3, "{name}: the wall creases by {crease}°");
    }
}

/// A surface loft through 3D sketch sections with no guide rails runs through the sections' own
/// curves, exactly (#32055): two V-shaped polylines one above the other make the two flat strips
/// between them, corner to corner, with none of a sampled blend's overshoot. A strip with no area
/// and a section too large for the skin are typed refusals, which a caller may build another way.
#[test]
fn loft_sheet_space_without_rails_follows_the_sections_exactly() {
    use crate::{PointPath, PointPiece, SpaceLoftSection, loft_sheet_space_with_rails};

    // Each section: (0, 0) → (10, 10) → (20, 0) in x/y, at height z. The loft between z = 0 and
    // z = 30 is two planar strips, each 30 by √200: area 2 · 30 · √200.
    let v = |z: f64| {
        SpaceLoftSection::Space(PointPath {
            pieces: vec![PointPiece::Polyline(vec![Vec3::new(0.0, 0.0, z), Vec3::new(10.0, 10.0, z), Vec3::new(20.0, 0.0, z)])],
        })
    };
    for fit in [RailFit::Scale, RailFit::Stretch] {
        let b = loft_sheet_space_with_rails(&[v(0.0), v(30.0)], &[], fit).unwrap();
        assert!(b.is_surface());
        let m = measure(&b).unwrap();
        // 2 · 30 · √200.
        let want = 848.528_137_423_857_1;
        assert!(close(m.area, want, 1e-9), "{fit:?}: area {} vs {want}", m.area);
        // Never past the sections: the corner line stays at (10, 10) and nothing leaves x ∈ [0, 20], y ≥ 0.
        assert!(m.bbox.min.x.abs() < 1e-6 && (m.bbox.max.x - 20.0).abs() < 1e-6 && m.bbox.min.y.abs() < 1e-6, "{:?}", m.bbox);
        assert!((m.bbox.max.y - 10.0).abs() < 1e-6, "{:?}", m.bbox);
        for z in [0.0, 7.5, 15.0, 30.0] {
            assert!(off(&b, Vec3::new(10.0, 10.0, z)) < 1e-9, "corner at z = {z}");
        }
    }

    // An L moved 10 along its first leg: that leg's two copies lie on the x axis, a strip with no
    // area. Refused by its kind (curve 1 of sections 1 and 2), not by the skin failing.
    let ell = |dx: f64| {
        SpaceLoftSection::Space(PointPath {
            pieces: vec![PointPiece::Polyline(vec![Vec3::new(dx, 0.0, 0.0), Vec3::new(dx + 10.0, 0.0, 0.0), Vec3::new(dx + 10.0, 10.0, 0.0)])],
        })
    };
    let flat = loft_sheet_space_with_rails(&[ell(0.0), ell(10.0)], &[], RailFit::Scale).unwrap_err();
    assert_eq!(flat, KernelError::DegenerateStrip { section: 0, curve: 0, column: false });
    assert!(flat.to_string().contains("curve 1 of sections 1 and 2"), "{flat}");
    // Three copies along the leg: skinned at degree 2 through the whole column of legs, every
    // section's on the line, so the refusal names the column, not a pair of its sections.
    let column = loft_sheet_space_with_rails(&[ell(0.0), ell(10.0), ell(20.0)], &[], RailFit::Scale).unwrap_err();
    assert_eq!(column, KernelError::DegenerateStrip { section: 0, curve: 0, column: true });
    assert!(column.to_string().contains("curve 1 of every section"), "{column}");
    // A third section off the line: skinned at degree 2 across all three, the strip between the
    // two copies of the leg bends off it, so it has area and the loft builds.
    let lifted = SpaceLoftSection::Space(PointPath {
        pieces: vec![PointPiece::Polyline(vec![Vec3::new(20.0, 0.0, 10.0), Vec3::new(30.0, 0.0, 10.0), Vec3::new(30.0, 10.0, 10.0)])],
    });
    let three = loft_sheet_space_with_rails(&[ell(0.0), ell(10.0), lifted], &[], RailFit::Scale).unwrap();
    assert!(measure(&three).unwrap().area > 0.0);
    // Moved across it instead, every strip has area.
    let across = |dy: f64| {
        SpaceLoftSection::Space(PointPath {
            pieces: vec![PointPiece::Polyline(vec![Vec3::new(0.0, dy, 0.0), Vec3::new(10.0, dy, 0.0), Vec3::new(10.0, dy + 10.0, 1.0)])],
        })
    };
    assert!(loft_sheet_space_with_rails(&[across(0.0), across(-10.0)], &[], RailFit::Scale).is_ok());

    // More pieces in a section than the exact loft takes: TooLarge, not an invalid input.
    let zigzag = |z: f64| {
        SpaceLoftSection::Space(PointPath {
            pieces: vec![PointPiece::Polyline((0..=4097).map(|i| Vec3::new(f64::from(i), f64::from(i % 2), z)).collect())],
        })
    };
    let refused = loft_sheet_space_with_rails(&[zigzag(0.0), zigzag(10.0)], &[], RailFit::Scale).unwrap_err();
    assert!(matches!(refused, KernelError::TooLarge(_)), "{refused:?}");
}

/// A surface loft whose section slides along one of its own straight pieces (#32998): the strip
/// between that piece's two copies is a line and is left out, where the loft failed with "status
/// 1001". An L moved 10 along its first leg leaves the 10 by 10 square between the second legs:
/// drawn on planes without a rail, and drawn in space along a straight rail at either end and along
/// both. On planes along a rail: an L turned about its first leg, here 5 long, its other leg going
/// from the end (10, 10, 0) to (10, 8, 6), a triangle of ½ · 10 · 6. A closed section too: the
/// square from x = 0 to 10 lofted to one standing on the same line from x = 5 to 15. Its walls face
/// out of the squares, as they do with the second one 0.01 off the line: the middle of the side on
/// the line, which has no wall, is a point of the wall at x = 0 to 5, and does not turn it. Two
/// such squares drawn in space on one side leave two triangles of 50 and the 10 by 10√2 wall
/// between their far sides. Connectors at the corners of the L in space pair the same strips. Two
/// lines on one line leave nothing, and the loft says so.
#[test]
fn a_surface_loft_leaves_out_a_strip_with_no_area() {
    use crate::{PointPath, PointPiece, SpaceLoftPoint, SpaceLoftSection, loft_sheet_space_connected, loft_sheet_space_with_rails};

    let p = Vec2::new;
    let chain = |pts: &[Vec2]| -> Vec<Seg2> { pts.windows(2).map(|w| Seg2::Line { a: w[0], b: w[1] }).collect() };
    let flat = |d: f64| (at(0.0), chain(&[p(d, 0.0), p(d + 10.0, 0.0), p(d + 10.0, 10.0)]));
    let corners = |d: f64| [Vec3::new(d, 0.0, 0.0), Vec3::new(d + 10.0, 0.0, 0.0), Vec3::new(d + 10.0, 10.0, 0.0)];
    let space = |d: f64| SpaceLoftSection::Space(PointPath { pieces: vec![PointPiece::Polyline(corners(d).to_vec())] });
    let low = vec![Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0)];
    let high = vec![Vec3::new(10.0, 10.0, 0.0), Vec3::new(20.0, 10.0, 0.0)];
    let square_strip = |b: &crate::Body, case: &str| {
        let m = measure(b).unwrap();
        assert!(b.is_surface() && b.face_count() == 1, "{case}: {} faces", b.face_count());
        assert!(close(m.area, 100.0, 1e-9), "{case}: {}", m.area);
        assert!((m.bbox.min.x - 10.0).abs() < 1e-6 && (m.bbox.max.x - 20.0).abs() < 1e-6, "{case}: {:?}", m.bbox);
    };
    square_strip(&loft_sheet_with_rails(&[flat(0.0), flat(10.0)], &[], RailFit::Scale).unwrap(), "on planes");
    let turned = (Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::new(0.0, 0.8, 0.6) }, chain(&[p(5.0, 0.0), p(10.0, 0.0), p(10.0, 10.0)]));
    let end = vec![Vec3::new(10.0, 10.0, 0.0), Vec3::new(10.0, 8.0, 6.0)];
    for fit in [RailFit::Scale, RailFit::Stretch] {
        for (case, rails) in [("one", vec![low.clone()]), ("the other", vec![high.clone()]), ("both", vec![low.clone(), high.clone()])] {
            // (without rails these are refused by the strip, and a caller blends them)
            square_strip(&loft_sheet_space_with_rails(&[space(0.0), space(10.0)], &rails, fit).unwrap_or_else(|e| panic!("{case}: {e}")), case);
        }
        for rails in [vec![], vec![end.clone()]] {
            let b = loft_sheet_with_rails(&[flat(0.0), turned.clone()], &rails, fit).unwrap_or_else(|e| panic!("{} rails: {e}", rails.len()));
            assert_eq!(b.face_count(), 1);
            assert!(close(measure(&b).unwrap().area, 30.0, 1e-9), "{} rails: {}", rails.len(), measure(&b).unwrap().area);
        }
    }

    let corner = |d: f64| SpaceLoftPoint { at: corners(d)[1], piece: 0, fraction: 0.5 };
    let paired =
        loft_sheet_space_connected(&[space(0.0), space(10.0)], &[vec![], vec![]], &[vec![corner(0.0), corner(10.0)]], true, false, true).unwrap();
    square_strip(&paired, "a connector");

    let around = |up: Vec3| {
        let far = Vec3::new(10.0, 0.0, 0.0);
        SpaceLoftSection::Space(PointPath { pieces: vec![PointPiece::Polyline(vec![Vec3::ZERO, far, far + up, up, Vec3::ZERO])] })
    };
    let hinged = loft_sheet_space_with_rails(&[around(Vec3::Y * 10.0), around(Vec3::Z * 10.0)], &[], RailFit::Scale).unwrap();
    assert_eq!(hinged.face_count(), 3);
    let want = 100.0 + 100.0 * 2f64.sqrt();
    assert!(close(measure(&hinged).unwrap().area, want, 1e-9), "{}", measure(&hinged).unwrap().area);

    let standing = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let ring = |x: f64, y: f64| Loop2::polygon(&[p(x, y), p(x + 10.0, y), p(x + 10.0, 10.0), p(x, 10.0)]).segs;
    for (y, faces) in [(0.01, 4), (0.0, 3)] {
        let b = loft_sheet_with_rails(&[(at(0.0), ring(0.0, 0.0)), (standing, ring(5.0, y))], &[], RailFit::Scale).unwrap();
        assert_eq!(b.face_count(), faces, "{y} off the line");
        let query = solidcore_ops::query::Query::new(b.record());
        // The middle of the straight line from a side's middle to its partner's, and the way out.
        let half = 0.5 * y;
        for (on, out) in [
            (Vec3::new(2.5, 2.5, 2.5 + 0.5 * half), Vec3::X * -1.0),
            (Vec3::new(12.5, 2.5, 2.5 + 0.5 * half), Vec3::X),
            (Vec3::new(7.5, 5.0, 5.0), Vec3::new(0.0, 1.0, 1.0)),
        ] {
            let (_, f) = query.faces_at(on, 1e-6).first().copied().unwrap_or_else(|| panic!("no wall at {on:?}, {y} off the line"));
            let n = query.face_normal(f, query.face_uv(f, on, 1e-6).unwrap()).unwrap();
            assert!(n.dot(out) > 0.0, "the wall at {on:?} faces {n:?}, {y} off the line");
        }
    }

    let on_x = |d: f64| (at(0.0), chain(&[p(d, 0.0), p(d + 10.0, 0.0)]));
    let back = |d: f64| (at(0.0), chain(&[p(d + 10.0, 0.0), p(d, 0.0)]));
    // (centred on the first, the skin makes a face of no area, and the check refuses it)
    let centred = (at(0.0), chain(&[p(2.0, 0.0), p(8.0, 0.0)]));
    for second in [on_x(10.0), back(10.0), back(0.0), centred] {
        let nothing = loft_sheet_with_rails(&[on_x(0.0), second], &[], RailFit::Scale).unwrap_err();
        assert!(matches!(&nothing, KernelError::Invalid(m) if m.starts_with("the loft has no area")), "{nothing:?}");
    }
    // The second leg down where the first section's is up: the one strip with an area folds
    // (#33629), which is what the refusal says.
    let down = (at(0.0), chain(&[p(10.0, 0.0), p(20.0, 0.0), p(20.0, -4.0)]));
    let folds = loft_sheet_with_rails(&[flat(0.0), down], &[], RailFit::Scale).unwrap_err();
    assert!(matches!(&folds, KernelError::Invalid(m) if m.contains("fold")), "{folds:?}");
}

/// Closed sections drawn in space (#32025) are paired as a planar loft pairs closed sections, each
/// in its mean plane, and lofted through their own curves: the issue's quad, its corners
/// alternately 4 up, to the same quad 30 higher is four flat strips of 20 by 30 (2400), every
/// corner line on the sections' corners, also with the second quad started at another corner and
/// drawn the other way round. A half circle closed by two lines dipping 4 below its plane (the
/// arc leaning to the section's mean plane) to the same 30 higher is the cylinder over its
/// outline, 30 · (10π + 2√125). Open and closed together, a closed section with rails, and a
/// closed section with no area are refused.
#[test]
fn loft_sheet_space_through_closed_sections_follows_them_exactly() {
    use crate::{PathSeg, PointPath, PointPiece, SpaceLoftSection, loft_sheet_space_with_rails};

    let quad = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(20.0, 0.0, 4.0), Vec3::new(20.0, 20.0, 0.0), Vec3::new(0.0, 20.0, 4.0)];
    let ring = |order: &[usize], z: f64| {
        let mut pts: Vec<Vec3> = order.iter().map(|i| quad[*i] + Vec3::new(0.0, 0.0, z)).collect();
        pts.push(pts[0]);
        SpaceLoftSection::Space(PointPath { pieces: vec![PointPiece::Polyline(pts)] })
    };
    for (what, second) in [("as drawn", ring(&[0, 1, 2, 3], 30.0)), ("started at another corner, the other way", ring(&[2, 1, 0, 3], 30.0))] {
        let b = loft_sheet_space_with_rails(&[ring(&[0, 1, 2, 3], 0.0), second], &[], RailFit::Scale).unwrap();
        assert!(b.is_surface(), "{what}");
        let m = measure(&b).unwrap();
        assert!(close(m.area, 2400.0, 1e-9), "{what}: area {}", m.area);
        assert!(m.bbox.min.x.abs() < 1e-9 && (m.bbox.max.x - 20.0).abs() < 1e-9 && (m.bbox.max.z - 34.0).abs() < 1e-9, "{what}: {:?}", m.bbox);
        for c in quad {
            for z in [0.0, 12.5, 30.0] {
                assert!(off(&b, c + Vec3::new(0.0, 0.0, z)) < 1e-9, "{what}: corner {c:?} at z + {z}");
            }
        }
    }

    // The half circle of radius 10 in z = 0 from (10, 0) round through (0, 10), back through
    // (0, -5, -4).
    let d = |z: f64| {
        let at = |x: f64, y: f64, h: f64| Vec3::new(x, y, h + z);
        SpaceLoftSection::Space(PointPath {
            pieces: vec![
                PointPiece::Spans(vec![PathSeg::Arc {
                    a: at(10.0, 0.0, 0.0),
                    center: at(0.0, 0.0, 0.0),
                    axis: Vec3::new(0.0, 0.0, 1.0),
                    angle: std::f64::consts::PI,
                }]),
                PointPiece::Polyline(vec![at(-10.0, 0.0, 0.0), at(0.0, -5.0, -4.0), at(10.0, 0.0, 0.0)]),
            ],
        })
    };
    let b = loft_sheet_space_with_rails(&[d(0.0), d(30.0)], &[], RailFit::Scale).unwrap();
    let m = measure(&b).unwrap();
    let want = 30.0 * (10.0 * std::f64::consts::PI + 2.0 * 125f64.sqrt());
    assert!(close(m.area, want, 1e-9), "area {} vs {want}", m.area);
    assert!((m.bbox.min.y + 5.0).abs() < 1e-9 && (m.bbox.max.y - 10.0).abs() < 1e-9 && (m.bbox.max.z - 30.0).abs() < 1e-9, "{:?}", m.bbox);
    for z in [0.0, 15.0, 30.0] {
        assert!(off(&b, Vec3::new(0.0, 10.0, z)) < 1e-9 && off(&b, Vec3::new(0.0, -5.0, z - 4.0)) < 1e-9, "at z = {z}");
    }

    let open = SpaceLoftSection::Space(PointPath { pieces: vec![PointPiece::Polyline(vec![Vec3::new(0.0, 0.0, 40.0), Vec3::new(20.0, 0.0, 40.0)])] });
    let mixed = loft_sheet_space_with_rails(&[ring(&[0, 1, 2, 3], 0.0), open], &[], RailFit::Scale).unwrap_err();
    assert!(matches!(&mixed, KernelError::Invalid(m) if m.contains("all open or all closed")), "{mixed:?}");
    let rail = vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 30.0)];
    let railed = loft_sheet_space_with_rails(&[ring(&[0, 1, 2, 3], 0.0), ring(&[0, 1, 2, 3], 30.0)], &[rail], RailFit::Scale).unwrap_err();
    assert!(matches!(&railed, KernelError::Failed(m) if m.contains("not supported yet") && m.contains("guide rails")), "{railed:?}");
    let flat = SpaceLoftSection::Space(PointPath {
        pieces: vec![PointPiece::Polyline(vec![Vec3::new(0.0, 0.0, 30.0), Vec3::new(10.0, 0.0, 30.0), Vec3::new(0.0, 0.0, 30.0)])],
    });
    let none = loft_sheet_space_with_rails(&[ring(&[0, 1, 2, 3], 0.0), flat], &[], RailFit::Scale).unwrap_err();
    assert!(matches!(&none, KernelError::Invalid(m) if m.contains("encloses no area")), "{none:?}");
}

/// A sheet loft between closed sections in one plane is the ring between them (#33031), its area
/// the difference of what they enclose: squares 20 and 40 wide, 1600 − 400 = 1200, also from the
/// larger to the smaller and through a third 60 wide (3600 − 400 = 3200); circles of radius 10 and
/// 20, 300π, and of radius 5 and 20 with centres 10 apart, 375π; the square in the circle,
/// 400π − 400. It faces the way its plane does. The solid loft stays refused.
#[test]
fn a_sheet_loft_between_sections_in_one_plane_is_the_ring_between_them() {
    let ring = |loops: &[Loop2]| {
        let sections: Vec<(Plane, Vec<Seg2>)> = loops.iter().map(|l| (at(5.0), l.segs.clone())).collect();
        loft_sheet_with_rails(&sections, &[], RailFit::Scale)
    };
    for (what, loops, want) in [
        ("squares", vec![square(10.0), square(20.0)], 1200.0),
        ("larger first", vec![square(20.0), square(10.0)], 1200.0),
        ("three squares", vec![square(10.0), square(20.0), square(30.0)], 3200.0),
        ("circles", vec![circle(10.0), circle(20.0)], 300.0 * PI),
        ("circles off one centre", vec![Loop2::circle(Vec2::new(10.0, 0.0), 5.0), circle(20.0)], 375.0 * PI),
        ("square in a circle", vec![square(10.0), circle(20.0)], 400.0 * PI - 400.0),
    ] {
        let b = ring(&loops).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert!(b.is_surface(), "{what}");
        let m = measure(&b).unwrap();
        assert!(close(m.area, want, 1e-6), "{what}: area {} vs {want}", m.area);
        assert!((m.bbox.min.z - 5.0).abs() < 1e-6 && (m.bbox.max.z - 5.0).abs() < 1e-6, "{what}: {:?}", m.bbox);
        let up = [15.0, -15.0].map(|x| (Vec3::new(x, 0.0, 5.0), Vec3::X));
        assert!(solidcore_ops::query::Query::new(b.record()).faces_against(Vec3::Y, &up, 1e-6).is_empty(), "{what}: it faces down");
    }
    // The larger square drawn on the plane from behind, and turned in it: the same ring, facing
    // the way the first section's plane does.
    let (up, s) = (at(5.0), std::f64::consts::FRAC_1_SQRT_2);
    let turned: Vec<Seg2> =
        square(20.0).segs.iter().map(|g| g.mapped(|p| Vec2::new(s * (p.x - p.y), s * (p.x + p.y)), ArcMap::turn(PI / 4.0, false))).collect();
    for (what, plane, segs) in [
        ("from behind", Plane { origin: up.origin, x: up.x, y: up.y * -1.0 }, square(20.0).segs),
        ("turned axes", Plane { origin: up.origin, x: (up.x - up.y) * s, y: (up.x + up.y) * s }, turned),
    ] {
        let b = loft_sheet_with_rails(&[(up, square(10.0).segs), (plane, segs)], &[], RailFit::Scale).unwrap_or_else(|e| panic!("{what}: {e}"));
        let m = measure(&b).unwrap();
        assert!(close(m.area, 1200.0, 1e-6), "{what}: area {}", m.area);
        let samples = [15.0, -15.0].map(|x| (Vec3::new(x, 0.0, 5.0), Vec3::X));
        assert!(solidcore_ops::query::Query::new(b.record()).faces_against(Vec3::Y, &samples, 1e-6).is_empty(), "{what}: it faces down");
    }
    let solid = loft(&[(at(5.0), square(10.0)), (at(5.0), square(20.0))]).unwrap_err();
    assert!(solid.to_string().contains("no volume between them"), "{solid}");
}

/// Two nested outlines in one plane with a side each on one line, y = 0: the strip between those
/// two sides has no area and is left out (#32998), and the other three are the whole ring (#33031).
/// The outer quad encloses 1320 by the shoelace sum, the square 100. Both orders.
#[test]
fn a_ring_between_sections_in_one_plane_leaves_out_a_strip_on_one_line() {
    let quad = |c: [(f64, f64); 4]| Loop2::polygon(&c.map(|(x, y)| Vec2::new(x, y)));
    let inner = quad([(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]);
    let outer = quad([(12.0, 0.0), (30.0, 0.0), (-20.0, 40.0), (-20.0, -20.0)]);
    for (what, loops) in [("outwards", [&inner, &outer]), ("inwards", [&outer, &inner])] {
        let sections = loops.map(|l| (at(5.0), l.segs.clone()));
        let b = loft_sheet_with_rails(&sections, &[], RailFit::Scale).unwrap_or_else(|e| panic!("{what}: {e}"));
        let area = measure(&b).unwrap().area;
        assert!(close(area, 1220.0, 1e-6), "{what}: area {area}");
    }
}

/// Closed sections in one plane that are not one inside the next are refused before anything is
/// built, in words that name them (#33031): squares side by side, apart, crossing, and touching
/// along a side; one 20, 40 and then 30 wide, and one 40, 20 and then 30 wide. The two quads whose
/// strips turn over where they cross the first square cover 523.757 and 1280.588, yet the areas
/// the outlines enclose differ by 491.25 and 1250, which is what flat faces with crossed outlines
/// measure: only the outlines show that they cross.
#[test]
fn a_sheet_loft_between_sections_in_one_plane_that_are_not_nested_is_refused() {
    let quad = |c: [(f64, f64); 4]| Loop2::polygon(&c.map(|(x, y)| Vec2::new(x, y)));
    let beside = |h: f64, x: f64| quad([(x - h, -h), (x + h, -h), (x + h, h), (x - h, h)]);
    let meet = "sections 1 and 2 cross, touch or lie beside each other";
    for (what, loops, want) in [
        ("over each other", vec![square(10.0), beside(10.0, 15.0)], meet),
        ("apart", vec![square(10.0), beside(10.0, 50.0)], meet),
        ("crossing", vec![square(10.0), beside(12.0, 15.0)], meet),
        ("touching along a side", vec![square(10.0), beside(20.0, 10.0)], meet),
        ("the same", vec![square(10.0), square(10.0)], meet),
        ("turned over where they cross", vec![square(10.0), quad([(-10.5, -5.0), (10.5, -20.0), (20.0, 20.0), (-12.0, 20.0)])], meet),
        (
            "turned over through a third",
            vec![
                square(10.0),
                quad([(-9.0, -9.0), (17.5, -17.5), (17.5, 17.5), (-17.5, 17.5)]),
                quad([(-8.0, -8.0), (25.0, -25.0), (25.0, 25.0), (-25.0, 25.0)]),
            ],
            meet,
        ),
        ("wider, then narrower", vec![square(10.0), square(20.0), square(15.0)], "sections 1 and 3 both lie inside section 2"),
        ("narrower, then wider", vec![square(20.0), square(10.0), square(15.0)], "section 2 lies inside both section 1 and section 3"),
    ] {
        let sections: Vec<(Plane, Vec<Seg2>)> = loops.iter().map(|l| (at(5.0), l.segs.clone())).collect();
        let e = loft_sheet_with_rails(&sections, &[], RailFit::Scale).unwrap_err().to_string();
        assert!(e.contains("lie in one plane, so each must lie inside the next") && e.contains(want), "{what}: {e}");
    }
}

/// Nested sections whose pairing folds the sheet are refused too: circles of radius 5, 20 and 40
/// with one connector from the first to points a third of a turn on. Joined so, the walls leave the
/// first circle inwards: across it they go 20 cos 120° − 5 = −15, and from the second to the third
/// outwards, 40 − 20. So the sheet turns over in between, which the kernel's look at a loft of one
/// wall finds (#33818). Of more walls it says nothing: squares 10, 40 and 80 wide, one connector from
/// a corner to the opposite corners. Its line, x = y from (−5, −5) to (40, 40), runs across the first
/// square, and the walls on either side of it have outlines that cross themselves. Yet the walls
/// measure 6300 together, the ring's own area: only the crossed outlines show the fold. With the
/// connector level all round, the same circles make the ring, 1575π, and the squares theirs,
/// 6400 − 100.
#[test]
fn a_sheet_loft_between_nested_sections_that_its_connectors_fold_is_refused() {
    use crate::{LoftPoint, LoftShape, loft_sheet_shaped};
    let round = [5.0, 20.0, 40.0].map(circle);
    let four = [5.0, 20.0, 40.0].map(square);
    let on = |piece: usize, fraction: f64| LoftPoint { piece, fraction };
    for (what, loops, turned, area, why) in
        [("circles", round, on(0, 1.0 / 3.0), 1575.0 * PI, "the loft's walls fold"), ("squares", four, on(2, 0.0), 6300.0, "would lie over itself")]
    {
        let sections: Vec<(Plane, Vec<Seg2>)> = loops.iter().map(|l| (at(5.0), l.segs.clone())).collect();
        let joins: Vec<Vec<bool>> = loops.iter().map(|l| vec![false; l.segs.len()]).collect();
        let ring = |to: LoftPoint| {
            let shape = LoftShape { connectors: vec![vec![on(0, 0.0), to, to]], ..LoftShape::default() };
            loft_sheet_shaped(&sections, &joins, &[], RailFit::Scale, true, &shape)
        };
        let m = measure(&ring(on(0, 0.0)).unwrap_or_else(|e| panic!("{what}: {e}"))).unwrap();
        assert!(close(m.area, area, 1e-6), "{what}: area {}", m.area);
        let e = ring(turned).unwrap_err();
        assert!(matches!(&e, KernelError::Invalid(m) if m.contains(why)), "{what}: {e:?}");
    }
}

/// The issue's second case (#33031): quads 20 and 40 wide about one centre, their corners
/// alternately 4 up, so with one mean plane. Each side's strip between them is
/// (±(2u − 1) w, w, 4u) for w from 10 to 20, its area the integral of √(16 + 16 (2u − 1)² + 4w²):
/// four of them are 1214.67714.
#[test]
fn a_sheet_loft_between_bent_loops_about_one_plane_is_the_band_between_them() {
    use crate::{PointPath, PointPiece, SpaceLoftSection, loft_sheet_space_with_rails};
    let quad = |h: f64| {
        let c = [Vec3::new(-h, -h, 0.0), Vec3::new(h, -h, 4.0), Vec3::new(h, h, 0.0), Vec3::new(-h, h, 4.0)];
        PointPath { pieces: (0..4).map(|k| PointPiece::Polyline(vec![c[k], c[(k + 1) % 4]])).collect() }
    };
    // The outer one also drawn the other way round.
    let back = |h: f64| {
        let mut path = quad(h);
        path.pieces.reverse();
        for piece in &mut path.pieces {
            if let PointPiece::Polyline(points) = piece {
                points.reverse();
            }
        }
        path
    };
    for outer in [quad(20.0), back(20.0)] {
        let b = loft_sheet_space_with_rails(&[quad(10.0), outer].map(SpaceLoftSection::Space), &[], RailFit::Scale).unwrap();
        assert_eq!(b.face_count(), 4);
        let m = measure(&b).unwrap();
        assert!(close(m.area, 1_214.677_14, 1e-6), "area {}", m.area);
    }
    // Not one inside the next, seen square to the plane.
    let bent = |sections: &[SpaceLoftSection]| loft_sheet_space_with_rails(sections, &[], RailFit::Scale).unwrap_err().to_string();
    let e = bent(&[quad(10.0), quad(20.0), quad(15.0)].map(SpaceLoftSection::Space));
    assert!(e.contains("sections 1 and 3 both lie inside section 2"), "{e}");
    let e = bent(&[quad(10.0), quad(10.0)].map(SpaceLoftSection::Space));
    assert!(e.contains("sections 1 and 2 cross, touch or lie beside each other"), "{e}");
}

/// A band whose faces cross is refused (CodeRabbit on #40389). A flat C, 60 by 80, open to the left
/// (its arms and its back 20 wide), in its lower arm a quad 10 wide about (−10, −30), corners
/// alternately 8 up and 8 down, and round the C another, 5 wider on every side: one mean plane, each
/// inside the next. The quad's right side goes to the backs of the Cs: the middle of that wall, at
/// z = 0 like the Cs, runs from (−5, −30) by (40, 0) to (45, 0), so it leaves the arm across the outer
/// C's edge y = −15 (x from −25 to 15) near x = 14, and that edge runs through the wall. A check of
/// faces that bound a solid says nothing here, and the band was built. Without the outer C the matcher
/// refuses the pair first: it looks for walls that fold only between two sections, so three are what
/// reach the check of the faces.
#[test]
fn a_sheet_loft_between_bent_loops_whose_band_crosses_itself_is_refused() {
    use crate::{PointPath, PointPiece, SpaceLoftSection, loft_sheet_space_with_rails};
    let path = |c: &[[f64; 3]]| {
        let c: Vec<Vec3> = c.iter().map(|p| Vec3::from(*p)).collect();
        SpaceLoftSection::Space(PointPath { pieces: (0..c.len()).map(|k| PointPiece::Polyline(vec![c[k], c[(k + 1) % c.len()]])).collect() })
    };
    let quad = path(&[[-15.0, -35.0, 8.0], [-5.0, -35.0, -8.0], [-5.0, -25.0, 8.0], [-15.0, -25.0, -8.0]]);
    // The C, `out` wider on every side.
    let c = |out: f64| {
        let (left, notch, right, far) = (-20.0 - out, 20.0 - out, 40.0 + out, 40.0 + out);
        path(&[
            [left, -notch, 0.0],
            [notch, -notch, 0.0],
            [notch, notch, 0.0],
            [left, notch, 0.0],
            [left, far, 0.0],
            [right, far, 0.0],
            [right, -far, 0.0],
            [left, -far, 0.0],
        ])
    };
    let refused = |sections: &[SpaceLoftSection], why: &str| {
        let e = loft_sheet_space_with_rails(sections, &[], RailFit::Scale).unwrap_err();
        assert!(matches!(&e, KernelError::Invalid(m) if m.contains(why)), "{e:?}");
    };
    refused(&[quad.clone(), c(0.0), c(5.0)], "would pass through itself");
    refused(&[quad, c(0.0)], "would fold through themselves between sections 1 and 2");
}

/// Loops flat to 1e-5 are flat, and make the flat ring however narrow it is (CodeRabbit on
/// #40389): squares 0.2 and 0.2006 wide, their corners 9e-6 off the plane, alternately up and down
/// and the outer one's the other way. The ring is 4 (0.1003² − 0.1²) = 2.4036e-4. Between the
/// loops as drawn each strip rises up to 1.8e-5 over 3e-4, which adds about 0.06² / 6 of it, 1.4e-7,
/// more than the 1e-6 of the outer square, 4e-8, that a fold is told by.
#[test]
fn a_sheet_loft_between_nearly_flat_loops_in_one_plane_is_the_flat_ring() {
    use crate::{PointPath, PointPiece, SpaceLoftSection, loft_sheet_space_with_rails};
    let quad = |h: f64, up: f64| {
        let c = [Vec3::new(-h, -h, up), Vec3::new(h, -h, -up), Vec3::new(h, h, up), Vec3::new(-h, h, -up)];
        SpaceLoftSection::Space(PointPath { pieces: (0..4).map(|k| PointPiece::Polyline(vec![c[k], c[(k + 1) % 4]])).collect() })
    };
    let b = loft_sheet_space_with_rails(&[quad(0.1, 9e-6), quad(0.1003, -9e-6)], &[], RailFit::Scale).unwrap();
    let m = measure(&b).unwrap();
    assert!(close(m.area, 4.0 * (0.1003 * 0.1003 - 0.01), 1e-6), "area {}", m.area);
    assert!(m.bbox.min.z.abs() < 1e-9 && m.bbox.max.z.abs() < 1e-9, "{:?}", m.bbox);
}

/// The connectors a loft shows, and the points it pairs, are refused where the loft is (CodeRabbit
/// on #40389): between sections in one plane they are a surface loft's, with free ends and no
/// rails, of one square inside the other. Not of a solid loft, nor along a rail, nor of squares
/// over each other in part.
#[test]
fn a_loft_between_sections_in_one_plane_shows_connectors_only_where_it_is_made() {
    use crate::{LoftPoint, LoftShape, loft_paired_points, loft_shown};
    let sections = |outer: Loop2| vec![(at(5.0), square(10.0).segs), (at(5.0), outer.segs)];
    let beside = Loop2::polygon(&[Vec2::new(5.0, -10.0), Vec2::new(25.0, -10.0), Vec2::new(25.0, 10.0), Vec2::new(5.0, 10.0)]);
    let rail = [vec![Vec3::new(10.0, 0.0, 5.0), Vec3::new(20.0, 0.0, 5.0)]];
    let (joins, shape) = (vec![vec![false; 4]; 2], LoftShape::default());
    let corner = LoftPoint { piece: 0, fraction: 0.0 };
    let level = "no volume between them";
    for (what, outer, rails, ring, want) in [
        ("nested", square(20.0), &[][..], true, None),
        ("a solid loft", square(20.0), &[][..], false, Some(level)),
        ("along a rail", square(20.0), &rail[..], true, Some(level)),
        ("over each other", beside, &[][..], true, Some("sections 1 and 2 cross, touch or lie beside each other")),
    ] {
        let sections = sections(outer);
        let shown = loft_shown(&sections, &joins, rails, &shape, ring).map(|s| s.len());
        let paired = loft_paired_points(&sections, &joins, rails, &shape, ring, 0, corner).map(|p| p.map_or(0, |p| p.len()));
        match want {
            // a connector at each corner, and a point on each section
            None => assert_eq!((shown.unwrap(), paired.unwrap()), (4, 2), "{what}"),
            Some(why) => {
                for e in [shown.unwrap_err(), paired.unwrap_err()] {
                    assert!(e.to_string().contains(why), "{what}: {e}");
                }
            }
        }
    }
}

/// A curve known only as points (a linked curve of a mesh body) is one drawn curve of a closed
/// section: where its points run straight on, the loft's wall does too (from the review of
/// #33026). The quad of the test above, its corners alternately 4 up, with two points more on
/// each side, drawn as a polyline a side or as one round it, to the same quad 30 higher with
/// none: a wall a side, four strips of 20 by 30 (2400), not one for each stretch between points.
/// The points are a fifth and seven tenths of the way along. This pins the walls only: it passes
/// too where a polyline's stretches are not joined as one drawn curve. The engine's
/// `a_closed_loft_through_curves_known_only_as_points_saved_by_0_69_0_comes_out_the_same` is the
/// test that fails there.
#[test]
fn loft_sheet_space_runs_a_closed_sections_points_on_as_the_curve_they_are() {
    use crate::{PointPath, PointPiece, SpaceLoftSection, loft_sheet_space_with_rails_joined};

    let quad = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(20.0, 0.0, 4.0), Vec3::new(20.0, 20.0, 0.0), Vec3::new(0.0, 20.0, 4.0)];
    // Each side's points, these fractions of the way along it, at height z.
    let sides = |at: &[f64], z: f64| -> Vec<Vec<Vec3>> {
        (0..4).map(|k| at.iter().map(|t| quad[k].lerp(quad[(k + 1) % 4], *t) + Vec3::new(0.0, 0.0, z)).collect()).collect()
    };
    let a_side_each = |at: &[f64], z| SpaceLoftSection::Space(PointPath { pieces: sides(at, z).into_iter().map(PointPiece::Polyline).collect() });
    let uneven = [0.0, 0.2, 0.7, 1.0];
    let mut round: Vec<Vec3> = sides(&uneven, 0.0).iter().flat_map(|s| s[..3].to_vec()).collect();
    round.push(round[0]);
    let one = SpaceLoftSection::Space(PointPath { pieces: vec![PointPiece::Polyline(round)] });
    for (what, first) in [("a polyline a side", a_side_each(&uneven, 0.0)), ("one polyline round", one)] {
        let b = loft_sheet_space_with_rails_joined(
            &[first, a_side_each(&[0.0, 1.0], 30.0)],
            &[Vec::new(), Vec::new()],
            &[],
            RailFit::Scale,
            false,
            false,
        )
        .unwrap();
        assert_eq!(b.face_count(), 4, "{what}: a wall a side");
        let m = measure(&b).unwrap();
        assert!(close(m.area, 2400.0, 1e-9), "{what}: area {}", m.area);
        for c in quad {
            assert!(off(&b, c + Vec3::new(0.0, 0.0, 12.5)) < 1e-9, "{what}: corner {c:?}");
        }
    }
}

/// A loop with a rational curve of degree 3 or more is refused by its kind, before its area or
/// how far it lies off its plane is asked (neither has a bound for it; from the review of
/// #33026): a 20 × 20 square with a hole of one cubic, weights 1, 2, 2, 1, closing on itself.
#[test]
fn flat_space_region_refuses_a_rational_cubic_by_its_kind() {
    use cad_geom::bezier::{HPoint, SpaceBezier};

    use crate::{PathSeg, PointPath, PointPiece, flat_space_region};

    let c = [Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, -10.0, 0.0), Vec3::new(10.0, 10.0, 0.0), Vec3::new(-10.0, 10.0, 0.0)];
    let square = PointPath { pieces: (0..4).map(|k| PointPiece::Polyline(vec![c[k], c[(k + 1) % 4]])).collect() };
    let (o, x, y) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(5.0, 0.0, 0.0), Vec3::new(0.0, 5.0, 0.0));
    let cubic = SpaceBezier::new(&[HPoint::weighted(o, 1.0), HPoint::weighted(x, 2.0), HPoint::weighted(y, 2.0), HPoint::weighted(o, 1.0)]).unwrap();
    let hole = PointPath { pieces: vec![PointPiece::Spans(vec![PathSeg::Bezier(cubic)])] };
    let err = flat_space_region(&square, &[hole]).unwrap_err().to_string();
    assert!(err.contains("not supported yet: a rational curve of degree 3 or more"), "{err}");
}

/// A flat 3D sketch loop with a loop inside it is a solid loft's section in its own plane
/// (#32026): the square of four lines round a circle of radius 5, at z = 0 and again at z = 30
/// drawn the other way round from another corner, lofts into the square prism with a round
/// hole, 30·(400 − 25π); a loop off its plane by more than 1e-5 mm is refused, one within it
/// is not.
#[test]
fn flat_space_region_is_a_loft_section_in_its_own_plane() {
    use crate::{LoftShape, PathSeg, PointPath, PointPiece, flat_space_region, loft_regions_shaped};

    let corners = [Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, -10.0, 0.0), Vec3::new(10.0, 10.0, 0.0), Vec3::new(-10.0, 10.0, 0.0)];
    // Four lines, as four drawn 3D lines; `lift` raises the second corner off the plane.
    let square = |order: [usize; 4], z: f64, lift: f64| {
        let p = |k: usize| corners[order[k % 4]] + Vec3::new(0.0, 0.0, z + if order[k % 4] == 1 { lift } else { 0.0 });
        PointPath { pieces: (0..4).map(|k| PointPiece::Polyline(vec![p(k), p(k + 1)])).collect() }
    };
    let circle = |z: f64| PointPath {
        pieces: vec![PointPiece::Spans(vec![PathSeg::Arc {
            a: Vec3::new(5.0, 0.0, z),
            center: Vec3::new(0.0, 0.0, z),
            axis: Vec3::new(0.0, 0.0, 1.0),
            angle: 2.0 * PI,
        }])],
    };
    let mut sections = Vec::new();
    let mut joins = Vec::new();
    for (z, order) in [(0.0, [0, 1, 2, 3]), (30.0, [2, 1, 0, 3])] {
        let (plane, region, these, pieces) = flat_space_region(&square(order, z, 0.0), &[circle(z)]).unwrap();
        let normal = plane.x.cross(plane.y);
        assert!((normal.z.abs() - 1.0).abs() < 1e-12 && (plane.origin.z - z).abs() < 1e-12, "z = {z}: {plane:?}");
        assert!(close(region.outer.signed_area(), 400.0, 1e-12), "z = {z}: outline {}", region.outer.signed_area());
        let [hole] = &region.holes[..] else { panic!("z = {z}: one hole, not {}", region.holes.len()) };
        assert!(close(hole.signed_area(), -25.0 * PI, 1e-9), "z = {z}: hole {}", hole.signed_area());
        assert_eq!(pieces.len(), 2, "z = {z}");
        assert_eq!(pieces[0].len(), 4, "z = {z}: a line each");
        let mut drawn = pieces[0].clone();
        drawn.sort_unstable();
        assert_eq!(drawn, [0, 1, 2, 3], "z = {z}: each line once");
        assert!(pieces[1].iter().all(|k| *k == 0), "z = {z}: the circle's pieces are the circle");
        for (lp, of) in std::iter::once(&region.outer).chain(&region.holes).zip(&pieces) {
            assert_eq!(lp.segs.len(), of.len());
        }
        // Four lines and a whole circle: nothing runs on from the segment before it.
        assert_eq!(these, [false; 5], "z = {z}");
        joins.extend(these);
        sections.push((plane, region));
    }
    let b = loft_regions_shaped(&sections, &joins, &LoftShape::default()).unwrap();
    let m = measure(&b).unwrap();
    let want = 30.0 * (400.0 - 25.0 * PI);
    assert!(close(m.volume, want, 1e-6), "volume {} vs {want}", m.volume);
    assert!((m.bbox.min.x + 10.0).abs() < 1e-9 && (m.bbox.max.y - 10.0).abs() < 1e-9 && (m.bbox.max.z - 30.0).abs() < 1e-9, "{:?}", m.bbox);
    for c in corners {
        assert!(off(&b, c + Vec3::new(0.0, 0.0, 17.0)) < 1e-9, "corner {c:?}");
    }
    assert!(off(&b, Vec3::new(0.0, 5.0, 12.0)) < 1e-9, "the hole's wall");

    // Off its plane: refused past 1e-5 mm, taken within it.
    let bent = flat_space_region(&square([0, 1, 2, 3], 0.0, 0.01), &[]).unwrap_err();
    assert!(matches!(&bent, KernelError::Invalid(m) if m.contains("not flat")), "{bent:?}");
    assert!(flat_space_region(&square([0, 1, 2, 3], 0.0, 1e-7), &[]).is_ok());
    let open = PointPath { pieces: vec![PointPiece::Polyline(corners.to_vec())] };
    let gap = flat_space_region(&open, &[]).unwrap_err();
    assert!(matches!(&gap, KernelError::Invalid(m) if m.contains("not closed")), "{gap:?}");

    // One polyline round the square keeps its corners; two half circles, each one drawn curve
    // of two quarter turns, run on within each half and not across.
    let ring = PointPath { pieces: vec![PointPiece::Polyline(corners.iter().chain(&corners[..1]).copied().collect())] };
    let (_, _, these, pieces) = flat_space_region(&ring, &[]).unwrap();
    assert_eq!((these, pieces), (vec![false; 4], vec![vec![0; 4]]));
    let quarter = |a: Vec3| PathSeg::Arc { a, center: Vec3::ZERO, axis: Vec3::new(0.0, 0.0, 1.0), angle: PI / 2.0 };
    let halves = PointPath {
        pieces: vec![
            PointPiece::Spans(vec![quarter(Vec3::new(5.0, 0.0, 0.0)), quarter(Vec3::new(0.0, 5.0, 0.0))]),
            PointPiece::Spans(vec![quarter(Vec3::new(-5.0, 0.0, 0.0)), quarter(Vec3::new(0.0, -5.0, 0.0))]),
        ],
    };
    let (_, region, these, pieces) = flat_space_region(&halves, &[]).unwrap();
    assert!(close(region.outer.signed_area(), 25.0 * PI, 1e-9), "{}", region.outer.signed_area());
    assert_eq!((these, pieces), (vec![false, true, false, true], vec![vec![0, 0, 1, 1]]));
    // Lines whose ends are 1e-5 apart meet; 1e-4 apart they do not.
    let nudged = |by: f64| PointPath {
        pieces: (0..4)
            .map(|k| {
                let (a, b) = (corners[k], corners[(k + 1) % 4]);
                PointPiece::Spans(vec![PathSeg::Line { a: a + Vec3::new(if k == 1 { by } else { 0.0 }, 0.0, 0.0), b }])
            })
            .collect(),
    };
    let (_, met, _, _) = flat_space_region(&nudged(1e-5), &[]).unwrap();
    assert!(close(met.outer.signed_area(), 400.0, 1e-6), "{}", met.outer.signed_area());
    let apart = flat_space_region(&nudged(1e-4), &[]).unwrap_err();
    assert!(matches!(&apart, KernelError::Invalid(m) if m.contains("gap")), "{apart:?}");
}

/// What closing a flat 3D sketch loop's joints could hide is refused (CodeRabbit on #33026): a
/// gap before a curve read as points, closed by the points reader on its own, is a gap as one
/// between curves read exactly is (1e-4 refused, 1e-5 taken); a short line whose start a joint
/// moves onto its end has no length left (one left 1e-3 long is taken); a hole of two lines
/// there and back encloses no area, nor does a thin triangle that closing its joints flattens (one
/// 1 tall is taken). A hole drawn as a circle turning by −2π is the circle.
#[test]
fn flat_space_region_refuses_what_closing_its_joints_would_hide() {
    use crate::{PathSeg, PointPath, PointPiece, flat_space_region};

    let corners = [Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, -10.0, 0.0), Vec3::new(10.0, 10.0, 0.0), Vec3::new(-10.0, 10.0, 0.0)];
    let polylines = |by: f64| PointPath {
        pieces: (0..4)
            .map(|k| {
                let (a, b) = (corners[k], corners[(k + 1) % 4]);
                PointPiece::Polyline(vec![a + Vec3::new(if k == 1 { by } else { 0.0 }, 0.0, 0.0), b])
            })
            .collect(),
    };
    let apart = flat_space_region(&polylines(1e-4), &[]).unwrap_err();
    assert!(matches!(&apart, KernelError::Invalid(m) if m.contains("gap")), "{apart:?}");
    let (_, met, _, _) = flat_space_region(&polylines(1e-5), &[]).unwrap();
    assert!(close(met.outer.signed_area(), 400.0, 1e-6), "{}", met.outer.signed_area());

    let lines = |pts: &[Vec3]| PointPath { pieces: pts.windows(2).map(|w| PointPiece::Spans(vec![PathSeg::Line { a: w[0], b: w[1] }])).collect() };
    // The first side ends `left` short of the corner; a short line from `gap` past that end runs on to it.
    let short = |left: f64, gap: f64| {
        let end = corners[1] - Vec3::new(left, 0.0, 0.0);
        let mut path = lines(&[corners[0], end]);
        path.pieces.push(PointPiece::Spans(vec![PathSeg::Line { a: end + Vec3::new(gap, 0.0, 0.0), b: corners[1] }]));
        path.pieces.extend(lines(&[corners[1], corners[2], corners[3], corners[0]]).pieces);
        path
    };
    let none = flat_space_region(&short(0.0, 1e-5), &[]).unwrap_err();
    assert!(matches!(&none, KernelError::Invalid(m) if m.contains("curve 2 ") && m.contains("shorter than 1e-6 mm")), "{none:?}");
    let (_, kept, _, _) = flat_space_region(&short(1e-3, 1e-5), &[]).unwrap();
    assert!(close(kept.outer.signed_area(), 400.0, 1e-6), "{}", kept.outer.signed_area());

    let square = lines(&[corners[0], corners[1], corners[2], corners[3], corners[0]]);
    let flat = lines(&[Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 0.0)]);
    let hole = flat_space_region(&square, &[flat]).unwrap_err();
    assert!(matches!(&hole, KernelError::Invalid(m) if m.contains("hole") && m.contains("encloses no area")), "{hole:?}");

    // A triangle hole 2 long and `high` tall whose sides miss each other by 1e-5 at its top: the
    // start of the second side moves onto the end of the first, at height `high`. With `high` 0
    // that leaves three lines along one line, no area; with 1 a triangle of ½ · 2 · 1.
    let thin = |high: f64| PointPath {
        pieces: [
            (Vec3::ZERO, Vec3::new(1.0, high, 0.0)),
            (Vec3::new(1.0, high + 1e-5, 0.0), Vec3::new(2.0, 0.0, 0.0)),
            (Vec3::new(2.0, 0.0, 0.0), Vec3::ZERO),
        ]
        .map(|(a, b)| PointPiece::Spans(vec![PathSeg::Line { a, b }]))
        .to_vec(),
    };
    let flattened = flat_space_region(&square, &[thin(0.0)]).unwrap_err();
    assert!(matches!(&flattened, KernelError::Invalid(m) if m.contains("hole") && m.contains("once its joints are closed")), "{flattened:?}");
    let alone = flat_space_region(&thin(0.0), &[]).unwrap_err();
    assert!(matches!(&alone, KernelError::Invalid(m) if !m.contains("hole") && m.contains("once its joints are closed")), "{alone:?}");
    let (_, region, _, _) = flat_space_region(&square, &[thin(1.0)]).unwrap();
    let [triangle] = &region.holes[..] else { panic!("one hole, not {}", region.holes.len()) };
    assert!(close(triangle.signed_area(), -1.0, 1e-9), "{}", triangle.signed_area());

    let back = PointPath {
        pieces: vec![PointPiece::Spans(vec![PathSeg::Arc {
            a: Vec3::new(5.0, 0.0, 0.0),
            center: Vec3::ZERO,
            axis: Vec3::new(0.0, 0.0, 1.0),
            angle: -2.0 * PI,
        }])],
    };
    let (_, region, _, _) = flat_space_region(&square, &[back]).unwrap();
    let [circle] = &region.holes[..] else { panic!("one hole, not {}", region.holes.len()) };
    assert!(close(circle.signed_area(), -25.0 * PI, 1e-9), "{}", circle.signed_area());
}

/// A half body's inner side is x+y+z=0: both in-plane basis vectors have
/// component sum zero, so every point on the side has zero signed distance.
#[test]
fn a_rail_loft_keeps_a_tilted_half_body_symmetry_plane() {
    let x = Vec3::new(1.0, 1.0, 1.0) / cad_geom::det::sqrt(3.0);
    let y = Vec3::new(1.0, -1.0, 0.0) / cad_geom::det::sqrt(2.0);
    let z = Vec3::new(1.0, 1.0, -2.0) / cad_geom::det::sqrt(6.0);
    let data = [(0.0, 10.0, 8.0), (20.0, 14.0, 12.0), (50.0, 6.0, 5.0)];
    let sections: Vec<_> = data
        .iter()
        .map(|&(h, w, top)| {
            (Plane { origin: z * h, x, y }, Loop2::polygon(&[Vec2::new(0.0, -4.0), Vec2::new(w, -4.0), Vec2::new(w, top), Vec2::new(0.0, top)]))
        })
        .collect();
    let guide: Vec<_> = data.iter().map(|&(h, _, top)| z * h + y * top).collect();
    let b = loft_with_rails(&sections, &[guide], RailFit::Scale).unwrap();
    // Points strictly inside the inner side, away from the rail and all caps.
    // Their hand-derived distance to x+y+z=0 is identically zero.
    for h in 1..50 {
        let p = z * f64::from(h) + y * 2.0;
        assert!(off(&b, p) < 1e-6, "side left the symmetry plane at {p:?}");
    }
}
