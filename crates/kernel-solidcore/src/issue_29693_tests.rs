//! Issue #29693: a cone's top face raised past the height where a notch in its rim ends in the
//! cone's side.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::f64::consts::{PI, TAU};

use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};

use crate::{Body, BoolOp, boolean, cylinder, measure, offset_faces, revolve};

/// The issue's part: a cone r 25 to 10 over 50 mm, with a notch r 1.2 whose axis is 10 mm from
/// the cone's, cut down 10 mm from its top.
fn notched_cone() -> Body {
    let outer = Loop2::polygon(&[Vec2::ZERO, Vec2::new(25.0, 0.0), Vec2::new(10.0, 50.0), Vec2::new(0.0, 50.0)]);
    let side = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let body = revolve(&side, &[Region2 { outer, holes: Vec::new() }], Vec2::ZERO, Vec2::Y, TAU).unwrap().remove(0);
    let tool = cylinder(Vec3::new(0.0, 10.0, 40.0), Vec3::Z, 1.2, 10.0).unwrap();
    boolean(&body, &tool, BoolOp::Cut).unwrap().unwrap()
}

/// Until 4 mm the notch still opens in the raised top. By hand: the cone, r(z) = 25 - 0.3 z,
/// raised to H = 50 + d is the frustum PI H / 3 (25^2 + 25 R + R^2), R = r(H), and the notch is at
/// each height from 40 up the lens common to the two circles, 10 apart, integrated to H
/// (midpoint rule, 400000 panels, in the root of the distance to z = 54).
#[test]
fn a_cone_top_rises_while_its_rim_notch_reaches_it() {
    for (d, notch) in [(0.0, 41.264_521_548_8), (3.9, 44.966_935_343_7), (3.999, 44.967_337_300_5)] {
        let body = if d == 0.0 { notched_cone() } else { offset_faces(&notched_cone(), &[Vec3::new(0.0, 0.0, 50.0)], d).unwrap() };
        let h = 50.0 + d;
        let r = 25.0 - 0.3 * h;
        let want = PI * h / 3.0 * (625.0 + 25.0 * r + r * r) - notch;
        let got = measure(&body).unwrap().volume;
        assert!((got - want).abs() < 1e-5, "{d}: {got}, want {want}");
    }
}

/// The notch ends where the cone's side has drawn in to its far wall, 25 - 0.3 z = 10 - 1.2, at
/// z = 54. A top raised that far or past it has no rim left in the notch, which the local move does not
/// make, and the refusal says how far it can go: 4 mm.
#[test]
fn a_cone_top_raised_past_its_rim_notch_is_refused_with_the_limit() {
    for d in [4.0, 4.001, 8.0] {
        let e = offset_faces(&notched_cone(), &[Vec3::new(0.0, 0.0, 50.0)], d).unwrap_err().to_string();
        assert!(e.ends_with("the face would move past where it meets the face beside it; keep the distance below 4 mm in magnitude"), "{d}: {e}");
    }
}
