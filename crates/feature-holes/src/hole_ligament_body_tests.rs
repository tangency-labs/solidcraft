//! Exact B-rep tests for [`super::hole_ligament`].

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use cad_values::Vec3;
use solidcraft_kernel::{Body, BoolOp, boolean, box_solid, cylinder};

use super::hole_ligament;

/// A 60 x 30 x 10 plate, x 0 to 60, y 0 to 30, z 0 to 10.
fn plate() -> Body {
    box_solid(Vec3::ZERO, Vec3::new(60.0, 30.0, 10.0)).unwrap()
}

/// `body` with a cylinder about the vertical line through (`x`, 15), from `z` up, cut out of it.
fn cut(body: &Body, x: f64, z: f64, radius: f64, height: f64) -> Body {
    let tool = cylinder(Vec3::new(x, 15.0, z), Vec3::Z, radius, height).unwrap();
    boolean(body, &tool, BoolOp::Cut).unwrap().unwrap()
}

fn wall(body: &Body, x: f64) -> f64 {
    let hole = hole_ligament(body, Vec3::new(x, 15.0, 10.0), Vec3::Z, 2.0, 100.0).unwrap().expect("a hole");
    hole.nearest.expect("a wall").distance
}

/// A through hole 8 mm from the end of the plate: 8 - 3.2 to the end; the top and bottom do not count.
#[test]
fn a_through_hole_has_the_wall_to_the_end() {
    let body = cut(&plate(), 8.0, -1.0, 3.2, 12.0);
    let hole = hole_ligament(&body, Vec3::new(8.0, 15.0, 10.0), Vec3::Z, 2.0, 100.0).unwrap().expect("a hole");
    assert!((hole.radius - 3.2).abs() < 1e-9 && hole.gap.abs() < 1e-9, "{hole:?}");
    let near = hole.nearest.expect("a wall");
    assert!((near.distance - 4.8).abs() < 1e-6 && near.face.is_some(), "{near:?}");
    // No hole about another line.
    assert!(hole_ligament(&body, Vec3::new(30.0, 15.0, 10.0), Vec3::Z, 2.0, 100.0).unwrap().is_none());
}

/// A counterbore's wider wall is the nearer one; its floor is not a wall.
#[test]
fn a_counterbore_is_measured_from_its_wider_wall() {
    let body = cut(&cut(&plate(), 8.0, -1.0, 3.2, 12.0), 8.0, 4.0, 5.5, 7.0);
    assert!((wall(&body, 8.0) - 2.5).abs() < 1e-6);
}

/// The floor under a blind hole is not its wall.
#[test]
fn a_blind_hole_with_a_thin_floor_has_the_wall_to_the_side() {
    let body = cut(&plate(), 40.0, 2.0, 3.2, 9.0);
    assert!((wall(&body, 40.0) - 11.8).abs() < 1e-6);
}

/// A hole that breaks out of the end of the plate has no wall.
#[test]
fn a_hole_that_breaks_out_of_a_side_has_no_wall() {
    let body = cut(&plate(), 2.0, -1.0, 3.2, 12.0);
    assert!(wall(&body, 2.0) < 1e-6);
}

/// A riser joined to the plate 0.8 mm from the hole's rim is no wall: nothing but air lies
/// between them. The plate's hole is at x = 40 (rim at 43.2), the riser stands x 44 to 48,
/// z 10 to 20, across the plate's width. Its near face, 0.8 away, looks at the hole and is
/// dropped. Its far face, 4.8 away, meets the plate top in a concave foot at (48, 15, 10),
/// where the plate runs on to x = 60: the point just past it is on the boundary, not outside,
/// so it is dropped too. The wall is to the sides, 15 - 3.2 = 11.8 (the end is 16.8 away).
#[test]
fn a_wall_rising_beside_the_hole_is_not_a_thin_wall() {
    let body = cut(&plate(), 40.0, -1.0, 3.2, 12.0);
    let riser = box_solid(Vec3::new(44.0, 0.0, 10.0), Vec3::new(48.0, 30.0, 20.0)).unwrap();
    let body = boolean(&body, &riser, BoolOp::Union).unwrap().unwrap();
    let hole = hole_ligament(&body, Vec3::new(40.0, 15.0, 10.0), Vec3::Z, 2.0, 100.0).unwrap().expect("a hole");
    let near = hole.nearest.expect("a wall");
    assert!((near.distance - 11.8).abs() < 1e-6, "{near:?}");
}

/// A bore wider than `max_radius` on the same axis is not the hole.
#[test]
fn a_wider_bore_on_the_axis_is_not_the_hole() {
    let body = cut(&cut(&plate(), 30.0, 4.0, 12.0, 7.0), 30.0, -1.0, 3.2, 12.0);
    let narrow = hole_ligament(&body, Vec3::new(30.0, 15.0, 4.0), Vec3::Z, 2.0, 5.0).unwrap().expect("a hole");
    assert!((narrow.radius - 3.2).abs() < 1e-9, "{narrow:?}");
    let wide = hole_ligament(&body, Vec3::new(30.0, 15.0, 4.0), Vec3::Z, 2.0, 100.0).unwrap().expect("a hole");
    assert!(wide.faces.len() > narrow.faces.len(), "{wide:?} {narrow:?}");
}
