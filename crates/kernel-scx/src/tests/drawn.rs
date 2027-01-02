//! A sketch's region as a profile to sweep.

use scx_num::frame::Sense;
use scx_planar::Segment;
use solidcraft_kernel_api::{Loop2, Region2, Seg2, Vec2};

use super::*;
use crate::drawn::{Profile, numbered, one_wall, segment};

fn p(x: f64, y: f64) -> Vec2 {
    Vec2::new(x, y)
}

fn outline(points: &[Vec2], holes: Vec<Loop2>) -> Region2 {
    Region2 { outer: Loop2::polygon(points), holes }
}

/// Every segment is known by the number it was drawn with, holes after the outline, and a wall by those
/// of all it was swept from.
#[test]
fn a_profile_keeps_the_numbers_it_was_drawn_with() {
    let round = Loop2 { segs: vec![Seg2::Arc { center: p(5.0, 5.0), radius: 2.0, start: 0.0, sweep: -std::f64::consts::TAU }] };
    let region = outline(&[p(0.0, 0.0), p(4.0, 0.0), p(10.0, 0.0), p(10.0, 10.0), p(0.0, 10.0)], vec![round]);
    let merged = numbered(&region).unwrap().oriented().map_loops(|l| l.merged_lines(cad_geom::numbered::continues_straight));
    let profile = Profile::read("sweep", &merged).unwrap();
    let outer: Vec<Vec<usize>> = (0..4).map(|i| profile.built_from(0, i).unwrap().to_vec()).collect();
    let bottom = outer.iter().position(|from| from.len() == 2).unwrap();
    assert_eq!(outer[bottom], [0, 1]);
    let rest: Vec<usize> = (1..4).flat_map(|i| outer[(bottom + i) % 4].clone()).collect();
    assert_eq!(rest, [2, 3, 4]);
    assert_eq!(profile.built_from(1, 0).unwrap(), [5]);

    // Any five faces stand in for the walls here.
    let body = made(BOX);
    let faces: Vec<_> = ours(&*body).brep().faces().map(|f| f.id()).collect();
    let mut roles = Vec::new();
    profile.name_walls(&[faces[..4].to_vec(), vec![faces[4]]], &mut roles).unwrap();
    let of = |face| roles.iter().filter(|(f, _)| *f == face).map(|(_, from)| *from).collect::<Vec<_>>();
    assert_eq!(of(faces[bottom]), [FaceOrigin::Profile { segment: 0 }, FaceOrigin::Profile { segment: 1 }]);
    assert_eq!(of(faces[4]), [FaceOrigin::Profile { segment: 5 }]);
}

/// The pieces of one free-form curve go on one wall, and only those.
#[test]
fn the_pieces_of_a_curve_go_on_one_wall() {
    let curve = [
        Seg2::Cubic { p0: p(10.0, 0.0), p1: p(12.0, 2.0), p2: p(12.0, 4.0), p3: p(10.0, 5.0) },
        Seg2::Cubic { p0: p(10.0, 5.0), p1: p(8.0, 6.0), p2: p(8.0, 8.0), p3: p(10.0, 10.0) },
    ];
    let segs = vec![
        Seg2::Line { a: p(0.0, 0.0), b: p(10.0, 0.0) },
        curve[0],
        curve[1],
        Seg2::Line { a: p(10.0, 10.0), b: p(0.0, 10.0) },
        Seg2::Line { a: p(0.0, 10.0), b: p(0.0, 0.0) },
    ];
    let region = Region2 { outer: Loop2 { segs }, holes: Vec::new() };
    let read = numbered(&region).unwrap().oriented();
    let profile = Profile::read("sweep", &read).unwrap();
    for one in [true, false] {
        let joined = vec![one_wall(&read.outer.lp.segs, &|_, _| one)];
        let joins = profile.joins(&joined);
        let on_the_one_before: Vec<&[usize]> =
            joins[0].iter().enumerate().filter(|(_, join)| **join).map(|(i, _)| profile.built_from(0, i).unwrap()).collect();
        assert_eq!(on_the_one_before, if one { vec![&[2_usize][..]] } else { Vec::new() });
    }
}

/// A closed curve in two pieces is one wall where it closes smoothly or at a corner, and two where it
/// comes back on itself in a sharp trailing edge.
#[test]
fn a_sharp_trailing_edge_parts_a_closed_curve() {
    // From the nose at the origin over the top to the tail at (10, 0), and back below it: at the tail the two
    // sides are `h` up and down over a length of 4.
    let foil = |h: f64| {
        [
            Seg2::Cubic { p0: p(10.0, 0.0), p1: p(6.0, h), p2: p(0.0, 2.0), p3: p(0.0, 0.0) },
            Seg2::Cubic { p0: p(0.0, 0.0), p1: p(0.0, -2.0), p2: p(6.0, -h), p3: p(10.0, 0.0) },
        ]
    };
    // 2 atan(0.3 / 4) = 8.6 degrees between the sides at the tail, and 2 atan(0.4 / 4) = 11.4.
    assert_eq!(one_wall(&foil(0.3), &|_, _| true), [false, false]);
    assert_eq!(one_wall(&foil(0.4), &|_, _| true), [true, true]);
}

/// An arc goes round the way it was drawn, from its own start, a whole circle too.
#[test]
fn an_arc_goes_round_as_drawn() {
    use std::f64::consts::{FRAC_PI_2, TAU};
    let near = |got: scx_num::vector2d::Point2, x: f64, y: f64| (got.x - x).abs() < 1e-12 && (got.y - y).abs() < 1e-12;
    let arc = |radius, sweep| segment(&Seg2::Arc { center: p(1.0, 2.0), radius, start: FRAC_PI_2, sweep });
    for (sweep, way, x) in [(FRAC_PI_2, Sense::Forward, -4.0), (-FRAC_PI_2, Sense::Reversed, 6.0)] {
        let Segment::Arc { centre, start, end, sense, .. } = arc(5.0, sweep).unwrap() else { panic!("no arc") };
        assert!(near(centre, 1.0, 2.0) && near(start, 1.0, 7.0) && near(end, x, 2.0), "{start:?} {end:?}");
        assert_eq!(sense, way);
    }
    for (sweep, way) in [(TAU, Sense::Forward), (-TAU, Sense::Reversed)] {
        let circle = arc(5.0, sweep).unwrap();
        assert!(near(circle.start(), 1.0, 7.0) && near(circle.end(), 1.0, 7.0), "{circle:?}");
        assert!(matches!(circle, Segment::Circle { sense, .. } if sense == way), "{circle:?}");
    }
    for (radius, sweep) in [(-1.0, 1.0), (0.0, 1.0), (f64::NAN, 1.0), (5.0, 7.0)] {
        assert!(matches!(arc(radius, sweep), Err(BackendError::Invalid(_))), "{radius} {sweep}");
    }
}
