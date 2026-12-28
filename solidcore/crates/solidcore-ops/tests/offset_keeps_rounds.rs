//! A flat face moved beside a round (a part of a cylinder or cone): the round is made longer or
//! shorter and stays the cylinder or cone it was. Moved outward, it came out as a spline
//! surface. Every volume is by hand, or that of the same part built at its new size.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

mod common;

use std::f64::consts::PI;

use solidcore_ops::affine::rotation;
use solidcore_ops::boolean::boolean;
use solidcore_ops::{
    blend, make_box, make_cone, make_cylinder, offset_faces, Blend, Body, BooleanOp, CheckLevel,
    Corners,
};
use solidcore_record::brep::Surface;

/// `body` with its flat face at `at` moved `d` along its normal, checked.
fn moved(body: &Body, at: [f64; 3], d: f64) -> Body {
    let b = body.copy().unwrap();
    let order = b.to_record().unwrap().1;
    let f = b.face_at(&order, at, 1e-3).unwrap().expect("a face there");
    offset_faces(&b, &order, &[f], d).unwrap();
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    b
}

/// The radii of the cylinders and the number of cones among `b`'s faces, and how many faces it
/// has.
fn rounds(b: &Body) -> (Vec<f64>, usize, usize) {
    let faces = b.to_record().unwrap().0.faces;
    let radii = faces.iter().filter_map(|f| match f.surface {
        Surface::Cylinder { radius, .. } => Some(radius),
        _ => None,
    });
    let cones = faces
        .iter()
        .filter(|f| matches!(f.surface, Surface::Cone { .. }))
        .count();
    (radii.collect(), cones, faces.len())
}

/// A 30 high block whose upright edge is a quarter of a cylinder of radius 5: the section is
/// 40 x 20 less the corner's `25 (1 - PI / 4)`. Its top and its far side are moved both ways.
#[test]
fn a_quarter_round_stays_a_cylinder_when_the_face_at_its_end_moves() {
    let corner = make_box([0.0; 3], [5.0, 5.0, 30.0]).unwrap();
    let round = make_cylinder([5.0, 5.0, 0.0], 5.0, 30.0).unwrap();
    let gone = boolean(corner, round, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    let block = make_box([0.0; 3], [40.0, 20.0, 30.0]).unwrap();
    let b = boolean(block, gone, BooleanOp::Subtract).unwrap().unwrap();
    let cut = 25.0 * (1.0 - PI / 4.0);
    assert_eq!(rounds(&b), (vec![5.0], 0, 7));
    for d in [-5.0, -1.0, -0.1, 0.1, 1.0, 5.0, 40.0] {
        let up = moved(&b, [20.0, 10.0, 30.0], d);
        let want = (800.0 - cut) * (30.0 + d);
        let got = up.volume(1e-10).unwrap();
        assert!((got - want).abs() < 1e-8 * want, "{d}: {got}, not {want}");
        assert_eq!(rounds(&up), (vec![5.0], 0, 7), "{d}");
        // and moved back again, from the body the move made
        let back = moved(&up, [20.0, 10.0, 30.0 + d], -d);
        assert_eq!(rounds(&back), (vec![5.0], 0, 7), "{d} and back");
    }
}

/// solidcraft#40020: a cone, radius 5 to 2.5 over a height of 120, cut by the plane x = 1.5, its
/// curved top edge rounded at 0.25, and its wall moved 0.1 out. The round follows: the part is the
/// one built from the cone whose radii are larger by `0.1 sqrt(1 + (2.5 / 120)^2)`, what 0.1 along
/// the wall's normal is square to the axis, cut and rounded the same way. The cone's seam is
/// turned round the axis, on the wall and off it.
#[test]
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn the_wall_of_a_cut_cone_moves_out_with_the_round_on_its_top_edge() {
    let grown = 0.1 * (1.0_f64 + (2.5_f64 / 120.0).powi(2)).sqrt();
    let part = |more: f64, turn: f64| {
        let cone = make_cone([0.0; 3], 5.0 + more, 2.5 + more, 120.0).unwrap();
        cone.transform(&rotation([0.0; 3], [0.0, 0.0, 1.0], turn).unwrap())
            .unwrap();
        let side = make_box([1.5, -50.0, -5.0], [50.0, 100.0, 130.0]).unwrap();
        let cut = boolean(cone, side, BooleanOp::Subtract).unwrap().unwrap();
        let top = common::edge_at(&cut, [0.0, -2.5 - more, 120.0]);
        blend(&cut, Blend::Round, &[top], &[0.25], &[], Corners::Filled).unwrap();
        cut
    };
    let want = part(grown, 0.0).volume(1e-10).unwrap();
    for turn in [0.0, PI / 4.0, PI / 2.0, PI] {
        let out = moved(&part(0.0, turn), [0.0, -3.75, 60.0], 0.1);
        let got = out.volume(1e-10).unwrap();
        assert!(
            (got - want).abs() < 1e-8 * want,
            "{turn}: {got}, not {want}"
        );
    }
}

/// Half a cone, radius 10 at z = 0 to 6 at z = 20, and its flat ends moved: the cone runs on at
/// its own slope of 1 in 5, `PI h / 6 (r0^2 + r0 r1 + r1^2)`.
#[test]
fn half_a_cone_stays_a_cone_when_an_end_moves() {
    let whole = make_cone([0.0; 3], 10.0, 6.0, 20.0).unwrap();
    let half = make_box([0.0, -20.0, -1.0], [20.0, 40.0, 30.0]).unwrap();
    let b = boolean(whole, half, BooleanOp::Subtract).unwrap().unwrap();
    let volume = |h: f64, r0: f64, r1: f64| PI * h / 6.0 * (r0 * r0 + r0 * r1 + r1 * r1);
    for d in [-2.0, 1.0, 5.0] {
        for (at, want) in [
            ([-3.0, 0.0, 20.0], volume(20.0 + d, 10.0, 6.0 - 0.2 * d)),
            ([-3.0, 0.0, 0.0], volume(20.0 + d, 10.0 + 0.2 * d, 6.0)),
        ] {
            let m = moved(&b, at, d);
            let got = m.volume(1e-10).unwrap();
            assert!(
                (got - want).abs() < 1e-8 * want,
                "{d} at {at:?}: {got}, not {want}"
            );
            assert_eq!(rounds(&m).1, 1, "{d} at {at:?}");
        }
    }
}

/// The section of a step, `high` over its floor, that the round `top` on its upper edge and the
/// round `foot` at its foot add to the sharp one, and how far out from the wall the foot's reaches.
/// With `top + foot <= high` each lies on the wall, and they add `(foot^2 - top^2) (1 - PI / 4)`.
/// Else they touch each other, the wall between them gone: the top's centre is `top` behind the
/// wall and `high - top` up, the foot's `foot` up and `top + foot` from it, so `out` in front of the
/// wall with `out + top = sqrt((top + foot)^2 - (high - top - foot)^2)`. Each round's height is
/// integrated over its own stretch, out to the point where they touch.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn two_rounds_on_a_wall(high: f64, top: f64, foot: f64) -> (f64, f64) {
    if top + foot <= high {
        return ((foot * foot - top * top) * (1.0 - PI / 4.0), foot);
    }
    let (reach, rise) = (top + foot, high - top - foot);
    let run = (reach * reach - rise * rise).sqrt();
    let out = run - top;
    // the area under a circle of radius `r` between 0 and `x` across from its centre
    let under = |r: f64, x: f64| (x * (r * r - x * x).sqrt() + r * r * (x / r).asin()) / 2.0;
    let (across_top, across_foot) = (run * top / reach, run * foot / reach);
    // from the wall's plane: what the top round leaves behind it, `top` across, less the block's,
    // and the foot's, over the floor
    let of_top = (high - top) * across_top + under(top, across_top);
    let of_foot = foot * across_foot - under(foot, across_foot);
    (of_top + of_foot - high * top, out)
}

/// What a hole of radius 3 about `y` takes out of a floor 20 thick and of a round `foot` that rises
/// from it at `from` on: `2 sqrt(9 - (t - y)^2)` across at `t`, with `t = y + 3 sin(a)`.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn bored_through(y: f64, from: f64, foot: f64) -> f64 {
    let steps = 200_000;
    let wide = PI / f64::from(steps);
    (0..steps)
        .map(|i| {
            let a = (f64::from(i) + 0.5) * wide - PI / 2.0;
            let up = (y + 3.0 * a.sin() - from).max(0.0);
            let high = 20.0 + foot - (foot * foot - up * up).sqrt();
            18.0 * a.cos() * a.cos() * high * wide
        })
        .sum()
}

/// solidcraft#42399: a 60 x 80 plate, 20 thick, with a step from y = 40 on, 40 high, a round of 12
/// on its upper edge and one of 9 at its foot. Lowered by 25 the wall is 15 high and the two meet:
/// the foot's rolls on over the top one. It stayed where it was, with a ledge where the top one came
/// down on it, or the move was refused. A hole through the floor clear of the foot's round changes
/// nothing, and one through the round at the foot is cut through it where it comes to lie.
#[test]
fn a_step_lowered_until_its_two_rounds_meet_has_the_foot_s_roll_over_the_top_one() {
    for (high, top, foot, down) in [
        (40.0, 12.0, 9.0, 25.0),
        (40.0, 12.0, 9.0, 27.5),
        (43.0, 20.0, 16.0, 9.0),
        (30.0, 6.0, 14.0, 12.0),
        // they still have room, and just touch
        (40.0, 12.0, 9.0, 10.0),
        (40.0, 12.0, 9.0, 19.0),
    ] {
        for hole in [None, Some(8.0), Some(30.0), Some(35.5)] {
            let plate = make_box([0.0; 3], [60.0, 80.0, 20.0]).unwrap();
            let step = make_box([0.0, 40.0, 0.0], [60.0, 40.0, 20.0 + high]).unwrap();
            let mut b = boolean(plate, step, BooleanOp::Union).unwrap().unwrap();
            for (z, r) in [(20.0 + high, top), (20.0, foot)] {
                let e = common::edge_at(&b, [30.0, 40.0, z]);
                blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled).unwrap();
            }
            if let Some(y) = hole {
                let bore = make_cylinder([30.0, y, -1.0], 3.0, 80.0).unwrap();
                b = boolean(b, bore, BooleanOp::Subtract).unwrap().unwrap();
            }
            let what = format!("{high} high, rounds {top} and {foot}, down {down}, hole {hole:?}");
            let volume = |high: f64| {
                let (more, out) = two_rounds_on_a_wall(high, top, foot);
                let bored = hole.map_or(0.0, |y| bored_through(y, 40.0 - out, foot));
                60.0 * (80.0 * 20.0 + 40.0 * high + more) - bored
            };
            let faces = b.counts().unwrap()[0];
            let near = |b: &Body, high: f64| {
                let got = b.volume(1e-10).unwrap();
                assert!(
                    (got - volume(high)).abs() < 1e-6,
                    "{what}: {got}, not {}",
                    volume(high)
                );
            };
            near(&b, high);
            let low = moved(&b, [30.0, 79.0, 20.0 + high], -down);
            near(&low, high - down);
            // where they touch the wall between them is gone
            let gone = usize::from(top + foot >= high - down);
            assert_eq!(low.counts().unwrap()[0], faces - gone, "{what}");
        }
    }
}

/// The same step with a hole that touches the edge of the round at its foot: that round
/// cannot come off, and the move that needs it to is refused, the part left as it was. It was made
/// with the round as it lay. A move that leaves both their room is made.
#[test]
fn a_step_whose_foot_round_a_hole_cuts_is_not_lowered_onto_it() {
    let plate = make_box([0.0; 3], [60.0, 80.0, 20.0]).unwrap();
    let step = make_box([0.0, 40.0, 0.0], [60.0, 40.0, 60.0]).unwrap();
    let b = boolean(plate, step, BooleanOp::Union).unwrap().unwrap();
    for (z, r) in [(60.0, 12.0), (20.0, 9.0)] {
        let e = common::edge_at(&b, [30.0, 40.0, z]);
        blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled).unwrap();
    }
    let bore = make_cylinder([30.0, 34.0, -1.0], 3.0, 40.0).unwrap();
    let b = boolean(b, bore, BooleanOp::Subtract).unwrap().unwrap();
    let was = b.volume(1e-10).unwrap();
    let low = moved(&b, [30.0, 79.0, 60.0], -10.0);
    let got = low.volume(1e-10).unwrap();
    assert!(
        (was - got - 60.0 * 40.0 * 10.0).abs() < 1e-6,
        "{was} to {got}"
    );
    let order = b.to_record().unwrap().1;
    let f = b
        .face_at(&order, [30.0, 79.0, 60.0], 1e-3)
        .unwrap()
        .unwrap();
    assert!(offset_faces(&b, &order, &[f], -25.0).is_err());
    assert_eq!(b.volume(1e-10).unwrap().to_bits(), was.to_bits());
}

/// A plate's side that reaches further down on the left and further up on the right, a round of
/// 2.67 on its top edge on the left and one of 4.52 on its lower edge on the right. The left top
/// comes down below the level of the right one's upper line. Side by side the two never touch, and
/// the move leaves the lower one alone: by hand the two boxes, less each round's corner over its own
/// length. Where the edges lie over each other for 0.5 no part has both, and the move is refused.
#[test]
fn a_round_moves_past_the_level_of_one_beside_it_on_the_same_wall() {
    let (deep, across, end) = (39.843_829, 17.947_631, 39.883_624);
    let (low, high, right_high, down) = (10.832_756, 22.619_697, 27.036_476, 17.421_264);
    let (top, foot) = (2.666_929, 4.523_743);
    for lap in [0.0, 0.5] {
        let mut b = make_box([0.0; 3], [across, deep, high]).unwrap();
        for more in [
            make_box([across, 0.0, 0.0], [end - across, deep, right_high]).unwrap(),
            make_box([0.0, 0.0, -low], [across - lap, deep, low]).unwrap(),
        ] {
            b = boolean(b, more, BooleanOp::Union).unwrap().unwrap();
        }
        for (at, r) in [([9.0, 0.0, high], top), ([29.0, 0.0, 0.0], foot)] {
            let e = common::edge_at(&b, at);
            blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled).unwrap();
        }
        let was = b.volume(1e-10).unwrap();
        let order = b.to_record().unwrap().1;
        let f = b.face_at(&order, [9.0, 12.0, high], 1e-3).unwrap().unwrap();
        let made = offset_faces(&b, &order, &[f], -down);
        if lap > 0.0 {
            assert!(made.is_err(), "over each other for {lap}");
            assert_eq!(b.volume(1e-10).unwrap().to_bits(), was.to_bits());
            continue;
        }
        made.unwrap();
        let corner = |r: f64| (1.0 - PI / 4.0) * r * r;
        let want = deep * (across * (low + high - down) + (end - across) * right_high)
            - across * corner(top)
            - (end - across) * corner(foot);
        let got = b.volume(1e-10).unwrap();
        assert!((got - want).abs() < 1e-6, "{got}, not {want}");
    }
}

/// Two blocks beside each other, flush in front, 35.344 and 32.238 high, each with a round on its own
/// top front edge. The taller one comes down by 2.994: the line of its round on the front wall passes
/// below the other's, and the two still do not touch. By hand the blocks less their corners.
#[test]
fn a_block_comes_down_beside_a_lower_one_rounded_on_the_same_wall() {
    let (deep, wide, high, top) = (40.0, [20.746, 15.526], [35.344, 32.238], [6.548, 6.028]);
    let mut b = make_box([0.0; 3], [wide[0], deep, high[0]]).unwrap();
    let low = make_box([wide[0], 0.0, 0.0], [wide[1], deep, high[1]]).unwrap();
    b = boolean(b, low, BooleanOp::Union).unwrap().unwrap();
    for (at, r) in [
        ([10.0, 0.0, high[0]], top[0]),
        ([28.0, 0.0, high[1]], top[1]),
    ] {
        let e = common::edge_at(&b, at);
        blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled).unwrap();
    }
    let got = moved(&b, [10.0, 30.0, high[0]], -2.994)
        .volume(1e-10)
        .unwrap();
    let block = |i: usize, high: f64| wide[i] * (deep * high - (1.0 - PI / 4.0) * top[i] * top[i]);
    let want = block(0, high[0] - 2.994) + block(1, high[1]);
    assert!((got - want).abs() < 1e-6, "{got}, not {want}");
}

/// Two rounds on the edges of one side of a plate, and two in the corners of a step's recess, whose
/// wall gets too low for both: there is no part with both, and none was built from new. The move is
/// refused, the part left as it was; it came out with one round cut off by the other.
#[test]
fn a_wall_too_low_for_the_rounds_on_both_its_edges_is_not_made() {
    for recess in [false, true] {
        let mut b = make_box([0.0; 3], [60.0, 60.0, 30.0]).unwrap();
        if recess {
            let more = make_box([-30.0, 0.0, -20.0], [90.0, 60.0, 80.0]).unwrap();
            b = boolean(more, b, BooleanOp::Subtract).unwrap().unwrap();
        }
        for (z, r) in [(30.0, 7.0), (0.0, 11.0)] {
            let e = common::edge_at(&b, [0.0, 30.0, z]);
            blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled).unwrap();
        }
        let was = b.volume(1e-10).unwrap();
        let order = b.to_record().unwrap().1;
        let f = b
            .face_at(&order, [59.0, 30.0, 30.0], 1e-3)
            .unwrap()
            .unwrap();
        let sign = if recess { 1.0 } else { -1.0 };
        for lower in [12.5, 14.0, 17.0] {
            let made = offset_faces(&b, &order, &[f], sign * lower);
            assert!(made.is_err(), "recess {recess}, {lower} lower");
            assert_eq!(b.volume(1e-10).unwrap().to_bits(), was.to_bits());
        }
    }
}
