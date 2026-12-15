//! [`ContactMeshes`]: the contact tests of many pairs answer as [`Body::meets`] does, each body
//! queried from exact geometry without retaining meshes.

use super::*;
use crate::{BoolOp, boolean, box_solid, cylinder};

/// A 60 × 40 × 5 plate with a Ø6.6 hole, and around it: a Ø6 pin through the hole (clear), a
/// cube on the plate (touching), a cube 0.02 mm above it (clear, with a small gap),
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

/// Every pair answers as `Body::meets` answers it, without retaining display meshes.
#[test]
fn contact_pairs_answer_as_meets() {
    let bodies = bodies();
    let pairs = [(0, 1), (0, 2), (0, 3), (0, 4), (0, 5), (2, 3)];
    let contact = ContactMeshes::new(bodies.iter().collect(), &pairs);
    let mut answers = Vec::new();
    for &(i, j) in &pairs {
        let (a, b) = (bodies.get(i).unwrap(), bodies.get(j).unwrap());
        let got = contact.meets(i, j).unwrap();
        assert_eq!(got, a.meets(b).unwrap(), "pair {i} {j}");
        answers.push(got);
    }
    assert_eq!(answers, [false, true, false, true, false, false]);
}

/// Skipping a scheduled pair does not affect later exact queries.
#[test]
fn a_skipped_pair_does_not_affect_contact() {
    let bodies = bodies();
    let contact = ContactMeshes::new(bodies.iter().collect(), &[(0, 2), (0, 4)]);
    assert!(contact.meets(0, 2).unwrap());
    contact.skip(0, 4);
    // A pair not listed is tested all the same.
    assert!(contact.meets(0, 4).unwrap());
}

/// Two radius-5 balls with centre displacement (6, 8, 0) are tangent:
/// 6² + 8² = 100 = (5 + 5)². The exact contact answer is true.
/// Inscribed coarse reference meshes with no vertex along (3/5, 4/5, 0)
/// leave a gap at the tangent point; refining or rotating that tessellation
/// changes the triangle contact result, but must not change this answer.
#[test]
fn exact_tangent_balls_meet_without_reference_meshes() {
    let a = crate::sphere(Vec3::ZERO, 5.0).unwrap();
    let b = crate::sphere(Vec3::new(6.0, 8.0, 0.0), 5.0).unwrap();
    assert!(a.meets(&b).unwrap());
    assert_eq!(a.meets_each(&[b]).unwrap(), vec![true]);
}
