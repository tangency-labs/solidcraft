//! [`ContactMeshes`]: the contact tests of many pairs answer as [`Body::meets`] does, each body
//! meshed once for the pairs it is in and let go after the last.

use super::*;
use crate::{BoolOp, boolean, box_solid, cylinder};

/// A 60 × 40 × 5 plate with a Ø6.6 hole, and around it: a Ø6 pin through the hole (clear), a
/// cube on the plate (touching), a cube 0.02 mm above it (clear, but close enough to be meshed),
/// a cube sunk into it, and a cube far off.
fn bodies() -> Vec<Body> {
    let hole = cylinder(Vec3::new(30.0, 20.0, -1.0), Vec3::Z, 3.3, 7.0).unwrap();
    let plate = boolean(&box_solid(Vec3::ZERO, Vec3::new(60.0, 40.0, 5.0)).unwrap(), &hole, BoolOp::Cut).unwrap().unwrap();
    vec![
        plate,
        cylinder(Vec3::new(30.0, 20.0, -4.0), Vec3::Z, 3.0, 13.0).unwrap(),
        box_solid(Vec3::new(0.0, 0.0, 5.0), Vec3::new(10.0, 10.0, 15.0)).unwrap(),
        box_solid(Vec3::new(12.0, 0.0, 5.02), Vec3::new(22.0, 10.0, 15.02)).unwrap(),
        box_solid(Vec3::new(50.0, 30.0, -2.0), Vec3::new(60.0, 40.0, 8.0)).unwrap(),
        box_solid(Vec3::new(200.0, 0.0, 0.0), Vec3::new(210.0, 10.0, 10.0)).unwrap(),
    ]
}

/// Every pair answers as `Body::meets` answers it; the plate, in five pairs at its own chord, is
/// kept from its first pair to its last and let go then, and each cube's mesh after its one pair.
#[test]
fn contact_meshes_answer_as_meets_and_mesh_each_body_once() {
    let bodies = bodies();
    let pairs = [(0, 1), (0, 2), (0, 3), (0, 4), (0, 5), (2, 3)];
    let contact = ContactMeshes::new(bodies.iter().collect(), &pairs);
    let mut answers = Vec::new();
    for (k, &(i, j)) in pairs.iter().enumerate() {
        let (a, b) = (bodies.get(i).unwrap(), bodies.get(j).unwrap());
        let got = contact.meets(i, j).unwrap();
        assert_eq!(got, a.meets(b).unwrap(), "pair {i} {j}");
        answers.push(got);
        // The plate stays kept until its last pair (0, 5), which meshes nothing; no other mesh does.
        assert_eq!(contact.kept(), usize::from(k < 4), "after pair {i} {j}");
    }
    assert_eq!(answers, [false, true, false, true, false, false]);
}

/// A pair skipped lets its meshes go as a pair tested does.
#[test]
fn a_skipped_pair_lets_its_meshes_go() {
    let bodies = bodies();
    let contact = ContactMeshes::new(bodies.iter().collect(), &[(0, 2), (0, 4)]);
    assert!(contact.meets(0, 2).unwrap());
    assert_eq!(contact.kept(), 1);
    contact.skip(0, 4);
    assert_eq!(contact.kept(), 0);
    // A pair not listed is tested all the same, its meshes not kept.
    assert!(contact.meets(0, 4).unwrap());
    assert_eq!(contact.kept(), 0);
}
