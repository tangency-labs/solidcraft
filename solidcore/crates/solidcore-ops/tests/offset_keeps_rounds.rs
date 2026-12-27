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

/// The area of a step's section, 40 long, its lower part `w` high and its upper 20: a round of
/// radius 6 on the outer edge (its cylinder touches the line x = 15), and on the inner edge a
/// round of radius 5 that rolls onto it, no flat left between. Both sections as sectors and
/// trapezia.
#[allow(clippy::disallowed_methods)] // the test's closed form, not ops computing geometry
fn rolled_step_area(w: f64) -> f64 {
    let (outer, inner) = ((21.0, 14.0), 5.0 + w);
    // the inner arc's centre is 5 above the wall and 6 + 5 from the outer one's
    let down = inner - outer.1;
    let across = (121.0 - down * down).sqrt();
    let x = outer.0 - across;
    let at = (outer.0 - across * 6.0 / 11.0, outer.1 + down * 6.0 / 11.0);
    // both arcs turn from the upright to that normal
    let turn = (across / 11.0).asin();
    // under each arc: the trapezium between its centre and where they meet, less the inner
    // arc's sector or with the outer one's
    let under_inner = (at.0 - x) * (inner + at.1) / 2.0 - 12.5 * turn;
    let under_outer = (outer.0 - at.0) * (outer.1 + at.1) / 2.0 + 18.0 * turn;
    x * w + under_inner + under_outer + 19.0 * 20.0
}

/// The 8 thick step of [`rolled_step_area`], its lower part 10 high.
fn rolled_step() -> Body {
    let low = make_box([0.0; 3], [40.0, 10.0, 8.0]).unwrap();
    let high = make_box([15.0, 0.0, 0.0], [25.0, 20.0, 8.0]).unwrap();
    let b = boolean(low, high, BooleanOp::Union).unwrap().unwrap();
    for (at, radius) in [([15.0, 20.0, 4.0], 6.0), ([15.0, 10.0, 4.0], 5.0)] {
        let edge = common::edge_at(&b, at);
        blend(&b, Blend::Round, &[edge], &[radius], &[], Corners::Filled).unwrap();
    }
    b
}

/// The step's lower wall moved, alone and with a square boss flush with it: its round, which
/// runs smoothly into the next one, follows it. The sharp corner it hides lies past the arc the
/// next round's face was made with, and the move was refused (solidcraft#39065).
#[test]
fn a_wall_moves_whose_round_runs_smoothly_into_the_next_one() {
    let area = rolled_step_area(10.0);
    let alone = rolled_step();
    let close = |got: f64, want: f64, d: f64| {
        assert!((got - want).abs() < 1e-7 * want, "{d}: {got} for {want}");
    };
    close(alone.volume(1e-10).unwrap(), 8.0 * area, 0.0);
    // the boss, 4 x 5 and 3 above the step's end face, its front in the wall's plane
    let boss = make_box([3.0, 5.0, 4.0], [4.0, 5.0, 7.0]).unwrap();
    let with_boss = boolean(rolled_step(), boss, BooleanOp::Union)
        .unwrap()
        .unwrap();
    for d in [-0.9, -0.1, 0.1, 0.8, 2.0] {
        let want = 8.0 * rolled_step_area(10.0 + d);
        let b = moved(&alone, [2.0, 10.0, 2.0], d);
        close(b.volume(1e-10).unwrap(), want, d);
        assert_eq!(rounds(&b).1 + rounds(&b).0.len(), 2, "{d}: its two rounds");
        assert_eq!(rounds(&b).2, 9, "{d}");
        let b = moved(&with_boss, [2.0, 10.0, 2.0], d);
        close(b.volume(1e-10).unwrap(), want + 4.0 * 3.0 * (5.0 + d), d);
    }
}
