//! Issue #29693: a cone's top face raised past the height where a notch in its rim ends in the
//! cone's side.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::f64::consts::{PI, TAU};

use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};

use crate::{Body, BoolOp, boolean, box_solid, cylinder, measure, offset_faces, revolve};

/// The issue's part: a cone r 25 to 10 over 50 mm, with a notch r 1.2 whose axis is 10 mm from
/// the cone's, cut down 10 mm from its top.
fn notched_cone() -> Body {
    cone_notched_down_to(40.0)
}

fn cone_notched_down_to(floor: f64) -> Body {
    let outer = Loop2::polygon(&[Vec2::ZERO, Vec2::new(25.0, 0.0), Vec2::new(10.0, 50.0), Vec2::new(0.0, 50.0)]);
    let side = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let body = revolve(&side, &[Region2 { outer, holes: Vec::new() }], Vec2::ZERO, Vec2::Y, TAU).unwrap().remove(0);
    let tool = cylinder(Vec3::new(0.0, 10.0, floor), Vec3::Z, 1.2, 50.0 - floor).unwrap();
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

/// Past z = 54 the top is a whole disc and the notch a hole in the cone's side with one closed edge:
/// the frustum of the test above less the whole lens from 40 to 54, 44.9673373045 whatever the
/// height (Simpson's rule, 20000 panels, in the angle t of z = mid - half cos t). Five faces: the
/// base, the side, the top, the notch's wall and its floor.
#[test]
fn a_cone_top_rises_past_its_rim_notch() {
    for d in [4.001, 4.1, 5.0, 8.0] {
        let body = offset_faces(&notched_cone(), &[Vec3::new(0.0, 0.0, 50.0)], d).unwrap();
        let h = 50.0 + d;
        let r = 25.0 - 0.3 * h;
        let want = PI * h / 3.0 * (625.0 + 25.0 * r + r * r) - 44.967_337_304_5;
        let got = measure(&body).unwrap().volume;
        assert!((got - want).abs() < 1e-5, "{d}: {got}, want {want}");
        assert_eq!(body.face_count(), 5, "{d}");
    }
}

/// The notch ends where the cone's side has drawn in to its far wall, 25 - 0.3 z = 10 - 1.2, at
/// z = 54. A top raised just that far touches the notch in one point, and a notch only down to
/// z = 47 is cut through its floor by the side, so it closes into no hole however far the top goes.
/// The local move makes neither, and the refusal says how far it can go: 4 mm. So it does for the
/// cone cut off at y = -5 raised 18 mm, to a top of radius 4.6 that no longer reaches the cut.
#[test]
fn a_cone_top_raised_past_its_rim_notch_is_refused_with_the_limit() {
    for (floor, d) in [(40.0, 4.0), (40.0, 4.000_01), (47.0, 4.0), (47.0, 4.001), (47.0, 8.0)] {
        let e = offset_faces(&cone_notched_down_to(floor), &[Vec3::new(0.0, 0.0, 50.0)], d).unwrap_err().to_string();
        assert!(
            e.ends_with("the face would move past where it meets the face beside it; keep the distance below 4 mm in magnitude"),
            "floor {floor}, {d}: {e}"
        );
    }
    let off = box_solid(Vec3::new(-30.0, -35.0, -5.0), Vec3::new(30.0, -5.0, 55.0)).unwrap();
    let half = boolean(&notched_cone(), &off, BoolOp::Cut).unwrap().unwrap();
    let e = offset_faces(&half, &[Vec3::new(0.0, 0.0, 50.0)], 18.0).unwrap_err().to_string();
    assert!(
        e.ends_with("the face would move past where it meets the face beside it; keep the distance below 4 mm in magnitude"),
        "cut off at y = -5, 18: {e}"
    );
}

/// The cone of `height`, r(z) = 25 - 0.3 z, less round notches of (axis, radius, floor) down through
/// its top and less a box `off`.
fn cone_cut(height: f64, notches: &[(Vec2, f64, f64)], off: Option<(Vec3, Vec3)>) -> Body {
    let outer = Loop2::polygon(&[Vec2::ZERO, Vec2::new(25.0, 0.0), Vec2::new(25.0 - 0.3 * height, height), Vec2::new(0.0, height)]);
    let side = Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z };
    let mut body = revolve(&side, &[Region2 { outer, holes: Vec::new() }], Vec2::ZERO, Vec2::Y, TAU).unwrap().remove(0);
    for &(at, r, floor) in notches {
        let tool = cylinder(Vec3::new(at.x, at.y, floor), Vec3::Z, r, height - floor).unwrap();
        body = boolean(&body, &tool, BoolOp::Cut).unwrap().unwrap();
    }
    let Some((low, high)) = off else { return body };
    boolean(&body, &box_solid(low, high).unwrap(), BoolOp::Cut).unwrap().unwrap()
}

/// The cone with a flat 5 mm from its axis and the notch across from it, on each of the four sides: the
/// raised part is the taller one cut the same way. But for the flat at x = 5 the cone's side is two
/// faces, split at its seam, and with the flat at x = -5 the split runs through the notch.
#[test]
fn a_cone_cut_off_on_any_side_rises_past_its_rim_notch() {
    let (low, high) = (Vec3::new(-60.0, -60.0, -5.0), Vec3::new(60.0, 60.0, 100.0));
    for (notch, off) in [
        (Vec2::new(-10.0, 0.0), (Vec3::new(5.0, low.y, low.z), high)),
        (Vec2::new(0.0, -10.0), (Vec3::new(low.x, 5.0, low.z), high)),
        (Vec2::new(10.0, 0.0), (low, Vec3::new(-5.0, high.y, high.z))),
        (Vec2::new(0.0, 10.0), (low, Vec3::new(high.x, -5.0, high.z))),
    ] {
        let notches = [(notch, 1.2, 40.0)];
        let part = cone_cut(50.0, &notches, Some(off));
        for d in [8.0, 15.0] {
            let body = offset_faces(&part, &[Vec3::new(0.0, 0.0, 50.0)], d).unwrap_or_else(|e| panic!("{notch:?} {d}: {e}"));
            let want = measure(&cone_cut(50.0 + d, &notches, Some(off))).unwrap().volume;
            let got = measure(&body).unwrap().volume;
            assert!((got - want).abs() < 1e-5, "{notch:?} {d}: {got}, want {want}");
        }
        let e = offset_faces(&part, &[Vec3::new(0.0, 0.0, 50.0)], 18.0).unwrap_err().to_string();
        assert!(e.ends_with("keep the distance below 4 mm in magnitude"), "{notch:?} 18: {e}");
    }
}

/// Where one notch has left the raised rim and the body still does not come out, the refusal names the
/// height at which it left, as before notches were closed. Two notches 10.24 from the axis, the
/// second's floor cut by the side: the first leaves at (25 - (10.24 - 1.2)) / 0.3 = 53.2. And a notch
/// that a flat at x = 0.13 cuts into, with one 10.4 out and r 0.5: (25 - 9.9) / 0.3 = 50.333.
#[test]
fn a_cone_top_past_one_of_two_notches_names_the_first() {
    let polar = |angle: f64, r: f64| {
        let a = angle.to_radians();
        Vec2::new(r * cad_geom::det::cos(a), r * cad_geom::det::sin(a))
    };
    let shallow = cone_cut(50.0, &[(polar(161.27, 10.24), 1.2, 44.0), (polar(273.9, 10.24), 2.0, 44.0)], None);
    let flat = (Vec3::new(0.13, -60.0, -5.0), Vec3::new(60.0, 60.0, 100.0));
    let cut_into = cone_cut(50.0, &[(polar(276.97, 9.21), 1.2, 44.0), (polar(170.09, 10.4), 0.5, 40.0)], Some(flat));
    for (part, d, room) in [(shallow, 5.0, "3.2"), (cut_into, 16.0, "0.333333")] {
        let e = offset_faces(&part, &[Vec3::new(-5.0, 0.0, 50.0)], d).unwrap_err().to_string();
        let want = format!("the face would move past where it meets the face beside it; keep the distance below {room} mm in magnitude");
        assert!(e.ends_with(&want), "{d}: {e}");
    }
}
