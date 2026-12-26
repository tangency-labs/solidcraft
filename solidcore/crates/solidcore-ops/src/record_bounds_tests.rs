//! [`super`]: a box proved from a record holds the exact box of the body the record builds.

use super::*;
use crate::body::{make_box, make_cone, make_cylinder, make_sphere, make_torus};
use crate::Body;

fn exact(body: &Body) -> Aabb3 {
    let (lo, hi) = body.bounds().unwrap();
    Aabb3 {
        min: v3(lo),
        max: v3(hi),
    }
}

fn holds(outer: &Aabb3, inner: &Aabb3) -> bool {
    outer.contains(inner.min) && outer.contains(inner.max)
}

/// A turn about z that is no quarter turn (cosine 0.6, sine 0.8), then a move off the origin.
const TURN: Matrix = [
    [0.6, 0.8, 0.0, 0.0],
    [-0.8, 0.6, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [100.0, -50.0, 30.0, 1.0],
];

#[test]
fn a_records_box_holds_the_exact_one_and_is_near_it() {
    let parts = [
        ("box", make_box([-10.0, -5.0, 0.0], [20.0, 10.0, 4.0])),
        ("cylinder", make_cylinder([1.0, 2.0, 3.0], 3.0, 7.0)),
        ("cone", make_cone([0.0, 1.0, -2.0], 5.0, 2.0, 6.0)),
        ("sphere", make_sphere([-4.0, 1.0, 2.0], 5.0)),
        ("torus", make_torus([3.0, -2.0, 1.0], 8.0, 2.0)),
    ];
    for (name, part) in parts {
        let part = part.unwrap();
        let (record, _) = part.to_record().unwrap();
        let measured = exact(&part);
        let proved = enclosing_bounds(&record).unwrap_or_else(|| panic!("{name}: no box"));
        assert!(holds(&proved, &measured), "{name}: {proved:?} {measured:?}");
        assert!(
            proved.diagonal() <= 1.5 * measured.diagonal() + 1.0,
            "{name}: {proved:?} {measured:?}"
        );
        // Placed: from its record alone, and from its part's exact box.
        part.transform(&TURN).unwrap();
        let placed = exact(&part);
        for known in [None, Some(measured)] {
            let b = placed_enclosing_bounds(&record, known, &TURN).unwrap();
            assert!(holds(&b, &placed), "{name} placed: {b:?} {placed:?}");
        }
    }
}

#[test]
fn a_record_that_is_not_bounded_by_its_numbers_gives_no_box() {
    let (record, _) = make_box([0.0; 3], [1.0; 3]).unwrap().to_record().unwrap();
    let mut broken = record.clone();
    broken.vertices[0].point[0] = f64::NAN;
    assert_eq!(enclosing_bounds(&broken), None, "a point that is no number");
    let mut unproved = record.clone();
    unproved.edges[0].interval = [0.0, f64::INFINITY];
    assert_eq!(enclosing_bounds(&unproved), None, "an edge with no end");
    let empty = Brep {
        vertices: Vec::new(),
        edges: Vec::new(),
        faces: Vec::new(),
        ..record
    };
    assert_eq!(enclosing_bounds(&empty), None, "nothing to hold");
    assert!(edge_bounds(&empty).is_some_and(|b| b.is_empty()));
}
