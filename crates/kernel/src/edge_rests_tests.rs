use solidcraft_values::Vec3;

use super::rounds_left_on_edges;
use crate::{Body, BoolOp, boolean, box_solid, fillet};

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

/// A base 14 wide, 20 deep and 10 high with a wall on it to z = 30 over x 0…10, so a ledge 4 wide at
/// the wall's foot, its foot edge rounded at `radius`.
fn wall_on_a_ledge(radius: f64) -> Body {
    let base = box_solid(v(0.0, 0.0, 0.0), v(14.0, 20.0, 10.0)).unwrap();
    let wall = box_solid(v(0.0, 0.0, 10.0), v(10.0, 20.0, 30.0)).unwrap();
    let step = boolean(&base, &wall, BoolOp::Union).unwrap().unwrap();
    fillet(&step, &[v(10.0, 10.0, 10.0)], radius).unwrap()
}

/// The face of the ball of radius 6: its centre is 6 off the wall and 6 from the ledge's far edge
/// (14, 10), at x = 16 and z = 10 + √(36 − 4), so its round's middle is on the line from there to
/// between the two feet.
fn round_of(b: &Body) -> usize {
    let rounds: Vec<usize> = (0..b.face_count())
        .filter(|&f| matches!(crate::face_surface(b, f), Some(crate::FaceSurface::Cylinder { radius, .. }) if (radius - 6.0).abs() < 1e-6))
        .collect();
    assert_eq!(rounds.len(), 1, "{rounds:?}");
    rounds[0]
}

/// A round of 6 at the foot of a wall with a ledge of 4 rests on the ledge's far edge. It is left
/// behind by a move of the wall, and of the face past that edge, which holds it. The far faces and
/// the ends the round runs out at leave it as it was.
#[test]
fn a_round_that_rests_on_an_edge_is_left_by_the_wall_and_by_the_face_past_the_edge() {
    let b = wall_on_a_ledge(6.0);
    let round = round_of(&b);
    let left = |at: Vec3| rounds_left_on_edges(&b, &[at], None).unwrap();
    let past = crate::offset_backend::picked(&b, &[v(14.0, 10.0, 5.0)]).unwrap()[0];
    assert_eq!(left(v(10.0, 10.0, 25.0)), [(round, None)], "the wall");
    assert_eq!(left(v(14.0, 10.0, 5.0)), [(round, Some(past))], "the face past the edge");
    for far in [v(5.0, 10.0, 30.0), v(0.0, 10.0, 15.0), v(5.0, 10.0, 0.0), v(5.0, 0.0, 15.0), v(5.0, 20.0, 15.0)] {
        assert!(left(far).is_empty(), "{far:?}: {:?}", left(far));
    }
}

/// The face past the edge turned about the edge itself, or slid along itself, still holds it; moved
/// off it, or turned about another line, it does not.
#[test]
fn a_move_that_leaves_the_edge_on_the_face_leaves_no_round_behind() {
    let b = wall_on_a_ledge(6.0);
    let side = v(14.0, 10.0, 5.0);
    let (o, y) = (v(14.0, 0.0, 10.0), Vec3::Y);
    let left = |motion| rounds_left_on_edges(&b, &[side], Some(motion)).unwrap().len();
    assert_eq!(left((v(0.0, 1.0, 2.0), o, y, 0.0)), 0, "slid along itself");
    assert_eq!(left((Vec3::ZERO, o, y, 0.2)), 0, "turned about the edge");
    assert_eq!(left((v(1.0, 0.0, 0.0), o, y, 0.0)), 1, "moved out");
    assert_eq!(left((Vec3::ZERO, v(14.0, 0.0, 0.0), y, 0.2)), 1, "turned about its foot");
}

/// A round of 2 lies on the wall and on the ledge, tangent to both: no move leaves it behind that the
/// kernel does not know of.
#[test]
fn a_round_between_two_faces_rests_on_no_edge() {
    let b = wall_on_a_ledge(2.0);
    for at in [v(10.0, 10.0, 25.0), v(13.0, 10.0, 10.0), v(14.0, 10.0, 5.0)] {
        assert!(rounds_left_on_edges(&b, &[at], None).unwrap().is_empty(), "{at:?}");
    }
}
