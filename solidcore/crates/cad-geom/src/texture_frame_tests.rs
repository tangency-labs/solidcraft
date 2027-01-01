//! Expected values are written down by hand from right triangles, never read from the code.

use super::*;

fn near(a: Vec3, b: Vec3) -> bool {
    (a - b).len() < 1e-12
}

const Z: Vec3 = Vec3::Z;

/// The diagonal of a 30 x 40 rectangle is 50 long: its unit direction is (0.6, 0.8).
#[test]
fn a_side_runs_along_a_diagonal_with_its_own_lengths() {
    let f = TextureFrame::new(
        Vec3::new(1.0, 2.0, 3.0),
        Z,
        Vec3::new(30.0, 40.0, 0.0),
        0.0,
        [10.0, 20.0],
        false,
    )
    .unwrap();
    assert!(near(f.u, Vec3::new(6.0, 8.0, 0.0)));
    assert!(near(f.v, Vec3::new(-16.0, 12.0, 0.0)));
    assert!(near(f.normal().unwrap(), Z));
    assert!((f.repeat()[0] - 10.0).abs() < 1e-12 && (f.repeat()[1] - 20.0).abs() < 1e-12);
    assert!(near(
        f.corners()[2],
        Vec3::new(1.0 + 6.0 - 16.0, 2.0 + 8.0 + 12.0, 3.0)
    ));
    // A repeat of 15 along U ends at 15 x (0.6, 0.8) from the origin.
    let [along_u, along_v] = f.repeat_walls().unwrap();
    assert!(near(along_u.at(15.0), Vec3::new(10.0, 14.0, 3.0)));
    assert!(near(along_v.at(20.0), f.origin + f.v));
}

#[test]
fn a_mirrored_pattern_keeps_its_plane_and_u_and_reverses_v() {
    let at =
        |mirrored| TextureFrame::new(Vec3::ZERO, Z, Vec3::X, 0.3, [10.0, 20.0], mirrored).unwrap();
    let (plain, mirrored) = (at(false), at(true));
    assert!(near(plain.u, mirrored.u) && near(plain.v, -mirrored.v));
    assert!(near(mirrored.normal().unwrap(), Z));
    assert!((mirrored.turn_from(Vec3::X).unwrap() - 0.3).abs() < 1e-12);
}

#[test]
fn a_turn_is_anticlockwise_seen_from_the_normal() {
    let quarter = std::f64::consts::FRAC_PI_2;
    let above = TextureFrame::new(Vec3::ZERO, Z, Vec3::X, quarter, [2.0, 1.0], false).unwrap();
    assert!(near(above.u, Vec3::Y * 2.0));
    let below = TextureFrame::new(Vec3::ZERO, -Z, Vec3::X, quarter, [2.0, 1.0], false).unwrap();
    assert!(near(below.u, Vec3::Y * -2.0));
}

/// An edge rising out of the plane is laid into it: (3, 4, 12) runs along (3, 4, 0) there.
#[test]
fn a_sloping_direction_is_laid_into_the_plane() {
    assert!(near(
        in_plane(Vec3::new(3.0, 4.0, 12.0), Z * 5.0).unwrap(),
        Vec3::new(0.6, 0.8, 0.0)
    ));
    assert!(near(
        dropped_onto(Vec3::new(3.0, 4.0, 12.0), Vec3::new(9.0, 9.0, 2.0), Z * 5.0).unwrap(),
        Vec3::new(3.0, 4.0, 2.0)
    ));
}

#[test]
fn degenerate_input_is_refused_with_its_reason() {
    assert_eq!(in_plane(Z, Z), Err(FrameRefusal::SquareToPlane));
    assert_eq!(in_plane(Vec3::ZERO, Z), Err(FrameRefusal::NoDirection));
    assert_eq!(in_plane(Vec3::X, Vec3::ZERO), Err(FrameRefusal::NoPlane));
    assert_eq!(
        in_plane(Vec3::new(f64::NAN, 0.0, 0.0), Z),
        Err(FrameRefusal::NotFinite)
    );
    let lay = |repeat| TextureFrame::new(Vec3::ZERO, Z, Vec3::X, 0.0, repeat, false);
    for bad in [0.0, -1.0, 5e-4, 2e6, f64::NAN, f64::INFINITY] {
        assert_eq!(lay([bad, 1.0]), Err(FrameRefusal::Repeat));
        assert_eq!(lay([1.0, bad]), Err(FrameRefusal::Repeat));
    }
}

#[test]
fn a_new_plane_keeps_the_side_that_still_runs_in_it() {
    let f = TextureFrame::new(Vec3::ZERO, Z, Vec3::X, 0.0, [10.0, 20.0], false).unwrap();
    assert!(near(f.along_in(Vec3::Y).unwrap(), Vec3::X));
    assert!(near(f.along_in(Vec3::X).unwrap(), Vec3::Y));
}
