//! A flat face moved beside a round (a part of a cylinder or cone): the round is made longer or
//! shorter and stays the cylinder or cone it was. Moved outward, it came out as a spline
//! surface. Every volume is by hand.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::f64::consts::PI;

use solidcore_ops::boolean::boolean;
use solidcore_ops::{
    make_box, make_cone, make_cylinder, offset_faces, Body, BooleanOp, CheckLevel,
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
