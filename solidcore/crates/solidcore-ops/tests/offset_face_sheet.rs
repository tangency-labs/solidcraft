//! Faces of an open surface body moved along their normals (solidcraft#38616): the faces beside
//! them follow, a round that ends on other faces keeps its radius, and the free edges go along. Every
//! expected number is worked out by hand in the test's own words.
#![allow(
    clippy::disallowed_methods, // closed-form oracles, not ops geometry
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic
)] // test helpers

mod common;

use common::*;

use std::f64::consts::PI;

use solidcore_ops::boolean::{boolean, union_all, BooleanOp};
use solidcore_ops::offset::offset_faces_with;
use solidcore_ops::stitch::sew;
use solidcore_ops::sweep::{extrude, planar_faces, Curve, DraftCorner};
use solidcore_ops::trim::remove_faces;
use solidcore_ops::{blend, make_box, Blend, Body, CheckLevel, Contract, Corners, Error, Order};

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

/// The Z part of the unit normal of `b`'s face at `at`.
fn up_at(b: &Body, at: [f64; 3]) -> f64 {
    let order = order(b);
    let face = face_at(b, &order, at);
    let normals = b.face_normals_at_points(&order, &[(face, at)]).unwrap();
    normals[0].unwrap().value[2]
}

/// The edge of `b` at `at` rounded at radius 2.
fn round(b: &Body, at: [f64; 3]) {
    blend(
        b,
        Blend::Round,
        &[edge_at(b, at)],
        &[2.0],
        &[],
        Corners::Filled,
    )
    .unwrap();
}

/// Moved by 1 and then by 2, by the same signed distances, the foot is where one move of 3 takes it:
/// its normal points the way it did before each move.
#[test]
fn two_moves_are_one() {
    all_fixes();
    let b = step();
    let up = up_at(&b, [15.0, 25.0, 3.0]);
    assert!((up.abs() - 1.0).abs() < 1e-12, "{up}");
    let mut z = 3.0;
    for down in [1.0, 2.0] {
        let order = order(&b);
        let face = face_at(&b, &order, [15.0, 25.0, z]);
        offset_faces_with(&b, &order, &[face], -down * up, Contract::Closed).unwrap();
        z -= down;
        let after = up_at(&b, [15.0, 25.0, z]);
        assert!((after - up).abs() < 1e-12, "{up} before, {after} after");
    }
    is(&b, [3, 10, 8], 4500.0, [0.0; 3], [60.0, RUN, 30.0]);
}

/// A round of radius 2 between the upright and the top takes 2 off each and puts a quarter turn, pi,
/// in: 4 - pi less profile. The foot 3 down does not touch it: 4500 - 50 (4 - pi) mm², and its middle is
/// where it was, 2 from its axis (32, 28).
#[test]
fn a_round_away_from_the_moved_face_stays() {
    all_fixes();
    let b = step();
    round(&b, [30.0, 25.0, 30.0]);
    let less = RUN * (4.0 - PI);
    let lo = [0.0, 0.0, 3.0];
    is(&b, [4, 13, 10], 4350.0 - less, lo, [60.0, RUN, 30.0]);
    moved(&b, [15.0, 25.0, 3.0], [0.0, 0.0, -3.0]).unwrap();
    is(&b, [4, 13, 10], 4500.0 - less, [0.0; 3], [60.0, RUN, 30.0]);
    let half = 2.0 * 0.5_f64.sqrt();
    face_at(&b, &order(&b), [32.0 - half, 25.0, 28.0 + half]);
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

/// A quarter of a tube of radius 10 about the Y axis, from a flange 20 wide up to a free edge at its
/// top. Moved out by 2 it has radius 12 and the flange is 18 wide, 50 (6 pi + 18) mm²; moved in by 2,
/// radius 8 and 22, 50 (4 pi + 22). Its arcs end at a free edge on one side, over the axis, whichever
/// way its normal points: drawn from the flange and towards it, the two sheets face opposite ways.
#[test]
fn a_quarter_tube_with_a_free_side_moves_either_way() {
    all_fixes();
    let arc = |axis, reference| Curve::Arc {
        center: [0.0; 3],
        axis,
        reference,
        radius: 10.0,
        start: 0.0,
        end: PI / 2.0,
    };
    let from_flange = [
        line([30.0, 0.0], [10.0, 0.0]),
        arc([0.0, -1.0, 0.0], [1.0, 0.0, 0.0]),
    ];
    let to_flange = [
        arc([0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        line([10.0, 0.0], [30.0, 0.0]),
    ];
    let half = 0.5_f64.sqrt();
    let on = [10.0 * half, 25.0, 10.0 * half];
    let facing = [&from_flange, &to_flange].map(|profile| up_at(&strips(profile), on));
    assert!(facing[0] * facing[1] < -0.49, "{facing:?}");
    for profile in [&from_flange, &to_flange] {
        for (by, area, top) in [
            (2.0, RUN * (6.0 * PI + 18.0), 12.0),
            (-2.0, RUN * (4.0 * PI + 22.0), 8.0),
        ] {
            let b = strips(profile);
            let start = RUN * (5.0 * PI + 20.0);
            is(&b, [2, 7, 6], start, [0.0; 3], [30.0, RUN, 10.0]);
            moved(&b, on, [by * half, 0.0, by * half]).unwrap();
            is(&b, [2, 7, 6], area, [0.0; 3], [30.0, RUN, top]);
        }
    }
}

/// A sheet of one face has nothing beside it: it goes as it is, 30 x 50.
#[test]
fn a_face_alone_moves_as_it_is() {
    all_fixes();
    let b = bent(&[[0.0, 3.0], [30.0, 3.0]]);
    moved(&b, [15.0, 25.0, 3.0], [0.0, 0.0, 4.0]).unwrap();
    is(&b, [1, 4, 4], 1500.0, [0.0, 0.0, 7.0], [30.0, RUN, 7.0]);
}

/// A tray 40 x 30 x 20 without a lid: 40 x 30 + 140 x 20 = 4000 mm².
fn tray() -> Body {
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
    sew(&[&walls, &flat(&corners)], 1e-6).unwrap().body
}

/// The tray's floor 3 down: the four walls grow to 23 high, so 40 x 30 + 140 x 23 = 4420 mm². The edges
/// between the walls, which end on the rim at the top and at the floor below, stay sewn.
#[test]
fn a_tray_floor_carries_its_four_walls() {
    all_fixes();
    let b = tray();
    is(&b, [5, 12, 8], 4000.0, [0.0; 3], [40.0, 30.0, 20.0]);
    moved(&b, [20.0, 15.0, 0.0], [0.0, 0.0, -3.0]).unwrap();
    let lo = [0.0, 0.0, -3.0];
    is(&b, [5, 12, 8], 4420.0, lo, [40.0, 30.0, 20.0]);
}

/// A round of radius 2 along the tray's floor and its wall at y = 0 ends on the two walls beside, not at
/// a free edge, and follows the floor. It takes 4 - pi off each mm of its 40, and off the corner of
/// each of the two walls: 42 (4 - pi) mm² less, before the move and after. Its middle is still 2 from
/// its axis, now at y = 2, z = -1.
#[test]
fn a_round_that_ends_on_other_faces_keeps_its_radius() {
    all_fixes();
    let b = tray();
    round(&b, [20.0, 0.0, 0.0]);
    let less = 42.0 * (4.0 - PI);
    is(&b, [6, 15, 10], 4000.0 - less, [0.0; 3], [40.0, 30.0, 20.0]);
    moved(&b, [20.0, 15.0, 0.0], [0.0, 0.0, -3.0]).unwrap();
    let lo = [0.0, 0.0, -3.0];
    is(&b, [6, 15, 10], 4420.0 - less, lo, [40.0, 30.0, 20.0]);
    let half = 2.0 * 0.5_f64.sqrt();
    face_at(&b, &order(&b), [20.0, 2.0 - half, -1.0 - half]);
}

/// `b`'s face at `at` is not moved by `by`, and `b` stays as it was.
fn refused(b: &Body, at: [f64; 3], by: [f64; 3]) -> Error {
    let (counts, area) = (b.counts().unwrap(), b.area(1e-9).unwrap());
    let e = moved(b, at, by).unwrap_err();
    assert_eq!(b.counts().unwrap(), counts);
    assert!(rel(b.area(1e-9).unwrap(), area) < 1e-12);
    e
}

/// The foot moved level with the top leaves the upright no height: refused for that, not as a bad
/// argument.
#[test]
fn a_move_that_closes_the_face_beside_it_is_refused() {
    all_fixes();
    let e = refused(&step(), [15.0, 25.0, 3.0], [0.0, 0.0, 27.0]);
    assert!(matches!(e, Error::Unsupported(_) | Error::NoRoom), "{e:?}");
}

/// A round between the foot and the upright ends at the sheet's free edges, where it has no face to
/// come off against: the foot is not moved, nor the round given another radius, and the message says
/// what to do.
#[test]
fn a_round_that_ends_at_a_free_edge_is_refused() {
    all_fixes();
    let b = step();
    round(&b, [30.0, 25.0, 3.0]);
    let half = 0.5_f64.sqrt();
    let middle = [28.0 + 2.0 * half, 25.0, 5.0 - 2.0 * half];
    for (at, by) in [
        ([15.0, 25.0, 3.0], [0.0, 0.0, -3.0]),
        (middle, [half, 0.0, -half]),
    ] {
        let e = refused(&b, at, by);
        assert!(matches!(e, Error::BlendsNotFollowed { .. }), "{e:?}");
        assert!(e.to_string().contains("delete the round"), "{e}");
    }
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
    let e = refused(&b, [15.0, 25.0, 0.0], [0.0, 0.0, -5.0]);
    assert!(matches!(e, Error::Unsupported(_)), "{e:?}");
}

/// Three strips united at one edge (3 x 3 + 1 edges, 2 + 3 x 2 corners): which of the other two would a
/// moved one meet?
#[test]
fn three_faces_at_an_edge_are_refused() {
    all_fixes();
    let arms = [[-30.0, 0.0], [30.0, 0.0], [0.0, 30.0]].map(|to| bent(&[[0.0, 0.0], to]));
    let b = union_all(arms.into()).unwrap();
    assert_eq!(b.counts().unwrap(), [3, 10, 8]);
    let e = refused(&b, [0.0, 25.0, 15.0], [2.0, 0.0, 0.0]);
    assert!(e.to_string().contains("split the body there"), "{e}");
}

/// The arc about the vertical through `center`, `radius` from it, counter-clockwise from the angle
/// `from` over `turn`; clockwise where `turn` is negative.
fn arc(center: [f64; 2], radius: f64, from: f64, turn: f64) -> Curve {
    Curve::Arc {
        center: [center[0], center[1], 0.0],
        axis: [0.0, 0.0, turn.signum()],
        reference: [from.cos(), from.sin(), 0.0],
        radius,
        start: 0.0,
        end: turn.abs(),
    }
}

/// The solid `outline` (in the plane z = 0) makes run up to `height`.
fn slab(outline: &[Curve], height: f64) -> Body {
    let up = [0.0, 0.0, 1.0];
    extrude(outline, up, height, 0.0, DraftCorner::default(), true).unwrap()
}

/// `b` without its faces at `at`: an open sheet.
fn without(b: &Body, at: &[[f64; 3]]) -> Body {
    let order = order(b);
    let faces: Vec<usize> = at.iter().map(|&p| face_at(b, &order, p)).collect();
    remove_faces(b, &order, &faces).unwrap()
}

/// The point `radius` from the Z axis at the angle `angle` and the height `z`.
fn at_angle(radius: f64, angle: f64, z: f64) -> [f64; 3] {
    [radius * angle.cos(), radius * angle.sin(), z]
}

/// `b` moved its face at `at` up by `by`: it has as many faces, edges and vertices as before and
/// `area` mm², to a millionth: the ends of an arc are found to the kernel's tolerance, 1e-6 mm, which on
/// the smallest of these, 5 mm long, is 2e-7 of its length.
fn goes_up(b: &Body, at: [f64; 3], by: f64, area: f64, what: &str) {
    let counts = b.counts().unwrap();
    measures_up(b, at, by, area, what);
    assert_eq!(b.counts().unwrap(), counts, "{what}");
}

/// [`goes_up`], its edges uncounted.
fn measures_up(b: &Body, at: [f64; 3], by: f64, area: f64, what: &str) {
    moved(b, at, [0.0, 0.0, by]).unwrap_or_else(|e| panic!("{what}: {e}"));
    assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{what}");
    let got = b.area(1e-9).unwrap();
    assert!(rel(got, area) < 1e-6, "{what}: area {got}, not {area}");
}

/// A box with its upright edge at the origin rounded and the round deleted: the top's free edge is a
/// quarter circle, and goes along as that quarter, not as the other three quarters of its circle. The
/// top and the bottom are each L W - (1 - pi/4) r², and the four walls, 2 (L + W) - 2 r long together,
/// are as high as the box after the move.
///
/// - 400 x 300 x 150, r = 116.6789, the top moved by -11.8342: 2 x 117078.4230 + 138.1658 x 1166.6422
///   = 395346.89 mm² (with the rest of the circle it was 352577.35, pi r² less).
/// - 40 x 30 x 15, r = 0.6356, moved by 2.3124: 2 x 1199.9133 + 17.3124 x 138.7288 = 4801.555 mm².
///
/// Each at 0.1 and at 10 times the size too.
#[test]
fn the_free_arc_of_a_rounded_corner_goes_along() {
    all_fixes();
    let boxes = [
        (400.0, 300.0, 150.0, 116.6789, -11.8342, 395_346.89, 0.01),
        (40.0, 30.0, 15.0, 0.6356, 2.3124, 4_801.555, 0.001),
    ];
    for (l, w, h, r, by, by_hand, digits) in boxes {
        let area = 2.0 * (l * w - (1.0 - PI / 4.0) * r * r) + (h + by) * (2.0 * (l + w) - 2.0 * r);
        assert!((area - by_hand).abs() < digits, "{area}, not {by_hand}");
        for scale in [1.0, 0.1, 10.0] {
            let [l, w, h, r, by] = [l, w, h, r, by].map(|x| x * scale);
            let b = make_box([0.0; 3], [l, w, h]).unwrap();
            let corner = edge_at(&b, [0.0, 0.0, h / 2.0]);
            blend(&b, Blend::Round, &[corner], &[r], &[], Corners::Filled).unwrap();
            let on = r * (1.0 - 0.5_f64.sqrt());
            let b = without(&b, &[[on, on, h / 2.0]]);
            let top = [0.7 * l, 0.7 * w, h];
            goes_up(&b, top, by, area * scale * scale, &format!("x{scale}"));
        }
    }
}

/// A part of a ring between the radii 10 and 25, 8 high, over `turn` radians from the angle `from`, all
/// times `scale`.
fn ring(from: f64, turn: f64, scale: f64) -> Body {
    let (inner, outer) = (10.0 * scale, 25.0 * scale);
    let to = from + turn;
    let on = |radius, angle| at_angle(radius, angle, 0.0);
    let (start, end) = (on(inner, from), on(outer, from));
    let outline = [
        Curve::Line { start, end },
        arc([0.0; 2], outer, from, turn),
        Curve::Line {
            start: on(outer, to),
            end: on(inner, to),
        },
        arc([0.0; 2], inner, to, -turn),
    ];
    slab(&outline, 8.0 * scale)
}

/// Part-turn rings of radii 10 and 25, 8 high, over 30 to 330 degrees, with only the walls `kept` of
/// their inner and outer one, the top moved out by 3 and in by 3. The walls stand upright, so each free
/// arc goes up as it is, over as many degrees t (in radians) as before, under half a turn or over it. The
/// top and the bottom are each t (25² - 10²) / 2 = 262.5 t, the two ends 15 wide each and the walls 10 t
/// and 25 t long, all as high as the ring is after the move: 525 t + (30 + 10 t + 25 t) (8 + by), less the
/// walls deleted. Every third angle is at 0.1 times that size, and every third at 10 times.
fn free_arcs_of_rings_go_along(kept: [bool; 2]) {
    all_fixes();
    let sizes = [1.0, 0.1, 10.0];
    for step in 1..=11_u16 {
        let turn = PI / 6.0 * f64::from(step);
        let from = 0.7 * f64::from(step);
        let middle = from + turn / 2.0;
        let scale = sizes[usize::from(step) % 3];
        let gone: Vec<[f64; 3]> = [10.0, 25.0]
            .into_iter()
            .zip(kept)
            .filter(|&(_, kept)| !kept)
            .map(|(r, _)| at_angle(r * scale, middle, 4.0 * scale))
            .collect();
        let walls = [10.0 * turn, 25.0 * turn]
            .into_iter()
            .zip(kept)
            .filter(|&(_, kept)| kept)
            .map(|(long, _)| long)
            .sum::<f64>();
        for by in [3.0, -3.0] {
            let b = without(&ring(from, turn, scale), &gone);
            let area = (525.0 * turn + (30.0 + walls) * (8.0 + by)) * scale * scale;
            let top = at_angle(17.5 * scale, middle, 8.0 * scale);
            let what = format!("{} degrees x{scale}, walls {kept:?}, {by}", 30 * step);
            goes_up(&b, top, by * scale, area, &what);
        }
    }
}

/// [`free_arcs_of_rings_go_along`] with the inner wall deleted: the shorter arcs are free.
#[test]
fn the_free_inner_arcs_of_a_part_turn_ring_go_along() {
    free_arcs_of_rings_go_along([false, true]);
}

/// [`free_arcs_of_rings_go_along`] with the outer wall deleted: the longer arcs are free.
#[test]
fn the_free_outer_arcs_of_a_part_turn_ring_go_along() {
    free_arcs_of_rings_go_along([true, false]);
}

/// [`free_arcs_of_rings_go_along`] with both walls deleted: two free arcs on one face.
#[test]
fn both_free_arcs_of_a_part_turn_ring_go_along() {
    free_arcs_of_rings_go_along([false, false]);
}

/// A sector of the ellipse x²/30² + y²/20² = 1, a quarter or three quarters of it round from (30, 0), 10
/// high, without its elliptic wall. Its top is q pi 30 x 20 / 4 for q quarters, and its two flat walls are
/// 30 and 20 wide: 2 q 150 pi + 50 (10 + by). For by = 3, one quarter: 942.4778 + 650 = 1592.4778 mm².
#[test]
fn the_free_arc_of_an_ellipse_goes_along() {
    all_fixes();
    let (a, b) = (30.0, 20.0);
    let half = 0.5_f64.sqrt();
    let round = [
        [a, 0.0, 0.0, 1.0],
        [a, b, 0.0, half],
        [0.0, b, 0.0, 1.0],
        [-a, b, 0.0, half],
        [-a, 0.0, 0.0, 1.0],
        [-a, -b, 0.0, half],
        [0.0, -b, 0.0, 1.0],
    ];
    for (quarters, last) in [(1_u8, [0.0, b, 0.0]), (3, [0.0, -b, 0.0])] {
        let points = round[..=2 * usize::from(quarters)].to_vec();
        let inside = (1..quarters).flat_map(|q| [f64::from(q); 2]);
        let mut knots = vec![0.0; 3];
        knots.extend(inside);
        knots.extend([f64::from(quarters); 3]);
        let outline = [
            Curve::Nurbs {
                degree: 2,
                points,
                knots,
            },
            Curve::Line {
                start: last,
                end: [0.0; 3],
            },
            Curve::Line {
                start: [0.0; 3],
                end: [a, 0.0, 0.0],
            },
        ];
        for by in [3.0, -3.0] {
            let sheet = without(&slab(&outline, 10.0), &[[a * half, b * half, 5.0]]);
            let area = f64::from(quarters) * 300.0 * PI + 50.0 * (10.0 + by);
            let what = format!("{quarters} quarters, {by}");
            goes_up(&sheet, [5.0, 5.0, 10.0], by, area, &what);
        }
    }
}

/// The solid between z = 0 and 10 inside `outline` and on the side of the slanted plane u = z - 5 where u
/// is less, u being the distance from the Z axis in the direction `toward` degrees from X.
fn cut_off_aslant(outline: &[Curve], toward: f64) -> Body {
    let (sin, cos) = toward.to_radians().sin_cos();
    let at = |u: f64, z: f64| [50.0 * sin + u * cos, u * sin - 50.0 * cos, z];
    let corners = [
        at(-6.0, -1.0),
        at(60.0, -1.0),
        at(60.0, 11.0),
        at(6.0, 11.0),
    ];
    let sides: Vec<Curve> = (0..4)
        .map(|i| Curve::Line {
            start: corners[i],
            end: corners[(i + 1) % 4],
        })
        .collect();
    let along = [-sin, cos, 0.0];
    let tool = extrude(&sides, along, 100.0, 0.0, DraftCorner::default(), true).unwrap();
    boolean(slab(outline, 10.0), tool, BooleanOp::Subtract)
        .unwrap()
        .unwrap()
}

/// The area of the ellipse with the half axes `a` and `b` on the side of a chord where the distance
/// from the centre along a direction is less than `u`, `s` being how far the ellipse reaches that way: a
/// disc's, pi - acos(u / s) + (u / s) sqrt(1 - (u / s)²), stretched by a and b.
fn part_of_ellipse(a: f64, b: f64, s: f64, u: f64) -> f64 {
    let part = u / s;
    a * b * (PI - part.acos() + part * (1.0 - part * part).sqrt())
}

/// The solid inside the ellipse `outline` with the half axes `half`, cut off aslant `toward` degrees from
/// X ([`cut_off_aslant`]), without its round wall: a bottom, a top and the slanted wall between their
/// chords. The free arc of the top truly gets shorter as the top moves in.
///
/// The ellipse reaches s = sqrt(a² cos² + b² sin²) that way, and with A(u) = [`part_of_ellipse`] the area
/// after the top moved up by d is A(5 + d) + A(-5) and the wall, at 45 degrees sqrt(2) times the part it stands
/// over, sqrt(2) (A(5 + d) - A(-5)).
///
/// Moved out, the wall's own free edge, an ellipse cut off its axes, would have to run on along itself. The
/// kernel continues it by its mirror image, which leaves the ellipse, so it misses the corner the top's
/// arc ends in: the move is refused, and the body stays as it was. (The same mirror image can cross the
/// chord the top and the wall share, which then comes back in two pieces, so the edges aren't counted.)
fn arc_cut_aslant_gets_shorter(outline: &[Curve], [a, b]: [f64; 2], toward: f64) {
    let (sin, cos) = toward.to_radians().sin_cos();
    let reach = (a * cos).hypot(b * sin);
    let area = |by: f64| {
        let part = |u: f64| part_of_ellipse(a, b, reach, u);
        let (top, bottom) = (part(5.0 + by), part(-5.0));
        top + bottom + 2.0_f64.sqrt() * (top - bottom)
    };
    let sheet = || {
        let sheet = without(&cut_off_aslant(outline, toward), &[[-a, 0.0, 5.0]]);
        assert_eq!(sheet.counts().unwrap(), [3, 6, 4]);
        sheet
    };
    let top = [-0.7 * a, 0.0, 10.0];
    for by in [-2.0, -7.0] {
        let sheet = sheet();
        measures_up(&sheet, top, by, area(by), &format!("{by}"));
        assert_eq!(sheet.counts().unwrap()[0], 3, "{by}");
    }
    let out = sheet();
    moved(&out, top, [0.0, 0.0, 2.0]).unwrap_err();
    assert_eq!(out.counts().unwrap(), [3, 6, 4]);
    let got = out.area(1e-9).unwrap();
    assert!(rel(got, area(0.0)) < 1e-6, "{got}, not {}", area(0.0));
}

/// A cylinder of radius 10 cut off by the plane x = z - 5. The top's chord is at x = 5 + d, so its free arc
/// runs over 2 (pi - acos((5 + d) / 10)): 240 degrees, 215 for d = -2, and 157, under half a turn, for d = -7.
#[test]
fn a_free_arc_that_gets_shorter_keeps_its_side() {
    all_fixes();
    let round = [arc([0.0; 2], 10.0, 0.0, 2.0 * PI)];
    arc_cut_aslant_gets_shorter(&round, [10.0; 2], 0.0);
}

/// The ellipse x²/30² + y²/20² = 1 cut off aslant 40 degrees from its long axis. Its arcs end off its axes,
/// where they are continued by their mirror images and not by the ellipse: a cut a turn on is another
/// point there, and must not be taken either.
#[test]
fn a_free_arc_of_an_ellipse_cut_off_its_axes_keeps_its_side() {
    all_fixes();
    let (a, b) = (30.0, 20.0);
    let half = 0.5_f64.sqrt();
    let turn = |angle: f64, far: f64, w: f64| {
        let (sin, cos) = angle.to_radians().sin_cos();
        [a * far * cos, b * far * sin, 0.0, w]
    };
    let mut points = vec![turn(0.0, 1.0, 1.0)];
    let mut knots = vec![0.0; 3];
    for quarter in 0..4_u8 {
        let from = 90.0 * f64::from(quarter);
        points.push(turn(from + 45.0, 1.0 / half, half));
        points.push(turn(from + 90.0, 1.0, 1.0));
        knots.extend([f64::from(quarter + 1); 2]);
    }
    knots.push(4.0);
    let outline = [Curve::Nurbs {
        degree: 2,
        points,
        knots,
    }];
    arc_cut_aslant_gets_shorter(&outline, [a, b], 40.0);
}
