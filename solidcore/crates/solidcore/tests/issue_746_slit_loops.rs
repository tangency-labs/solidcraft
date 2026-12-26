//! tangency-labs/solidcore#746: solids touching along a line inside a face. A union
//! leaves that face an inner loop running along the contact line and back, each edge
//! used twice, which `SmTrimmingTools::CheckFace` rejects (upstream keeps it). A
//! volumetric Boolean removes the loop, keeps the edges on the other face and splits
//! the shells joined only through it. An isolated slit inside a merged face has no
//! other face to keep the edge.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers
use solidcore::boolean::api_brep::boolean_union;
use solidcore::math::Point3;
use solidcore::primitive::api_primitives::{create_box, create_cylinder};
use solidcore::topology::brep::p1;
use solidcore::topology::face::p2 as face2;
use solidcore::{Brep, Kernel};

/// A 10 cube at the origin united with an r 2.5 cylinder along Z standing beside it,
/// touching its x = 10 face along the line x = 10, y = 5, z in [2, 8].
fn touching_union() -> Brep {
    let mut k = Kernel::default();
    let cube = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 10.0, 10.0, 10.0).unwrap();
    let post = create_cylinder(&mut k, Point3::new(12.5, 5.0, 2.0), 2.5, 6.0).unwrap();
    boolean_union(&mut k, cube, post).unwrap()
}

/// The largest number of loops on one face.
fn most_loops(b: &Brep) -> usize {
    p1::faces(b, None)
        .unwrap()
        .into_iter()
        .map(|f| face2::loops(b, f, false, None).unwrap().len())
        .max()
        .unwrap()
}

/// The regions other than the infinite one.
fn solid_regions(b: &Brep) -> usize {
    p1::regions(b, None)
        .unwrap()
        .into_iter()
        .filter(|&r| Some(r) != b.infinite_region())
        .count()
}

#[test]
fn issue_746_slit_loop_removed_and_solids_split() {
    let b = touching_union();
    assert_eq!(most_loops(&b), 1, "no face keeps an inner loop");
    assert_eq!(solid_regions(&b), 2, "two solids touching along the line");
}

/// A dividing edge left inside a merged face has no neighbouring solid
/// to keep it. Removing it must leave the original box, including exactly
/// its eight corners and twelve edges.
#[test]
fn remove_an_isolated_slit_and_both_its_endpoints() {
    use solidcore::curve::curve::Curve;
    use solidcore::nurbs::b_spline_surface_n_lib::p2::OrientType;
    use solidcore::primitive::api_curves::create_line_segment;
    use solidcore::query::brep::BrepQuery;
    use solidcore::topology::brep::make_vertex_loop;
    use solidcore::topology::brep::p3::{edit_brep, remove_slit_loops_where_solids_touch};
    use solidcore::topology::brep::p5::{make_edge_in_face, EdgeInFace};
    use solidcore::EntityRef;

    let mut k = Kernel::default();
    let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
    let a = Point3::new(3.0, 5.0, 10.0);
    let z = Point3::new(7.0, 5.0, 10.0);
    let hit = BrepQuery::of_brep(&b)
        .point_3d_classify(&k, &mut b, a, 1e-6, true)
        .unwrap();
    let Some(EntityRef::Face(face)) = hit.object() else {
        panic!("expected the top face");
    };
    edit_brep(&mut k, &mut b, |k, b, scope| {
        let (_, start) = make_vertex_loop(b, face, a, OrientType::Opposite, scope.env)?;
        let (_, end) = make_vertex_loop(b, face, z, OrientType::Opposite, scope.env)?;
        let line = Curve::from(create_line_segment(a, z)?);
        let interval = line.natural_interval();
        make_edge_in_face(
            k,
            b,
            true,
            Some(face),
            Some(start),
            Some(end),
            line,
            None,
            interval,
            OrientType::Same,
            1e-6,
            &mut EdgeInFace::default(),
            Some(scope.env),
        )?;
        assert_eq!(most_loops(b), 2);
        assert!(remove_slit_loops_where_solids_touch(k, b, scope.env)?);
        Ok(())
    })
    .unwrap();
    assert_eq!(most_loops(&b), 1);
    assert_eq!(p1::edges(&b, None).unwrap().len(), 12);
    assert_eq!(p1::vertices(&b, None).unwrap().len(), 8);
    assert_eq!(solid_regions(&b), 1);
}
