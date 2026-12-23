//! A seam that ends partway along a surface's edge, set apart, blended and rejoined
//! ([`crate::seam_ends_set_apart`], [`crate::seam_ends_rejoined`]).
use crate::*;
use cad_geom::det::DetMath;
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

/// An arch (radius 5 about z = 1, y 2…8, both feet at z = 0) standing on a floor under it with a
/// corner missing (x 0…√24, y 5…8): the seam under the foot at x = −√24 runs the arch's whole
/// width, the one at x = √24 stops at y = 5, where the arch runs on. The cut there would part
/// the first seam too, so the arch is split between its feet first. Rounded by 0.5 inside, the
/// ball touches the arch at β = asin(1/9) below its axis and the floor at x = ±√20: the arch
/// keeps 30 (π + 2β) and, past y = 5, 5 (asin(1/5) − β) × 3; the rounds are 0.5 (π/2 − β) for
/// each of their 6 + 3 of length, and the floor keeps √20 × 6 + √20 × 3. Four faces, the arch one
/// of them again.
#[test]
fn an_arch_with_one_foot_running_on_past_its_seam_is_rounded_under_both() {
    let (s, beta) = (0.2_f64.det_asin(), (1.0_f64 / 9.0).det_asin());
    let (foot, rail) = (24.0_f64.sqrt(), 20.0_f64.sqrt());
    let xz = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Z).unwrap();
    let arc = vec![solidcore_record::Seg2::Arc { center: Vec2::new(0.0, 1.0), radius: 5.0, start: -s, sweep: PI + 2.0 * s }];
    let arch = extrude_sheet(&xz, &[arc], -8.0, -2.0).unwrap();
    let xy = Plane::new(Vec3::ZERO, Vec3::X, Vec3::Y).unwrap();
    let corners = [(-foot, 2.0), (foot, 2.0), (foot, 5.0), (0.0, 5.0), (0.0, 8.0), (-foot, 8.0)].map(|(x, y)| Vec2::new(x, y));
    let floor = patch_region(&xy, &Region2 { outer: Loop2::polygon(&corners), holes: vec![] }).unwrap();
    let sewn = stitch(&[&arch, &floor], 0.0).unwrap();
    let seams = sewn_seams(&sewn).unwrap();
    assert_eq!(seams.len(), 2, "{seams:?}");
    let picks: Vec<Vec3> = seams.concat().into_iter().map(|e| edge_middle(&sewn, e).unwrap().unwrap()).collect();
    let apart = seam_ends_set_apart(&sewn).unwrap().expect("the arch runs on past one seam's end");
    let (blended, _) = fillet_removing(&apart.kept, &picks, 0.5, FilletTurn::Mitre).unwrap();
    let b = seam_ends_rejoined(&apart, &blended).unwrap();
    assert!(b.is_surface() && b.shell_count() == 1);
    assert_eq!(b.face_count(), 4);
    let want = 30.0 * (PI + 2.0 * beta) + 15.0 * (s - beta) + 4.5 * (PI / 2.0 - beta) + 9.0 * rail;
    assert!((area(&b) - want).abs() < 1e-6 * want, "{} vs {want}", area(&b));
}

/// A floor that ends where the wall does has nothing to set apart.
#[test]
fn a_seam_ending_on_open_edges_has_nothing_to_set_apart() {
    assert!(seam_ends_set_apart(&wall_on_floor(0.0, 20.0, 0.0, 20.0)).unwrap().is_none());
}
