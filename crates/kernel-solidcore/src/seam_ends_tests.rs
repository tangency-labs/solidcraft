//! A seam that ends partway along a surface's edge, set apart, blended and rejoined
//! ([`crate::seam_ends_set_apart`], [`crate::seam_ends_rejoined`]).
use crate::*;
use cad_geom::plane_geom::PlaneGeom;
use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};
use std::f64::consts::PI;

fn rect(plane: &Plane, u0: f64, v0: f64, u1: f64, v1: f64) -> Body {
    let outer = Loop2::polygon(&[Vec2::new(u0, v0), Vec2::new(u1, v0), Vec2::new(u1, v1), Vec2::new(u0, v1)]);
    patch_region(plane, &Region2 { outer, holes: vec![] }).unwrap()
}

/// A wall in the plane y = 0 (x `x0..x1`, z 0..10) sewn to a floor at z = 0 (x `f0..f1`, y 0..30).
fn wall_on_floor(x0: f64, x1: f64, f0: f64, f1: f64) -> Body {
    let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
    let xy = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y).unwrap();
    stitch(&[&rect(&xz, x0, 0.0, x1, 10.0), &rect(&xy, f0, 0.0, f1, 30.0)], 0.0).unwrap()
}

fn area(b: &Body) -> f64 {
    measure(b).unwrap().area
}

/// The seam of `sewn` (along y = 0, through x = 10) rounded with radius 2 by setting its ends
/// apart: the rejoined body, which SMLib refuses to round as it is.
fn rounded(sewn: &Body) -> Body {
    let picks = [Vec3::new(10.0, 0.0, 0.0)];
    assert!(fillet_removing(sewn, &picks, 2.0, FilletTurn::Mitre).is_err(), "the seam rounds as it is");
    let apart = seam_ends_set_apart(sewn).unwrap().expect("a face runs on past the seam's end");
    let (blended, _) = fillet_removing(&apart.kept, &picks, 2.0, FilletTurn::Mitre).unwrap();
    seam_ends_rejoined(&apart, &blended).unwrap()
}

/// One surface body of three faces (the wall, the round and the floor), `want` in area, which
/// comes apart into the wall and floor each with the round between ([`rounded_parts`]).
fn three_faces(b: &Body, want: f64) {
    assert!(b.is_surface());
    assert_eq!(b.shell_count(), 1);
    assert_eq!(b.face_count(), 3);
    assert!((area(b) - want).abs() < 1e-6 * want, "{} vs {want}", area(b));
    let (wall, rounds) = rounded_parts(b, Vec3::new(10.0, 0.0, 6.0), Vec3::new(10.0, 10.0, 0.0)).unwrap();
    assert_eq!(wall.face_count(), 1);
    assert_eq!(rounds.len(), 1);
    assert!((area(&rounds[0]) - 20.0 * PI).abs() < 1e-6, "{}", area(&rounds[0]));
}

/// A wall (x 0..20) on a floor running on past both its ends (x -5..30): the round of radius 2,
/// a quarter cylinder 20 long (20 pi), ends square at x = 0 and x = 20, the wall keeps 20 x 8
/// above it and the floor its 35 x 30 less the 20 x 2 strip the round stands on, in one face.
#[test]
fn a_wall_ending_inside_its_floor_is_rounded_to_its_ends() {
    let b = rounded(&wall_on_floor(0.0, 20.0, -5.0, 30.0));
    three_faces(&b, 160.0 + 1010.0 + 20.0 * PI);
}

/// The floor running on past one end only (x 0..30): 20 x 8 of wall, 30 x 30 less 20 x 2 of
/// floor.
#[test]
fn a_floor_running_on_past_one_end_of_the_wall_is_rounded() {
    let b = rounded(&wall_on_floor(0.0, 20.0, 0.0, 30.0));
    three_faces(&b, 160.0 + 860.0 + 20.0 * PI);
}

/// The wall running on past the floor's ends instead (wall x -5..30, floor x 0..20): the wall
/// keeps its 35 x 10 less the 20 x 2 strip under the round, the floor 20 x 28.
#[test]
fn a_wall_running_on_past_its_floor_is_rounded() {
    let b = rounded(&wall_on_floor(-5.0, 30.0, 0.0, 20.0));
    three_faces(&b, 310.0 + 560.0 + 20.0 * PI);
}

/// A floor that ends where the wall does has nothing to set apart.
#[test]
fn a_seam_ending_on_open_edges_has_nothing_to_set_apart() {
    assert!(seam_ends_set_apart(&wall_on_floor(0.0, 20.0, 0.0, 20.0)).unwrap().is_none());
}
