//! The tests of `topology::brep::sheet` that build sweeps: they run above it, in `solidcore-sweep`.

use crate::curve::curve::Curve;
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::primitive::api_curves::create_arc;
use crate::primitive::api_curves::create_line_segment;
use crate::sweep::api_surfaces::create_skin_primitive;
use crate::topology::brep::p1::faces;
use crate::topology::brep::sheet::merged_faces;
use crate::topology::brep::sheet::Merged;
use crate::topology::Brep;
use crate::topology::EdgeId;

/// The flat arch: the line from (10, 0) to (0, 0) and the half circle about (5, 5) of
/// radius 5 from (10, 5) over (5, 10) to (0, 5) (two quadratic spans at a double knot),
/// skinned in the plane z = 0.
fn flat_arch(k: &mut Kernel) -> Brep {
    let line = Curve::from(
        create_line_segment(Point3::new(10.0, 0.0, 0.0), Point3::new(0.0, 0.0, 0.0)).unwrap(),
    );
    let arc = Curve::from(create_arc(Point3::new(5.0, 5.0, 0.0), 5.0, 0.0, 180.0).unwrap());
    create_skin_primitive(k, &[1, 1], &[Some(&line), Some(&arc)], 1, false)
        .unwrap()
        .brep
}

/// The edge of `b` through `p`.
fn edge_through(k: &Kernel, b: &Brep, p: [f64; 3]) -> EdgeId {
    let p = Point3::new(p[0], p[1], p[2]);
    crate::topology::brep::p1::edges(b, None)
        .unwrap()
        .into_iter()
        .find(|&e| {
            crate::query::api_queries::edge_closest_point(k, b, e, p)
                .is_ok_and(|c| c.closest.distance < 1e-9)
        })
        .unwrap_or_else(|| panic!("no edge through {p:?}"))
}

fn mapped(m: &Merged, e: EdgeId) -> Option<EdgeId> {
    m.edges.iter().find(|(o, _)| *o == e).unwrap().1
}

#[test]
fn the_flat_arch_merges_into_one_face_its_halves_into_one_edge() {
    let mut k = Kernel::default();
    let b = flat_arch(&mut k);
    // the skin split the wall at the arc's double knot: two faces, their seam x = 5
    assert_eq!(b.face_list().len(), 2);
    let d = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    let halves = [
        edge_through(&k, &b, [5.0 + d, 5.0 + d, 0.0]),
        edge_through(&k, &b, [5.0 - d, 5.0 + d, 0.0]),
    ];
    let bottom = [
        edge_through(&k, &b, [7.5, 0.0, 0.0]),
        edge_through(&k, &b, [2.5, 0.0, 0.0]),
    ];
    let seam = edge_through(&k, &b, [5.0, 5.0, 0.0]);
    assert_ne!(halves[0], halves[1]);
    let (faces_before, edges_before) = (b.face_list().to_vec(), b.edge_list().to_vec());

    let m = merged_faces(&mut k, &b).unwrap();
    // one face of four edges: the bottom, the two sides and the arc
    let faces = faces(&m.brep, None).unwrap();
    assert_eq!(faces.len(), 1);
    assert_eq!(
        crate::topology::brep::p1::edges(&m.brep, None)
            .unwrap()
            .len(),
        4
    );
    // both half arcs are one edge now, and so are both halves of the bottom
    let arc = mapped(&m, halves[0]);
    assert!(arc.is_some());
    assert_eq!(mapped(&m, halves[1]), arc);
    let line = mapped(&m, bottom[0]);
    assert!(line.is_some() && line != arc);
    assert_eq!(mapped(&m, bottom[1]), line);
    // the seam is gone
    assert_eq!(mapped(&m, seam), None);
    // both faces are the merged face
    assert_eq!(m.faces.len(), 2);
    assert!(m.faces.iter().all(|&(_, f)| f == faces[0]));
    // every edge of the sheet is mapped, and the sheet is unchanged
    assert_eq!(m.edges.len(), edges_before.len());
    assert_eq!(b.face_list(), faces_before.as_slice());
    assert_eq!(b.edge_list(), edges_before.as_slice());
}
