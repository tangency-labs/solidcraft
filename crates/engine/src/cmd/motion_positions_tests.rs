//! `positions` against the search for each occurrence's world that it used to make.
use solidcraft_doc::joints::{self, PlacedPose};
use solidcraft_doc::{Document, IDENTITY, Mat, Occurrence};

use super::positions;
use crate::Session;

fn occurrence(id: u64, component: u64, parent: u64, x: f64) -> Occurrence {
    let mut transform: Mat = IDENTITY;
    transform[0][0] = 1.0 + x / 7.0;
    transform[0][3] = x;
    transform[1][2] = x * 0.1;
    Occurrence {
        id,
        component,
        parent,
        name: format!("part{id}"),
        transform,
        base_transform: None,
        grounded: false,
        bom_type: None,
        expressed_moves: Vec::new(),
    }
}

fn bits(m: &Mat) -> Vec<u64> {
    m.iter().flatten().map(|x| x.to_bits()).collect()
}

/// Three levels, the second component placed twice and one id used twice.
fn design() -> Document {
    Document {
        occurrences: vec![
            occurrence(1, 1, 0, 10.0),
            occurrence(2, 2, 1, 3.3),
            occurrence(3, 2, 1, 5.1),
            occurrence(4, 4, 2, 0.7),
            occurrence(4, 5, 2, 9.9),
            occurrence(6, 6, 77, 2.2),
        ],
        ..Document::default()
    }
}

fn same_as_old(doc: Document) {
    let s = Session::new(doc);
    let got = positions(&s);
    let old: Vec<(String, Mat)> = s.doc.occurrences.iter().map(|o| (o.name.clone(), joints::occurrence_world(&s.doc, o.id))).collect();
    assert!(got.len() >= old.len());
    for ((name, world), (was_name, was)) in got.iter().zip(&old) {
        assert_eq!((name, bits(world)), (was_name, bits(was)));
    }
}

#[test]
fn positions_are_where_each_occurrence_is_as_before() {
    same_as_old(design());
    // With a flexible occurrence's copy posed, which `positions` lists after the occurrences.
    let mut doc = design();
    doc.assembly.poses = vec![PlacedPose { occurrence: 2, through: Vec::new(), inner: 4, transform: occurrence(0, 0, 0, 4.4).transform }];
    doc.assembly.order_poses();
    same_as_old(doc);
}
