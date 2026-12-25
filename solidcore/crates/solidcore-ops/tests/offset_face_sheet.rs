//! Faces of an open surface body moved along their normals (solidcraft#38616): the faces beside
//! them follow, a round between them keeps its radius, and the free edges go along. Every expected
//! number is worked out by hand in the test's own words.
#![allow(
    clippy::disallowed_methods, // closed-form oracles, not ops geometry
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic
)] // test helpers

mod common;

use common::*;

use std::f64::consts::PI;

use solidcore_ops::offset::offset_faces_with;
use solidcore_ops::stitch::sew;
use solidcore_ops::sweep::{extrude, planar_faces, Curve, DraftCorner};
use solidcore_ops::{blend, Blend, Body, CheckLevel, Contract, Corners, Error, Order};

/// How far the strips run along Y.
const RUN: f64 = 50.0;

fn line(from: [f64; 2], to: [f64; 2]) -> Curve {
    Curve::Line {
        start: [from[0], 0.0, from[1]],
        end: [to[0], 0.0, to[1]],
    }
}

/// `profile` (in the XZ plane) run [`RUN`] along Y: an open sheet, a face for each curve.
fn strips(profile: &[Curve]) -> Body {
    extrude(
        profile,
        [0.0, 1.0, 0.0],
        RUN,
        0.0,
        DraftCorner::default(),
        false,
    )
    .unwrap()
}

/// The strips through the corners `at`.
fn bent(at: &[[f64; 2]]) -> Body {
    strips(
        &at.windows(2)
            .map(|w| line(w[0], w[1]))
            .collect::<Vec<Curve>>(),
    )
}

/// A foot 30 wide at z = 3, an upright 27 high at x = 30 and a top 30 wide at z = 30: 87 of
/// profile, 4350 mm². Three strips in a row have 3 x 3 + 1 edges and 2 x 3 + 2 corners.
fn step() -> Body {
    bent(&[[0.0, 3.0], [30.0, 3.0], [30.0, 30.0], [60.0, 30.0]])
}

/// The flat sheet inside the closed polygon `corners`.
fn flat(corners: &[[f64; 3]]) -> Body {
    let next = corners.iter().cycle().skip(1);
    let sides: Vec<Curve> = corners
        .iter()
        .zip(next)
        .map(|(&start, &end)| Curve::Line { start, end })
        .collect();
    planar_faces(&sides).unwrap()
}

fn order(b: &Body) -> Order {
    b.to_record().unwrap().1
}

/// The face of `b` that `p` lies on.
fn face_at(b: &Body, order: &Order, p: [f64; 3]) -> usize {
    (0..order.faces.len())
        .find(|&f| b.point_on_face(order, f, p, 1e-6).unwrap().is_some())
        .unwrap_or_else(|| panic!("no face at {p:?}"))
}

/// The face of `b` at `at` moved by `by`, a step along its normal either way.
fn moved(b: &Body, at: [f64; 3], by: [f64; 3]) -> Result<(), Error> {
    let order = order(b);
    let face = face_at(b, &order, at);
    let normal = b.face_normals_at_points(&order, &[(face, at)]).unwrap()[0]
        .unwrap()
        .value;
    let along: f64 = normal.iter().zip(by).map(|(n, x)| n * x).sum();
    let size = by.iter().map(|x| x * x).sum::<f64>().sqrt();
    assert!(
        (along.abs() - size).abs() < 1e-9,
        "{by:?} is not along {normal:?}"
    );
    offset_faces_with(b, &order, &[face], along, Contract::Closed).map(|_| ())
}

/// `b` is valid, with `counts` faces, edges and vertices, `area` mm² and the box `lo` to `hi`.
fn is(b: &Body, counts: [usize; 3], area: f64, lo: [f64; 3], hi: [f64; 3]) {
    assert!(b.check(CheckLevel::All).unwrap().is_valid());
    assert_eq!(b.counts().unwrap(), counts);
    let got = b.area(1e-9).unwrap();
    assert!(rel(got, area) < 1e-8, "area {got}, not {area}");
    let (min, max) = b.bounds().unwrap();
    for (got, want) in min.iter().chain(&max).zip(lo.iter().chain(&hi)) {
        assert!((got - want).abs() < 1e-6, "{min:?} to {max:?}");
    }
}

/// The foot 3 down onto z = 0: the upright runs on to it, 27 to 30 high, so the profile is
/// 30 + 30 + 30 and the area 90 x 50 = 4500 mm². The same faces, joined by the same edges.
#[test]
fn a_foot_moved_away_carries_the_upright_on() {
    all_fixes();
    let b = step();
    is(&b, [3, 10, 8], 4350.0, [0.0, 0.0, 3.0], [60.0, RUN, 30.0]);
    moved(&b, [15.0, 25.0, 3.0], [0.0, 0.0, -3.0]).unwrap();
    is(&b, [3, 10, 8], 4500.0, [0.0; 3], [60.0, RUN, 30.0]);
}

/// The foot 7 up: the upright is cut back to 20, the profile 80, the area 4000 mm².
#[test]
fn a_foot_moved_in_cuts_the_upright_back() {
    all_fixes();
    let b = step();
    moved(&b, [15.0, 25.0, 3.0], [0.0, 0.0, 7.0]).unwrap();
    is(&b, [3, 10, 8], 4000.0, [0.0, 0.0, 10.0], [60.0, RUN, 30.0]);
}

/// Moved by 1 and then by 2 the foot is where one move of 3 takes it: its normal still points the
/// same way after a move, and after one with a round to put back.
#[test]
fn two_moves_are_one() {
    all_fixes();
    for radius in [None, Some(2.0)] {
        let b = step();
        let mut area = 4500.0;
        let mut counts = [3, 10, 8];
        if let Some(r) = radius {
            blend(
                &b,
                Blend::Round,
                &[edge_at(&b, [30.0, 25.0, 3.0])],
                &[r],
                &[],
                Corners::Filled,
            )
            .unwrap();
            area -= RUN * r * r * (2.0 - PI / 2.0);
            counts = [4, 13, 10];
        }
        let mut z = 3.0;
        for step in [1.0, 2.0] {
            let order = order(&b);
            let face = face_at(&b, &order, [15.0, 25.0, z]);
            let up = b
                .face_normals_at_points(&order, &[(face, [15.0, 25.0, z])])
                .unwrap()[0]
                .unwrap()
                .value[2];
            offset_faces_with(&b, &order, &[face], -step * up, Contract::Closed).unwrap();
            z -= step;
        }
        is(&b, counts, area, [0.0; 3], [60.0, RUN, 30.0]);
    }
}

/// A round of radius 2 between the foot and the upright takes 2 off each and puts a quarter turn,
/// pi, in: 4 - pi less profile. The foot 3 down, it is the same round on the longer upright:
/// 4500 - 50 (4 - pi) = 4457.0796 mm². It is still a cylinder of that radius: every point of it is 2
/// from the axis (28, 2) it now turns about, its middle among them.
#[test]
fn a_round_beside_the_moved_face_keeps_its_radius() {
    all_fixes();
    let b = step();
    blend(
        &b,
        Blend::Round,
        &[edge_at(&b, [30.0, 25.0, 3.0])],
        &[2.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
    let less = RUN * (4.0 - PI);
    is(
        &b,
        [4, 13, 10],
        4350.0 - less,
        [0.0, 0.0, 3.0],
        [60.0, RUN, 30.0],
    );
    moved(&b, [15.0, 25.0, 3.0], [0.0, 0.0, -3.0]).unwrap();
    is(&b, [4, 13, 10], 4500.0 - less, [0.0; 3], [60.0, RUN, 30.0]);
    let half = 2.0 * 0.5_f64.sqrt();
    let middle = [28.0 + half, 25.0, 2.0 - half];
    let order = order(&b);
    let round = face_at(&b, &order, middle);
    assert!(b.face_plane_normal(&order, round).unwrap().is_none());
    assert!(rel(b.face_area(&order, round, 1e-9).unwrap(), RUN * PI) < 1e-8);
}

/// The upright 5 along x, between two rounds of radius 2: the foot 5 longer, the top 5 shorter, the
/// upright as high, so the area stays 4350 - 2 x 50 (4 - pi).
#[test]
fn a_face_between_two_rounds_moves_with_both() {
    all_fixes();
    let b = step();
    let edges = [
        edge_at(&b, [30.0, 25.0, 3.0]),
        edge_at(&b, [30.0, 25.0, 30.0]),
    ];
    blend(&b, Blend::Round, &edges, &[2.0], &[], Corners::Filled).unwrap();
    let area = 4350.0 - 2.0 * RUN * (4.0 - PI);
    is(&b, [5, 16, 12], area, [0.0, 0.0, 3.0], [60.0, RUN, 30.0]);
    moved(&b, [30.0, 25.0, 15.0], [5.0, 0.0, 0.0]).unwrap();
    is(&b, [5, 16, 12], area, [0.0, 0.0, 3.0], [60.0, RUN, 30.0]);
    let order = order(&b);
    face_at(&b, &order, [35.0, 25.0, 15.0]);
}

/// Half a tube of radius 10 between two flanges 20 wide, moved out by 2: radius 12, half a turn of
/// it 12 pi, and flanges of 18, so 50 (12 pi + 36) mm².
#[test]
fn half_a_tube_grows_over_its_flanges() {
    all_fixes();
    let arc = Curve::Arc {
        center: [0.0; 3],
        axis: [0.0, -1.0, 0.0],
        reference: [1.0, 0.0, 0.0],
        radius: 10.0,
        start: 0.0,
        end: PI,
    };
    let b = strips(&[
        line([30.0, 0.0], [10.0, 0.0]),
        arc,
        line([-10.0, 0.0], [-30.0, 0.0]),
    ]);
    let counts = b.counts().unwrap();
    moved(&b, [0.0, 25.0, 10.0], [0.0, 0.0, 2.0]).unwrap();
    let area = RUN * (12.0 * PI + 36.0);
    is(&b, counts, area, [-30.0, 0.0, 0.0], [30.0, RUN, 12.0]);
}

/// A sheet of one face has nothing beside it: it goes as it is, 30 x 50.
#[test]
fn a_face_alone_moves_as_it_is() {
    all_fixes();
    let b = bent(&[[0.0, 3.0], [30.0, 3.0]]);
    moved(&b, [15.0, 25.0, 3.0], [0.0, 0.0, 4.0]).unwrap();
    is(&b, [1, 4, 4], 1500.0, [0.0, 0.0, 7.0], [30.0, RUN, 7.0]);
}

/// A tray 40 x 30 x 20 without a lid, its floor 3 down: the four walls grow to 23 high, so
/// 40 x 30 + 140 x 23 = 4420 mm². The edges between the walls, which end on the rim at the top
/// and at the floor below, stay sewn.
#[test]
fn a_tray_floor_carries_its_four_walls() {
    all_fixes();
    let corners = [
        [0.0, 0.0, 0.0],
        [40.0, 0.0, 0.0],
        [40.0, 30.0, 0.0],
        [0.0, 30.0, 0.0],
    ];
    let next = corners.iter().cycle().skip(1);
    let sides: Vec<Curve> = corners
        .iter()
        .zip(next)
        .map(|(&start, &end)| Curve::Line { start, end })
        .collect();
    let walls = extrude(
        &sides,
        [0.0, 0.0, 1.0],
        20.0,
        0.0,
        DraftCorner::default(),
        false,
    )
    .unwrap();
    let b = sew(&[&walls, &flat(&corners)], 1e-6).unwrap().body;
    is(
        &b,
        [5, 12, 8],
        1200.0 + 140.0 * 20.0,
        [0.0; 3],
        [40.0, 30.0, 20.0],
    );
    moved(&b, [20.0, 15.0, 0.0], [0.0, 0.0, -3.0]).unwrap();
    is(
        &b,
        [5, 12, 8],
        1200.0 + 140.0 * 23.0,
        [0.0, 0.0, -3.0],
        [40.0, 30.0, 20.0],
    );
}

/// `b`'s face at `at` is not moved by `by`, and `b` stays as it was.
fn refused(b: &Body, at: [f64; 3], by: [f64; 3]) -> Error {
    let (counts, area) = (b.counts().unwrap(), b.area(1e-9).unwrap());
    let e = moved(b, at, by).unwrap_err();
    assert_eq!(b.counts().unwrap(), counts);
    assert!(rel(b.area(1e-9).unwrap(), area) < 1e-12);
    e
}

/// The foot moved level with the top leaves the upright no height.
#[test]
fn a_move_that_closes_the_face_beside_it_is_refused() {
    all_fixes();
    refused(&step(), [15.0, 25.0, 3.0], [0.0, 0.0, 27.0]);
}

/// The upright's own free edges lean, 10 out over its height of 27, so 5 below the foot they end
/// 50 / 27 inside the foot's: the two faces' free edges no longer meet in a corner.
#[test]
fn free_edges_that_no_longer_meet_are_refused() {
    all_fixes();
    let foot = flat(&[
        [0.0, 0.0, 0.0],
        [30.0, 0.0, 0.0],
        [30.0, 50.0, 0.0],
        [0.0, 50.0, 0.0],
    ]);
    let upright = flat(&[
        [30.0, 0.0, 0.0],
        [30.0, 50.0, 0.0],
        [30.0, 60.0, 27.0],
        [30.0, -10.0, 27.0],
    ]);
    let b = sew(&[&foot, &upright], 1e-6).unwrap().body;
    refused(&b, [15.0, 25.0, 0.0], [0.0, 0.0, -5.0]);
}

/// Three strips at one edge: which of the other two would a moved one meet?
#[test]
fn three_faces_at_an_edge_are_refused() {
    all_fixes();
    let arms = [[-30.0, 0.0], [30.0, 0.0], [0.0, 30.0]].map(|to| bent(&[[0.0, 0.0], to]));
    let b = sew(&[&arms[0], &arms[1], &arms[2]], 1e-6).unwrap().body;
    let e = refused(&b, [0.0, 25.0, 15.0], [2.0, 0.0, 0.0]);
    assert!(matches!(e, Error::Unsupported(_)), "{e:?}");
}
