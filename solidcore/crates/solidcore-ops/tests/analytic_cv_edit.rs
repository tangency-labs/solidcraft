//! CV edits on a sphere, a torus and a tube (a cylinder's wall): the face is first made its
//! surface's exact NURBS form (the kernel's `editable_sheet`), a rational net; a moved CV keeps
//! its weight, every other CV and weight stays where it was, and the points that are one point
//! (a seam's twins, a pole's row) move together, so a closed surface comes back closed, with one
//! seam edge. A rational net is rebuilt to a non-rational one, kept within the kernel's
//! certified bound for a rational surface's refit.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::float_arithmetic
)]

use solidcore_ops::body::{make_cylinder, make_sphere, make_torus};
use solidcore_ops::surface_cvs::{
    control_net, edit_faces, move_cvs, move_net, rebuild, EdgeKind, EditLimits, FaceRebuild, Net,
    Picks,
};
use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
use solidcore_ops::Error;
use solidcore_record::brep::{Brep, Loop, Surface};

fn sphere() -> Brep {
    make_sphere([0.0, 0.0, 0.0], 5.0)
        .unwrap()
        .to_record()
        .unwrap()
        .0
}

fn torus() -> Brep {
    make_torus([0.0, 0.0, 0.0], 10.0, 3.0)
        .unwrap()
        .to_record()
        .unwrap()
        .0
}

/// A circle of radius 5 about z extruded 10 up, open: one face.
fn tube() -> Brep {
    let circle = Curve::Arc {
        center: [0.0, 0.0, 0.0],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: 5.0,
        start: 0.0,
        end: std::f64::consts::TAU,
    };
    extrude(
        &[circle],
        [0.0, 0.0, 1.0],
        10.0,
        0.0,
        DraftCorner::Curvature,
        false,
    )
    .unwrap()
    .to_record()
    .unwrap()
    .0
}

/// The edges the record's one face uses twice in its loop: its seams.
fn seams(r: &Brep) -> usize {
    let [face] = r.faces.as_slice() else {
        panic!("one face: {}", r.faces.len());
    };
    let [Loop::Edges { edges }] = face.loops.as_slice() else {
        panic!("one loop of edges: {:?}", face.loops);
    };
    let mut ids: Vec<u32> = edges.iter().map(|e| e.edge).collect();
    ids.sort_unstable();
    ids.windows(2).filter(|w| w[0] == w[1]).count()
}

fn near(a: [f64; 3], b: [f64; 3]) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() <= 1e-9)
}

fn at(net: &Net, (i, j): (usize, usize)) -> [f64; 3] {
    net.points[i * net.cols + j]
}

/// A seam's two twins: a tie of two points, past the net's corners.
fn seam_pair(net: &Net) -> Vec<(usize, usize)> {
    net.ties
        .iter()
        .find(|g| g.len() == 2 && g.iter().all(|&(i, j)| i != 0 || j != 0))
        .cloned()
        .unwrap_or_else(|| panic!("no seam pair in {:?}", net.ties))
}

/// Every point of `after` but those of `moved` is where it was in `before`, every weight
/// unchanged, and each of `moved` at `to`.
fn only_moved(before: &Net, after: &Net, moved: &[(usize, usize)], to: [f64; 3]) {
    assert_eq!((after.rows, after.cols), (before.rows, before.cols));
    assert_eq!(
        after
            .weights
            .iter()
            .map(|w| w.to_bits())
            .collect::<Vec<_>>(),
        before
            .weights
            .iter()
            .map(|w| w.to_bits())
            .collect::<Vec<_>>(),
        "the weights are kept"
    );
    for i in 0..before.rows {
        for j in 0..before.cols {
            let want = if moved.contains(&(i, j)) {
                to
            } else {
                at(before, (i, j))
            };
            assert!(
                near(at(after, (i, j)), want),
                "({i}, {j}) at {:?}, want {want:?}",
                at(after, (i, j))
            );
        }
    }
}

#[test]
fn a_spheres_net_is_its_exact_rational_form_with_its_poles_and_seam_tied() {
    let s = sphere();
    assert!(matches!(s.faces[0].surface, Surface::Sphere { .. }));
    let net = control_net(&s).unwrap();
    assert_eq!((net.rows, net.cols), (9, 5));
    assert_eq!(net.weights.len(), 45);
    let pole = |j: usize| (0..9).map(|i| (i, j)).collect::<Vec<_>>();
    assert!(net.ties.contains(&pole(0)), "{:?}", net.ties);
    assert!(net.ties.contains(&pole(4)), "{:?}", net.ties);
    assert!(net.ties.contains(&vec![(0, 2), (8, 2)]), "{:?}", net.ties);
}

#[test]
fn an_interior_cv_moves_alone_and_the_sphere_keeps_one_seam_edge() {
    let s = sphere();
    let before = control_net(&s).unwrap();
    let p = at(&before, (4, 2));
    let to = [p[0] * 1.2, p[1] * 1.2, p[2] + 0.5];
    let moved = move_cvs(&s, &[((4, 2), to)]).unwrap();
    assert!(matches!(
        moved.faces[0].surface,
        Surface::RationalSpline { .. }
    ));
    only_moved(&before, &control_net(&moved).unwrap(), &[(4, 2)], to);
    assert_eq!(seams(&moved), 1);
}

#[test]
fn a_seam_cv_moves_with_its_twin_and_the_tube_stays_closed() {
    let t = tube();
    assert_eq!(t.faces.len(), 1);
    let before = control_net(&t).unwrap();
    let pair = seam_pair(&before);
    let p = at(&before, pair[0]);
    let to = [p[0] + 1.0, p[1], p[2]];
    let moved = move_cvs(&t, &[(pair[0], to)]).unwrap();
    only_moved(&before, &control_net(&moved).unwrap(), &pair, to);
    assert_eq!(seams(&moved), 1);
}

#[test]
fn a_pole_moves_as_one() {
    let s = sphere();
    let before = control_net(&s).unwrap();
    let p = at(&before, (3, 4));
    let to = [p[0], p[1], p[2] + 2.0];
    let moved = move_cvs(&s, &[((3, 4), to)]).unwrap();
    let row: Vec<(usize, usize)> = (0..before.rows).map(|i| (i, 4)).collect();
    only_moved(&before, &control_net(&moved).unwrap(), &row, to);
    assert_eq!(seams(&moved), 1);
}

#[test]
fn a_torus_seam_pick_moves_its_twin_by_the_same_delta() {
    let t = torus();
    let before = control_net(&t).unwrap();
    let pair = seam_pair(&before);
    let p = at(&before, pair[0]);
    let moved = move_net(&t, &Picks::Cvs(vec![pair[0]]), [0.0, 0.0, 1.0], None).unwrap();
    only_moved(
        &before,
        &control_net(&moved).unwrap(),
        &pair,
        [p[0], p[1], p[2] + 1.0],
    );
    assert_eq!(seams(&moved), 2);
}

/// solidcraft#34063: the sphere's rational net (radius 5) rebuilt to four cubic spans each way
/// is a non-rational 7 × 7 net, kept within its certified bound. The refit is a least-squares fit
/// at the net's own parameters, and the bound compares the two at the same parameters: four
/// cubic spans round a circle of radius 5 written as four rational quarter arcs miss it by 0.073
/// mm (computed on its own, the same least squares in plain arithmetic), since the circle's second
/// derivative in the parameter jumps at the arcs' joins and a cubic spline's does not. A tolerance
/// of 0.5 mm holds the bound with room.
#[test]
fn a_rational_net_is_rebuilt_non_rational_within_its_bound() {
    let (made, bound) = rebuild(&sphere(), 3, 3, 4, 4, 0.5).unwrap();
    assert!(bound > 0.0 && bound <= 0.5, "{bound}");
    let net = control_net(&made).unwrap();
    assert!(net.weights.is_empty(), "a non-rational net");
    assert_eq!((net.rows, net.cols), (7, 7));
}

/// solidcraft#34063: the tube's wall as its exact rational net (a control point moved onto
/// itself, which makes the sheet its NURBS form: a circle of four rational quarter arcs, nine
/// points, carried straight up 10) rebuilt in place by `edit_faces` to eight cubic spans round and
/// its one straight span up. Each boundary circle (radius 5, z = 0 and z = 10) is a boundary row
/// of the refit, the fit of that boundary's samples alone: eight cubic spans miss a circle of
/// radius 5 by 0.0580 mm at the same parameters (computed on its own, the same least squares in
/// plain arithmetic), so the bound is at least that, and within the 0.5 mm asked. The face is a
/// polynomial spline after, its seam one edge and its two circles free.
#[test]
fn a_rational_wall_is_rebuilt_in_place_with_its_seam() {
    let t = tube();
    let p = at(&control_net(&t).unwrap(), (0, 0));
    let wall = move_cvs(&t, &[((0, 0), p)]).unwrap();
    assert!(matches!(
        wall.faces[0].surface,
        Surface::RationalSpline { .. }
    ));
    let net = control_net(&wall).unwrap();
    let (degree, spans) = if net.rows == 9 {
        ([3, 1], [8, 1])
    } else {
        assert_eq!(net.cols, 9, "four quarter arcs round: {net:?}");
        ([1, 3], [1, 8])
    };
    let limits = EditLimits {
        tolerance: 0.5,
        keep: None,
    };
    let (after, report) = edit_faces(
        &wall,
        &[FaceRebuild {
            face: 0,
            degree,
            spans,
        }],
        &limits,
    )
    .unwrap();
    let bound = report.faces[0].bound;
    assert!((0.0579..=0.5).contains(&bound), "{bound}");
    assert!(matches!(after.faces[0].surface, Surface::Spline { .. }));
    let count = |kind: EdgeKind| report.edges.iter().filter(|e| e.kind == kind).count();
    assert_eq!(
        (count(EdgeKind::Seam), count(EdgeKind::Free)),
        (1, 2),
        "{report:?}"
    );
}

#[test]
fn a_body_of_several_faces_is_refused() {
    let c = make_cylinder([0.0, 0.0, 0.0], 5.0, 10.0)
        .unwrap()
        .to_record()
        .unwrap()
        .0;
    assert_eq!(control_net(&c), Err(Error::Argument));
}
