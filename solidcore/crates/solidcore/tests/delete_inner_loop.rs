//! `SmFace::DeleteInnerLoop` (`topology::face::p1::delete_inner_loop`): a planar face
//! with three square holes (`SmApiCreatePlanarFaces`) loses its holes one by one; its
//! area grows by each hole's area up to the outer rectangle's, the B-rep checks clean
//! after every step and the deleted loops' edges, vertices and uses are gone. The outer
//! loop and a loop already deleted are refused with `SM_ERR`, and an attribute on a
//! hole edge goes with the edge while one on an outer edge stays.
//!
//! `delete_inner_loop_keeping_shared_edges` (not upstream, tangency-labs/solidcraft#34054): with
//! a square patch sewn into the 2 x 2 hole, the plain delete is refused (the hole's edges are
//! the patch's too) and the keeping delete gives the plate the hole's area back while the patch
//! keeps the four edges, lamina now; on a hole no other face uses it deletes as the plain one.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers

use solidcore::curve::curve::Curve;
use solidcore::geom::attribute::{Attribute, Behavior};
use solidcore::mass::integrator::properties::face_area;
use solidcore::primitive::api_curves::create_line_segment;
use solidcore::primitive::api_trim_ops::create_planar_faces;
use solidcore::topology::brep::p3;
use solidcore::topology::brep::p4::stitch_faces;
use solidcore::topology::brep::validation::{check_brep, CheckLevel};
use solidcore::topology::edge;
use solidcore::topology::face::p1::{
    delete_inner_loop_keeping_shared_edges_with_kernel_callbacks,
    delete_inner_loop_with_kernel_callbacks,
};
use solidcore::topology::face::p2 as fp2;
use solidcore::topology::{Brep, EdgeId, FaceId, LoopId};
use solidcore::{EntityRef, Kernel, SolidError, Vec3};

/// The closed polygon through `points` as line segments.
fn polygon(points: &[(f64, f64)]) -> Vec<Curve> {
    (0..points.len())
        .map(|i| {
            let (x0, y0) = points[i];
            let (x1, y1) = points[(i + 1) % points.len()];
            Curve::from(
                create_line_segment(Vec3::new(x0, y0, 0.0), Vec3::new(x1, y1, 0.0)).unwrap(),
            )
        })
        .collect()
}

fn square(x: f64, y: f64, s: f64) -> Vec<Curve> {
    polygon(&[(x, y), (x + s, y), (x + s, y + s), (x, y + s)])
}

/// A 10 x 6 plate with holes of areas 1, 4 and 2.25.
fn plate(k: &mut Kernel) -> Brep {
    let mut curves = polygon(&[(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)]);
    curves.extend(square(1.0, 1.0, 1.0));
    curves.extend(square(3.0, 2.0, 2.0));
    curves.extend(square(7.0, 3.0, 1.5));
    create_planar_faces(k, &curves).unwrap()
}

fn only_face(b: &Brep) -> FaceId {
    let faces = b.face_list();
    assert_eq!(faces.len(), 1);
    faces[0]
}

fn area(k: &Kernel, b: &mut Brep, f: FaceId) -> f64 {
    face_area(k, b, f, 1e-9).unwrap()
}

fn assert_clean(k: &mut Kernel, b: &mut Brep) {
    let c = check_brep(k, b, CheckLevel::Level2).unwrap();
    assert_eq!(c.failure_count(), 0, "{:?}", c.lines());
    assert!(c.is_valid());
}

fn is_sm_err(r: &Result<(), SolidError>) -> bool {
    r.as_ref()
        .is_err_and(|e| solidcore::error::upstream_status(e) == Some(solidcore::error::SM_ERR))
}

/// The (loops, loop uses, edges, edge uses, vertices, vertex uses) records alive.
fn counts(b: &Brep) -> [usize; 6] {
    [
        b.loops().len(),
        b.loopuses().len(),
        b.edges().len(),
        b.edgeuses().len(),
        b.vertices().len(),
        b.vertexuses().len(),
    ]
}

#[test]
fn deleting_every_hole_gives_the_outer_area_and_a_clean_brep() {
    let mut k = Kernel::default();
    let mut b = plate(&mut k);
    let f = only_face(&b);
    assert_clean(&mut k, &mut b);
    let loops = fp2::loops(&b, f, false, None).unwrap();
    assert_eq!(loops.len(), 4);
    // (the arenas also hold the records CreateFacesWithCurves left unlinked: compare
    // what each deletion removes)
    let start = counts(&b);
    assert_eq!([start[2], start[3], start[4]], [16, 32, 16]);
    let outer = loops[0];
    let holes: Vec<LoopId> = loops[1..].to_vec();

    let mut expected = 60.0 - 1.0 - 4.0 - 2.25;
    let a = area(&k, &mut b, f);
    assert!((a - expected).abs() < 1e-6, "{a} vs {expected}");

    // the hole areas by loop: find each hole's area from the area gained
    let mut gained = Vec::new();
    for (i, &l) in holes.iter().enumerate() {
        delete_inner_loop_with_kernel_callbacks(&mut k, &mut b, f, l).unwrap();
        let after = area(&k, &mut b, f);
        assert!(
            after > expected,
            "area {after} did not grow from {expected}"
        );
        gained.push(after - expected);
        expected = after;
        assert_clean(&mut k, &mut b);
        let left = 3 - i;
        assert_eq!(fp2::loops(&b, f, false, None).unwrap().len(), left);
        let gone = 3 - left + 1;
        let now = counts(&b);
        let removed: Vec<usize> = start.iter().zip(now).map(|(s, n)| s - n).collect();
        assert_eq!(
            removed,
            vec![gone, 2 * gone, 4 * gone, 8 * gone, 4 * gone, 8 * gone]
        );
    }
    gained.sort_by(f64::total_cmp);
    for (g, h) in gained.iter().zip([1.0, 2.25, 4.0]) {
        assert!((g - h).abs() < 1e-6, "gained {g} for a hole of {h}");
    }
    let a = area(&k, &mut b, f);
    assert!((a - 60.0).abs() < 1e-6, "{a}");
    assert_eq!(fp2::loops(&b, f, false, None).unwrap(), vec![outer]);
}

#[test]
fn the_outer_loop_and_a_deleted_loop_are_refused() {
    let mut k = Kernel::default();
    let mut b = plate(&mut k);
    let f = only_face(&b);
    let loops = fp2::loops(&b, f, false, None).unwrap();
    let before = counts(&b);
    // Outer loop?
    let r = delete_inner_loop_with_kernel_callbacks(&mut k, &mut b, f, loops[0]);
    assert!(is_sm_err(&r), "{r:?}");
    assert_eq!(counts(&b), before);
    delete_inner_loop_with_kernel_callbacks(&mut k, &mut b, f, loops[2]).unwrap();
    // One of our loops? (no longer)
    let r = delete_inner_loop_with_kernel_callbacks(&mut k, &mut b, f, loops[2]);
    assert!(is_sm_err(&r), "{r:?}");
    assert_clean(&mut k, &mut b);
}

#[test]
fn a_hole_edge_takes_its_attribute_with_it() {
    let mut k = Kernel::default();
    let mut b = plate(&mut k);
    let f = only_face(&b);
    let loops = fp2::loops(&b, f, false, None).unwrap();
    let outer_edge = solidcore::topology::loopuse::loop_edges(&b, loops[0]).unwrap()[0].unwrap();
    let hole_edge = solidcore::topology::loopuse::loop_edges(&b, loops[1]).unwrap()[0].unwrap();
    b.add_attribute(
        EntityRef::Edge(outer_edge),
        Attribute::new(20001, Behavior::Copy),
    )
    .unwrap();
    b.add_attribute(
        EntityRef::Edge(hole_edge),
        Attribute::new(20002, Behavior::Copy),
    )
    .unwrap();
    b.add_attribute(EntityRef::Face(f), Attribute::new(20003, Behavior::Copy))
        .unwrap();
    delete_inner_loop_with_kernel_callbacks(&mut k, &mut b, f, loops[1]).unwrap();
    assert!(b.edge(hole_edge).is_err());
    assert!(b
        .find_attribute(EntityRef::Edge(outer_edge), 20001)
        .is_some());
    assert!(b.find_attribute(EntityRef::Face(f), 20003).is_some());
    assert!(b
        .find_attribute(EntityRef::Edge(hole_edge), 20002)
        .is_none());
}

/// [`plate`] with a 2 x 2 square patch (a face of its own) sewn into its 2 x 2 hole at (3, 2):
/// one B-rep of two faces, the hole's four edges used by both. The plate, the patch and the
/// hole's loop.
fn plate_with_patch(k: &mut Kernel) -> (Brep, FaceId, FaceId, LoopId) {
    let mut b = plate(k);
    let mut patch = create_planar_faces(k, &square(3.0, 2.0, 2.0)).unwrap();
    let serial = p3::notify_serial(&mut k.context, &mut patch).unwrap();
    let source_key = move |e| p3::topology_ref(serial, e);
    let merged = &patch;
    p3::with_kernel_callbacks(k, &mut b, |k, b, env| {
        p3::merge_brep(k, env, b, merged, &source_key, None, None, true)
    })
    .unwrap();
    stitch_faces(k, &mut b, 1e-6, None, false).unwrap();
    b.refresh_cached_topology();
    let faces = b.face_list();
    assert_eq!(faces.len(), 2);
    let n_loops = |f| fp2::loops(&b, f, false, None).unwrap().len();
    let (plate_face, patch_face) = if n_loops(faces[0]) == 4 {
        (faces[0], faces[1])
    } else {
        (faces[1], faces[0])
    };
    assert_eq!((n_loops(plate_face), n_loops(patch_face)), (4, 1));
    let shared: Vec<LoopId> = fp2::loops(&b, plate_face, false, None)
        .unwrap()
        .into_iter()
        .filter(|&l| {
            !hole_edges(&b, l)
                .iter()
                .all(|&e| edge::is_lamina(&b, e).unwrap())
        })
        .collect();
    assert_eq!(shared.len(), 1, "the sewn hole");
    assert!(
        hole_edges(&b, shared[0])
            .iter()
            .all(|&e| !edge::is_lamina(&b, e).unwrap()),
        "every edge of the hole is the patch's too"
    );
    (b, plate_face, patch_face, shared[0])
}

fn hole_edges(b: &Brep, l: LoopId) -> Vec<EdgeId> {
    solidcore::topology::loopuse::loop_edges(b, l)
        .unwrap()
        .into_iter()
        .map(Option::unwrap)
        .collect()
}

/// The plain delete refuses the sewn hole (`SM_ERR`, nothing changed); the keeping delete
/// removes the plate's loop, its two loop uses and their 8 edge uses and 8 vertex uses, and
/// no edge or vertex: the plate's area is 60 - 1 - 2.25 = 56.75 (the 2 x 2 hole's 4 back),
/// the patch keeps its 4 and the four edges, each used by the patch alone now (lamina).
#[test]
fn a_sewn_hole_goes_and_the_patch_keeps_its_edges() {
    let mut k = Kernel::default();
    let (mut b, plate_face, patch_face, hole) = plate_with_patch(&mut k);
    let edges = hole_edges(&b, hole);
    let before = counts(&b);
    let a = area(&k, &mut b, plate_face);
    assert!((a - (60.0 - 1.0 - 4.0 - 2.25)).abs() < 1e-6, "{a}");

    let r = delete_inner_loop_with_kernel_callbacks(&mut k, &mut b, plate_face, hole);
    assert!(is_sm_err(&r), "{r:?}");
    assert_eq!(counts(&b), before);

    delete_inner_loop_keeping_shared_edges_with_kernel_callbacks(&mut k, &mut b, plate_face, hole)
        .unwrap();
    let removed: Vec<usize> = before.iter().zip(counts(&b)).map(|(s, n)| s - n).collect();
    assert_eq!(removed, vec![1, 2, 0, 8, 0, 8]);
    assert_eq!(fp2::loops(&b, plate_face, false, None).unwrap().len(), 3);
    let a = area(&k, &mut b, plate_face);
    assert!((a - 56.75).abs() < 1e-6, "{a}");
    let a = area(&k, &mut b, patch_face);
    assert!((a - 4.0).abs() < 1e-6, "{a}");
    for e in edges {
        assert!(
            edge::is_lamina(&b, e).unwrap(),
            "{e:?} is the patch's alone"
        );
    }
    assert_eq!(
        hole_edges(&b, fp2::loops(&b, patch_face, false, None).unwrap()[0]).len(),
        4
    );
}

/// On a hole no other face uses, the keeping delete removes what the plain one does: the
/// loop, 2 loop uses, 4 edges, 8 edge uses, 4 vertices and 8 vertex uses, and the plate gains
/// that hole's area (the lamina holes are 1 x 1 and 1.5 x 1.5: 1 or 2.25).
#[test]
fn a_lamina_hole_goes_as_with_the_plain_delete() {
    let mut k = Kernel::default();
    let (mut b, plate_face, _, sewn) = plate_with_patch(&mut k);
    let lamina = fp2::loops(&b, plate_face, false, None).unwrap()[1..]
        .iter()
        .copied()
        .find(|&l| l != sewn)
        .unwrap();
    let before = counts(&b);
    let a0 = area(&k, &mut b, plate_face);
    delete_inner_loop_keeping_shared_edges_with_kernel_callbacks(
        &mut k, &mut b, plate_face, lamina,
    )
    .unwrap();
    let removed: Vec<usize> = before.iter().zip(counts(&b)).map(|(s, n)| s - n).collect();
    assert_eq!(removed, vec![1, 2, 4, 8, 4, 8]);
    let gained = area(&k, &mut b, plate_face) - a0;
    assert!(
        (gained - 1.0).abs() < 1e-6 || (gained - 2.25).abs() < 1e-6,
        "gained {gained}: the 1 x 1 or the 1.5 x 1.5 hole"
    );
}
