//! Tests for [`super`]: the line helpers, and the wall around a hole measured in a body that
//! answers from a table. The plate is the 60 x 30 x 10 mm one the application's kernel tests cut
//! holes in (x 0 to 60, y 0 to 30, z 0 to 10); every number is worked out by hand from it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::{HoleBody, HoleLigament, Near, Piece, behind, coaxial, distance_along, hole_ligament, on_line, parallel};

/// One face of the table body.
#[derive(Clone, Copy, Default)]
struct Face {
    /// The cylinder or cone it is, if it is one.
    piece: Option<Piece>,
    /// The plane's unit normal, if it is a plane.
    plane: Option<[f64; 3]>,
    /// The nearest points between the hole and this face.
    foot: Option<Near>,
    /// The outward normal at the foot.
    outward: Option<[f64; 3]>,
}

/// A body whose faces answer from a table: the nearest of the other faces' feet is the closest
/// pair, a point is on a face when it is the face's foot, and `outside` says where the air is.
struct Table {
    faces: Vec<Face>,
    outside: fn([f64; 3]) -> bool,
}

impl HoleBody for Table {
    type Error = ();

    fn face_count(&self) -> usize {
        self.faces.len()
    }

    fn piece(&self, face: usize) -> Option<Piece> {
        self.faces.get(face).and_then(|f| f.piece)
    }

    fn plane_normal(&self, face: usize) -> Option<[f64; 3]> {
        self.faces.get(face).and_then(|f| f.plane)
    }

    fn closest(&self, _hole: &[usize], others: &[usize]) -> Result<Option<Near>, ()> {
        Ok(others.iter().filter_map(|o| self.faces.get(*o).and_then(|f| f.foot)).min_by(|a, b| a.distance.total_cmp(&b.distance)))
    }

    fn distance_to_face(&self, at: [f64; 3], face: usize) -> Option<f64> {
        let foot = self.faces.get(face)?.foot?;
        let d = [at[0] - foot.to[0], at[1] - foot.to[1], at[2] - foot.to[2]];
        Some((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt())
    }

    fn outward(&self, face: usize, _at: [f64; 3]) -> Option<[f64; 3]> {
        self.faces.get(face)?.outward
    }

    fn is_outside(&self, at: [f64; 3]) -> bool {
        (self.outside)(at)
    }
}

/// Where the plate's air is: past its ends and sides.
fn outside_plate(p: [f64; 3]) -> bool {
    !(0.0..=60.0).contains(&p[0]) || !(0.0..=30.0).contains(&p[1]) || !(0.0..=10.0).contains(&p[2])
}

/// A vertical hole's cylinder or cone face: about the vertical line through (`x`, 15), from `z0`
/// to `z1`.
fn bore(x: f64, radius: f64, z0: f64, z1: f64, cylinder: bool) -> Face {
    let piece = Piece { axis_point: [x, 15.0, 0.0], axis: [0.0, 0.0, 1.0], radius, start: z0, end: z1, internal: true, cylinder };
    Face { piece: Some(piece), ..Face::default() }
}

/// A plane square to the axis, its foot `d` mm from the hole.
fn floor(d: f64) -> Face {
    let foot = Near { distance: d, from: [8.0, 15.0, 4.0], to: [8.0, 15.0, 4.0 - d] };
    Face { plane: Some([0.0, 0.0, 1.0]), foot: Some(foot), ..Face::default() }
}

/// A wall at the end of the plate the hole's nearest point looks at, `d` mm away along -x, its
/// normal pointing away from the plate.
fn end_wall(d: f64) -> Face {
    let foot = Near { distance: d, from: [d, 15.0, 5.0], to: [0.0, 15.0, 5.0] };
    Face { plane: Some([-1.0, 0.0, 0.0]), foot: Some(foot), outward: Some([-1.0, 0.0, 0.0]), piece: None }
}

/// The hole's own query: its origin on the plate's top, axis up, 2 mm of reach, any radius.
fn ask(body: &Table, x: f64, max_radius: f64) -> Option<HoleLigament> {
    hole_ligament(body, 60.0, [x, 15.0, 10.0], [0.0, 0.0, 1.0], 2.0, max_radius).unwrap()
}

/// A through hole 8 mm from the end of the plate: 8 - 3.2 to the end; the top and bottom do not
/// count, however near the table puts them.
#[test]
fn a_through_hole_has_the_wall_to_the_end() {
    let body = Table { faces: vec![bore(8.0, 3.2, 0.0, 10.0, true), floor(0.5), floor(0.5), end_wall(4.8)], outside: outside_plate };
    let hole = ask(&body, 8.0, 100.0).expect("a hole");
    assert!((hole.radius - 3.2).abs() < 1e-9 && hole.gap.abs() < 1e-9, "{hole:?}");
    assert_eq!(hole.faces, vec![0]);
    let near = hole.nearest.expect("a wall");
    assert!((near.distance - 4.8).abs() < 1e-6 && near.face == Some(3), "{near:?}");
    assert_eq!(hole.dropped, 0);
    // No hole about another line.
    assert!(ask(&body, 30.0, 100.0).is_none());
}

/// A counterbore and its bore are one hole, whose narrowest cylinder gives the radius; the wall
/// is the nearer one, and the floor is not a wall.
#[test]
fn a_counterbore_is_one_hole_measured_from_its_wider_wall() {
    let body =
        Table { faces: vec![bore(8.0, 3.2, 0.0, 4.0, true), bore(8.0, 5.5, 4.0, 10.0, true), floor(1.0), end_wall(2.5)], outside: outside_plate };
    let hole = ask(&body, 8.0, 100.0).expect("a hole");
    assert_eq!(hole.faces, vec![0, 1]);
    assert!((hole.radius - 3.2).abs() < 1e-9, "{hole:?}");
    assert!((hole.nearest.expect("a wall").distance - 2.5).abs() < 1e-9);
}

/// A hole of cones only has radius 0; a cone joins the cylinder it runs on from.
#[test]
fn a_countersink_joins_its_bore_and_a_cone_alone_has_no_radius() {
    let body = Table { faces: vec![bore(8.0, 3.2, 0.0, 6.0, true), bore(8.0, 6.0, 6.0, 10.0, false), end_wall(2.0)], outside: outside_plate };
    let hole = ask(&body, 8.0, 100.0).expect("a hole");
    assert_eq!(hole.faces, vec![0, 1]);
    assert!((hole.radius - 3.2).abs() < 1e-9, "{hole:?}");
    let cone = Table { faces: vec![bore(8.0, 6.0, 0.0, 10.0, false), end_wall(2.0)], outside: outside_plate };
    assert!(ask(&cone, 8.0, 100.0).expect("a hole").radius.abs() < 1e-12);
}

/// A bore wider than `max_radius` on the same axis is not the hole; with room for it, it is, and
/// joins the narrow one.
#[test]
fn a_wider_bore_on_the_axis_is_not_the_hole() {
    let body = Table { faces: vec![bore(30.0, 3.2, 0.0, 4.0, true), bore(30.0, 12.0, 4.0, 10.0, true)], outside: outside_plate };
    let narrow = hole_ligament(&body, 60.0, [30.0, 15.0, 4.0], [0.0, 0.0, 1.0], 2.0, 5.0).unwrap().expect("a hole");
    assert_eq!(narrow.faces, vec![0]);
    assert!((narrow.radius - 3.2).abs() < 1e-9, "{narrow:?}");
    let wide = hole_ligament(&body, 60.0, [30.0, 15.0, 4.0], [0.0, 0.0, 1.0], 2.0, 100.0).unwrap().expect("a hole");
    assert_eq!(wide.faces, vec![0, 1]);
}

/// A hole the origin is further from along the axis than `reach` is not found; a hole whose axis
/// runs the other way round still is, and its stretch is read against the axis.
#[test]
fn reach_and_the_sense_of_the_axis_decide_which_hole_is_found() {
    let up = Table { faces: vec![bore(8.0, 3.2, 0.0, 10.0, true)], outside: outside_plate };
    // From 5 mm above the top the hole's nearest end is 5 away: out of reach 2, within 6.
    let at = [8.0, 15.0, 15.0];
    assert!(hole_ligament(&up, 60.0, at, [0.0, 0.0, 1.0], 2.0, 100.0).unwrap().is_none());
    let found = hole_ligament(&up, 60.0, at, [0.0, 0.0, 1.0], 6.0, 100.0).unwrap().expect("a hole");
    assert!((found.gap - 5.0).abs() < 1e-9, "{found:?}");
    // The same line taken downwards: the stretch is 0 to -10 from the axis point, so from 5 mm
    // below the bottom, along down, the gap is 5 again.
    let below = [8.0, 15.0, -5.0];
    let down = hole_ligament(&up, 60.0, below, [0.0, 0.0, -1.0], 6.0, 100.0).unwrap().expect("a hole");
    assert!((down.gap - 5.0).abs() < 1e-9, "{down:?}");
    // A slanted axis finds none: the hole's cylinder lies off that line.
    let slanted = [0.6, 0.0, 0.8];
    assert!(hole_ligament(&up, 60.0, [8.0, 15.0, 10.0], slanted, 6.0, 100.0).unwrap().is_none());
}

/// A hole that breaks out of the end of the plate has no wall: a touch stands whatever lies past
/// it.
#[test]
fn a_hole_that_breaks_out_of_a_side_has_a_wall_of_zero() {
    let body = Table { faces: vec![bore(2.0, 3.2, 0.0, 10.0, true), end_wall(0.0)], outside: |_| false };
    let near = ask(&body, 2.0, 100.0).expect("a hole").nearest.expect("a wall");
    assert!(near.distance.abs() < 1e-12 && near.face == Some(1), "{near:?}");
}

/// A riser joined to the plate 0.8 mm from the hole's rim is no wall: nothing but air lies
/// between them. Its near face looks at the hole and is dropped; its far face meets the plate top
/// in a concave foot, where the point just past it is on the boundary, not outside, so it is
/// dropped too; the wall is to the side, 15 - 3.2 = 11.8.
#[test]
fn a_wall_rising_beside_the_hole_is_not_a_thin_wall() {
    let wall = |d: f64, to: [f64; 3], normal: [f64; 3]| {
        let foot = Near { distance: d, from: [43.2, 15.0, 10.0], to };
        Face { foot: Some(foot), outward: Some(normal), ..Face::default() }
    };
    let side = |y: f64, normal: [f64; 3]| {
        let foot = Near { distance: 11.8, from: [40.0, 15.0 + normal[1] * 3.2, 5.0], to: [40.0, y, 5.0] };
        Face { foot: Some(foot), outward: Some(normal), ..Face::default() }
    };
    let body = Table {
        faces: vec![
            bore(40.0, 3.2, 0.0, 10.0, true),
            wall(0.8, [44.0, 15.0, 10.0], [-1.0, 0.0, 0.0]),
            wall(4.8, [48.0, 15.0, 10.0], [1.0, 0.0, 0.0]),
            side(0.0, [0.0, -1.0, 0.0]),
            side(30.0, [0.0, 1.0, 0.0]),
        ],
        outside: outside_plate,
    };
    let hole = ask(&body, 40.0, 100.0).expect("a hole");
    let near = hole.nearest.expect("a wall");
    assert!((near.distance - 11.8).abs() < 1e-9 && near.face == Some(3), "{near:?}");
    assert_eq!(hole.dropped, 2);
}

/// When every face has open air behind it nothing is a wall, and the faces set aside are counted;
/// a body with no other face has nothing to measure to.
#[test]
fn a_hole_with_only_open_air_around_it_has_no_wall() {
    let foot = Near { distance: 2.0, from: [0.0, 0.0, 5.0], to: [2.0, 0.0, 5.0] };
    let facing = Face { foot: Some(foot), outward: Some([-1.0, 0.0, 0.0]), ..Face::default() };
    let body = Table { faces: vec![bore(8.0, 3.2, 0.0, 10.0, true), facing, facing], outside: outside_plate };
    let hole = ask(&body, 8.0, 100.0).expect("a hole");
    assert!(hole.nearest.is_none());
    assert_eq!(hole.dropped, 2);
    let alone = Table { faces: vec![bore(8.0, 3.2, 0.0, 10.0, true)], outside: outside_plate };
    let hole = ask(&alone, 8.0, 100.0).expect("a hole");
    assert!(hole.nearest.is_none() && hole.dropped == 0, "{hole:?}");
}

/// Two axes are parallel either way round within the tolerance, and no further.
#[test]
fn axes_are_parallel_either_way_round_within_the_tolerance() {
    let z = [0.0, 0.0, 1.0];
    assert!(parallel(z, z, 1e-6));
    assert!(parallel([0.0, 0.0, -1.0], z, 1e-6));
    assert!(parallel([5e-7, 0.0, 1.0], z, 1e-6));
    assert!(!parallel([2e-6, 0.0, 1.0], z, 1e-6));
    assert!(!parallel([1.0, 0.0, 0.0], z, 1e-6));
}

/// The distance along an axis is signed, and a longer axis scales it.
#[test]
fn the_distance_along_an_axis_is_signed_and_ignores_the_sideways_offset() {
    let o = [1.0, 2.0, 3.0];
    assert!((distance_along(o, [0.0, 0.0, 1.0], [9.0, 9.0, 7.0]) - 4.0).abs() < 1e-12);
    assert!((distance_along(o, [0.0, 0.0, 1.0], [1.0, 2.0, 0.0]) + 3.0).abs() < 1e-12);
    assert!((distance_along(o, [0.0, 0.0, 2.0], [1.0, 2.0, 4.0]) - 2.0).abs() < 1e-12);
}

/// A point is on a line within the tolerance, on either side of the origin.
#[test]
fn a_point_is_on_the_line_within_the_tolerance() {
    let (o, z) = ([1.0, 2.0, 3.0], [0.0, 0.0, 1.0]);
    assert!(on_line(o, z, [1.0, 2.0, 50.0], 1e-3));
    assert!(on_line(o, z, [1.0005, 2.0, -50.0], 1e-3));
    assert!(!on_line(o, z, [1.002, 2.0, 3.0], 1e-3));
    // A slanted line: the point at the same height off the line is not on it.
    let s = [0.6, 0.0, 0.8];
    assert!(on_line(o, s, [4.0, 2.0, 7.0], 1e-3));
    assert!(!on_line(o, s, [4.0, 2.0, 7.1], 1e-3));
}

/// A part is coaxial when its axis agrees either way round and it sits on the line; a part is
/// behind when it is at or behind the origin along the axis, with the tolerance's slack.
#[test]
fn coaxial_needs_both_the_direction_and_the_line_and_behind_is_the_tools_way() {
    let (o, z) = ([0.0, 0.0, 10.0], [0.0, 0.0, 1.0]);
    assert!(coaxial(o, z, [0.0, 0.0, 4.0], [0.0, 0.0, -1.0], 1e-6, 1e-3));
    assert!(!coaxial(o, z, [0.5, 0.0, 4.0], z, 1e-6, 1e-3));
    assert!(!coaxial(o, z, [0.0, 0.0, 4.0], [1.0, 0.0, 0.0], 1e-6, 1e-3));
    assert!(behind(o, z, [3.0, 0.0, 4.0], 1e-3));
    assert!(behind(o, z, [0.0, 0.0, 10.0005], 1e-3));
    assert!(!behind(o, z, [0.0, 0.0, 11.0], 1e-3));
}

#[test]
fn out_of_tolerance_face_past_max_named_is_not_misidentified() {
    use super::MAX_NAMED;

    let far = Face { foot: Some(Near { distance: 50.0, from: [99.0, 15.0, 5.0], to: [99.0, 15.0, 5.0] }), ..Face::default() };
    let mut faces = vec![bore(8.0, 3.2, 0.0, 10.0, true)];
    faces.resize(MAX_NAMED + 1, far);
    faces.push(end_wall(4.8));
    let body = Table { faces, outside: outside_plate };
    let near = ask(&body, 8.0, 100.0).expect("a hole").nearest.expect("a wall");
    assert!((near.distance - 4.8).abs() < 1e-9, "{near:?}");
    assert_eq!(near.face, None, "far candidate inside MAX_NAMED must not be named as owning near.to");
}

#[test]
fn narrow_neighbor_bore_on_large_plate_is_kept() {
    // On a 10 m plate (size = 10_000), a 0.5 mm wide neighboring bore 0.8 mm away must not be
    // stepped over by a size-scaled probe into the solid material beyond x = 44.5.
    fn outside_narrow_bore(p: [f64; 3]) -> bool {
        (p[0] > 44.0 && p[0] < 44.5) || p[0] < 0.0 || p[0] > 10_000.0 || !(0.0..=30.0).contains(&p[1]) || !(0.0..=10.0).contains(&p[2])
    }
    let neighbor = Face {
        foot: Some(Near { distance: 0.8, from: [43.2, 15.0, 5.0], to: [44.0, 15.0, 5.0] }),
        outward: Some([1.0, 0.0, 0.0]),
        ..Face::default()
    };
    let side = Face {
        foot: Some(Near { distance: 11.8, from: [40.0, 18.2, 5.0], to: [40.0, 30.0, 5.0] }),
        outward: Some([0.0, 1.0, 0.0]),
        ..Face::default()
    };
    let body = Table { faces: vec![bore(40.0, 3.2, 0.0, 10.0, true), neighbor, side], outside: outside_narrow_bore };
    let hole = hole_ligament(&body, 10_000.0, [40.0, 15.0, 10.0], [0.0, 0.0, 1.0], 2.0, 100.0).unwrap().expect("a hole");
    let near = hole.nearest.expect("a wall");
    assert!((near.distance - 0.8).abs() < 1e-9 && near.face == Some(1), "must keep 0.8 mm bore instead of dropping it: {hole:?}");
}

#[test]
fn wide_body_tolerance_steps_probe_past_boundary_zone() {
    struct WideBody<'a>(&'a Table, f64);
    impl HoleBody for WideBody<'_> {
        type Error = ();
        fn face_count(&self) -> usize {
            self.0.face_count()
        }
        fn piece(&self, face: usize) -> Option<Piece> {
            self.0.piece(face)
        }
        fn plane_normal(&self, face: usize) -> Option<[f64; 3]> {
            self.0.plane_normal(face)
        }
        fn closest(&self, hole: &[usize], others: &[usize]) -> Result<Option<Near>, ()> {
            self.0.closest(hole, others)
        }
        fn distance_to_face(&self, at: [f64; 3], face: usize) -> Option<f64> {
            self.0.distance_to_face(at, face)
        }
        fn outward(&self, face: usize, at: [f64; 3]) -> Option<[f64; 3]> {
            self.0.outward(face, at)
        }
        fn is_outside(&self, at: [f64; 3]) -> bool {
            self.0.is_outside(at)
        }
        fn tolerance(&self) -> f64 {
            self.1
        }
    }
    // Simulate a wide STEP uncertainty (zone = 0.05 mm at x = 0): points within 0.05 mm of the
    // outer wall classify as "on the boundary" (`is_outside == false`), so a <= 0.01 mm probe
    // would stay inside the zone and falsely drop the true end wall.
    fn outside_past_zone(p: [f64; 3]) -> bool {
        p[0] < -0.05 || p[0] > 60.0 || !(0.0..=30.0).contains(&p[1]) || !(0.0..=10.0).contains(&p[2])
    }
    let table = Table { faces: vec![bore(8.0, 3.2, 0.0, 10.0, true), end_wall(4.8)], outside: outside_past_zone };
    let body = WideBody(&table, 0.05);
    let hole = hole_ligament(&body, 60.0, [8.0, 15.0, 10.0], [0.0, 0.0, 1.0], 2.0, 100.0).unwrap().expect("a hole");
    let near = hole.nearest.expect("wide body tolerance must step probe past boundary zone");
    assert!((near.distance - 4.8).abs() < 1e-9 && near.face == Some(1), "{hole:?}");
}
