//! Joint finding: a T, a lap and a butt joint between boxes, each joint's faces, run and gap
//! checked by hand; a gap and an overlap measured, the reach honoured; the joints moving and
//! turning with the parts (T216); plates edge to edge at a box corner, each corner once; a plate
//! standing in a wall's corner on a base cutting the wall's run and taking a run of its own away.

use solidcore_record::Vec3;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::{affine, box_solid, transform_matrix};

use super::*;

/// Record face `f`'s outward unit normal, when it is planar.
fn normal(b: &Body, f: usize) -> Option<Vec3> {
    let p = b.planar_face(f)?;
    p.x.cross(p.y).normalized()
}

/// A box from corner `a` to corner `b`.
fn cuboid(a: [f64; 3], b: [f64; 3]) -> Body {
    box_solid(a.into(), b.into()).unwrap()
}

/// The face of box `b` whose outward normal is `n`.
fn face(b: &Body, n: [f64; 3]) -> usize {
    (0..b.record().faces.len()).find(|&f| normal(b, f).is_some_and(|m| m.dot(Vec3::from(n)) > 1.0 - 1e-9)).unwrap()
}

fn length(j: &FoundJoint) -> f64 {
    Vec3::from(j.path[0]).dist(Vec3::from(j.path[1]))
}

fn close(got: f64, want: f64) {
    assert!((got - want).abs() < 1e-6, "{got} against {want}");
}

/// Lengths of `joints` of `kind`, shortest first.
fn lengths(joints: &[FoundJoint], kind: JointKind) -> Vec<f64> {
    let mut l: Vec<f64> = joints.iter().filter(|j| j.kind == kind).map(length).collect();
    l.sort_by(f64::total_cmp);
    l
}

const BASE: ([f64; 3], [f64; 3]) = ([-30.0, -30.0, -5.0], [30.0, 30.0, 0.0]);

/// An 8 mm plate standing on the base, its foot at height `z`.
fn standing(z: f64) -> Body {
    cuboid([-4.0, -20.0, z], [4.0, 20.0, 40.0 + z])
}

#[test]
fn a_t_joint_has_an_inside_corner_along_each_side_of_the_standing_plate() {
    let base = cuboid(BASE.0, BASE.1);
    let plate = standing(0.0);
    let joints = find_joints([&base, &plate], DEFAULT_REACH_MM).unwrap();
    assert_eq!(joints.len(), 4, "{joints:?}");
    for j in &joints {
        assert_eq!((j.kind, j.edge.0, j.faces[0]), (JointKind::InsideCorner, 1, PartFace { part: 0, face: face(&base, [0.0, 0.0, 1.0]) }));
        assert_eq!(j.faces[1].part, 1);
        j.gap.iter().for_each(|&g| close(g, 0.0));
    }
    let rising: Vec<usize> = joints.iter().map(|j| j.faces[1].face).collect();
    for n in [[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, -1.0, 0.0]] {
        assert!(rising.contains(&face(&plate, n)), "a corner along the side facing {n:?}");
    }
    for (got, want) in lengths(&joints, JointKind::InsideCorner).into_iter().zip([8.0, 8.0, 40.0, 40.0]) {
        close(got, want);
    }
    let swapped = find_joints([&plate, &base], DEFAULT_REACH_MM).unwrap();
    assert_eq!(swapped.len(), 4);
    assert!(swapped.iter().all(|j| j.edge.0 == 0 && j.faces[0].part == 1));
}

#[test]
fn a_gap_and_an_overlap_are_measured_and_the_reach_is_honoured() {
    let base = cuboid(BASE.0, BASE.1);
    for (z, want) in [(1.0, 1.0), (-0.3, -0.3)] {
        let joints = find_joints([&base, &standing(z)], DEFAULT_REACH_MM).unwrap();
        assert_eq!(joints.len(), 4, "foot at {z}: {joints:?}");
        joints.iter().flat_map(|j| j.gap).for_each(|g| close(g, want));
    }
    assert!(find_joints([&base, &standing(1.0)], 0.5).unwrap().is_empty());
    assert!(find_joints([&base, &standing(10.0)], DEFAULT_REACH_MM).unwrap().is_empty());
    assert!(find_joints([&base, &standing(0.0)], f64::NAN).unwrap().is_empty());
}

#[test]
fn a_lap_joint_has_two_inside_corners_and_two_flush_sides() {
    let lower = cuboid([0.0, 0.0, 0.0], [60.0, 40.0, 3.0]);
    let upper = cuboid([40.0, 0.0, 3.0], [100.0, 40.0, 6.0]);
    let joints = find_joints([&lower, &upper], DEFAULT_REACH_MM).unwrap();
    let corners: Vec<_> = joints.iter().filter(|j| j.kind == JointKind::InsideCorner).collect();
    assert_eq!(corners.len(), 2, "{joints:?}");
    let on_lower = corners.iter().find(|j| j.edge.0 == 1).unwrap();
    assert_eq!(
        on_lower.faces,
        [PartFace { part: 0, face: face(&lower, [0.0, 0.0, 1.0]) }, PartFace { part: 1, face: face(&upper, [-1.0, 0.0, 0.0]) }]
    );
    let under_upper = corners.iter().find(|j| j.edge.0 == 0).unwrap();
    assert_eq!(
        under_upper.faces,
        [PartFace { part: 1, face: face(&upper, [0.0, 0.0, -1.0]) }, PartFace { part: 0, face: face(&lower, [1.0, 0.0, 0.0]) }]
    );
    for j in &corners {
        close(length(j), 40.0);
        j.gap.iter().for_each(|&g| close(g, 0.0));
    }
    let sides: Vec<_> = joints.iter().filter(|j| j.kind == JointKind::Flush).collect();
    assert_eq!(sides.len(), 2, "{joints:?}");
    for j in &sides {
        close(length(j), 20.0);
        let n = if j.path[0][1] < 20.0 { [0.0, -1.0, 0.0] } else { [0.0, 1.0, 0.0] };
        assert_eq!(j.faces, [PartFace { part: 0, face: face(&lower, n) }, PartFace { part: 1, face: face(&upper, n) }]);
    }
}

#[test]
fn a_butt_joint_is_flush_on_both_faces_across_its_gap() {
    let left = cuboid([0.0, 0.0, 0.0], [50.0, 40.0, 5.0]);
    let right = cuboid([52.0, 0.0, 0.0], [100.0, 40.0, 5.0]);
    let joints = find_joints([&left, &right], DEFAULT_REACH_MM).unwrap();
    assert!(joints.iter().all(|j| j.kind == JointKind::Flush), "{joints:?}");
    for (got, want) in lengths(&joints, JointKind::Flush).into_iter().zip([5.0, 5.0, 40.0, 40.0]) {
        close(got, want);
    }
    for n in [[0.0, 0.0, 1.0], [0.0, 0.0, -1.0]] {
        let across = joints.iter().find(|j| j.faces[0].face == face(&left, n)).unwrap();
        assert_eq!(across.faces[1], PartFace { part: 1, face: face(&right, n) });
        close(length(across), 40.0);
        across.gap.iter().for_each(|&g| close(g, 2.0));
    }
    assert!(find_joints([&left, &right], 1.5).unwrap().is_empty());
}

#[test]
fn the_joints_move_and_turn_with_the_parts() {
    let (base, plate) = (cuboid(BASE.0, BASE.1), standing(0.5));
    let m = affine::rotation([7.0, -3.0, 11.0], [1.0, 2.0, 3.0], 37f64.to_radians()).unwrap();
    let (base_m, plate_m) = (transform_matrix(&base, m).unwrap(), transform_matrix(&plate, m).unwrap());
    let before = find_joints([&base, &plate], DEFAULT_REACH_MM).unwrap();
    let after = find_joints([&base_m, &plate_m], DEFAULT_REACH_MM).unwrap();
    assert_eq!(after.len(), before.len());
    for j in &before {
        let moved = after.iter().find(|k| k.edge == j.edge && k.faces == j.faces).unwrap();
        assert_eq!(moved.kind, j.kind);
        for (g, h) in j.gap.iter().zip(moved.gap) {
            close(h, *g);
        }
        for (p, q) in j.path.iter().zip(moved.path) {
            let want = affine::apply_point(&m, *p);
            assert!(Vec3::from(want).dist(Vec3::from(q)) < 1e-6, "{want:?} against {q:?}");
        }
    }
}

#[test]
fn plates_edge_to_edge_have_an_inside_and_an_outside_corner_each_found_once() {
    // A box corner: a bottom plate and two walls set on its edges (the complex nodes probe, case 6).
    let bottom = cuboid([0.0, 0.0, -10.0], [100.0, 100.0, 0.0]);
    let x_wall = cuboid([-10.0, 0.0, 0.0], [0.0, 100.0, 100.0]);
    let y_wall = cuboid([0.0, -10.0, 0.0], [100.0, 0.0, 100.0]);
    for (a, b) in [(&bottom, &x_wall), (&bottom, &y_wall), (&x_wall, &y_wall)] {
        let joints = find_joints([a, b], DEFAULT_REACH_MM).unwrap();
        assert_eq!(joints.len(), 2, "{joints:?}");
        assert!(joints.iter().all(|j| j.kind == JointKind::InsideCorner));
        assert_ne!(joints[0].faces, joints[1].faces);
        joints.iter().for_each(|j| close(length(j), 100.0));
    }
    let joints = find_joints([&bottom, &x_wall], DEFAULT_REACH_MM).unwrap();
    let pair = |j: &FoundJoint| {
        let mut f = j.faces;
        f.sort_by_key(|p| p.part);
        [f[0].face, f[1].face]
    };
    let inside = [face(&bottom, [0.0, 0.0, 1.0]), face(&x_wall, [1.0, 0.0, 0.0])];
    let outside = [face(&bottom, [-1.0, 0.0, 0.0]), face(&x_wall, [0.0, 0.0, -1.0])];
    assert!(joints.iter().any(|j| pair(j) == inside), "{joints:?}");
    assert!(joints.iter().any(|j| pair(j) == outside), "{joints:?}");
}

#[test]
fn a_part_standing_on_a_run_cuts_it_among_the_picked_parts() {
    // A wall on a base and a plate standing on the base against the wall at x -5..5 (the complex
    // nodes probe, case 1, square): the wall's front corner is cut under the plate's foot, and the
    // plate's foot edge against the wall, wholly in the wall's corner, is no joint.
    let base = cuboid([-60.0, -60.0, -10.0], [60.0, 60.0, 0.0]);
    let wall = cuboid([-60.0, 0.0, 0.0], [60.0, 10.0, 80.0]);
    let plate = cuboid([-5.0, 10.0, 0.0], [5.0, 50.0, 80.0]);
    let pairwise = find_joints([&base, &wall], DEFAULT_REACH_MM).unwrap();
    assert!(pairwise.iter().any(|j| j.path.iter().all(|p| (p[1] - 10.0).abs() < 1e-6) && (length(j) - 120.0).abs() < 1e-6));
    let picked = find_joints_among(&[&base, &wall, &plate], DEFAULT_REACH_MM).unwrap();
    let of = |parts: [usize; 2], y: f64| -> Vec<f64> {
        let mut l: Vec<f64> = picked
            .iter()
            .filter(|p| p.parts == parts && p.joint.kind == JointKind::InsideCorner && p.joint.path.iter().all(|q| (q[1] - y).abs() < 1e-6))
            .map(|p| length(&p.joint))
            .collect();
        l.sort_by(f64::total_cmp);
        l
    };
    let front = of([0, 1], 10.0);
    assert_eq!(front.len(), 2, "{picked:?}");
    front.iter().for_each(|&l| close(l, 55.0));
    let back = of([0, 1], 0.0);
    assert_eq!(back.len(), 1);
    close(back[0], 120.0);
    assert!(of([0, 2], 10.0).is_empty(), "the plate's foot against the wall: {picked:?}");
    assert_eq!(of([0, 2], 50.0).len(), 1);
    // The plate against the wall: its two upright corners, uncut, and the flush top (both 80 high).
    let plate_on_wall: Vec<_> = picked.iter().filter(|p| p.parts == [1, 2]).collect();
    assert_eq!(plate_on_wall.len(), 3, "{plate_on_wall:?}");
    for p in &plate_on_wall {
        close(length(&p.joint), if p.joint.kind == JointKind::Flush { 10.0 } else { 80.0 });
    }
    picked.iter().flat_map(|p| p.joint.gap).for_each(|g| close(g, 0.0));
}
