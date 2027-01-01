//! Joint finding: a T, a lap and a butt joint between boxes, each joint's faces, run and gap
//! checked by hand; a gap and an overlap measured, the reach honoured; the joints moving and
//! turning with the parts (T216); plates edge to edge at a box corner, each corner once; a plate
//! standing in a wall's corner on a base cutting the wall's run and taking a run of its own away;
//! welds on every found joint, their picks on their faces, each finding its own joint again; a tab
//! through a slot, no corner found in the clearance; flanges bent round one corner, flush round
//! the bend and joined into one run (T347).

use cad_values::Vec3;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::{BoolOp, affine, boolean, box_solid, transform_matrix};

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
    (0..b.try_record().unwrap().faces.len()).find(|&f| normal(b, f).is_some_and(|m| m.dot(Vec3::from(n)) > 1.0 - 1e-9)).unwrap()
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

/// W597: parts whose boxes stand clear of the reach are told so without the kernel, never ones that may be in it: a plate
/// 3 mm over the base has its joints; 5.5 mm over it the kernel finds none, 7 and 500 mm over it and 100 mm beside it the
/// boxes say so. A depth asked reaches as far as it says.
#[test]
fn parts_clear_of_the_reach_are_told_by_their_boxes_w597() {
    let base = cuboid(BASE.0, BASE.1);
    let beside = cuboid([130.0, -20.0, 0.0], [138.0, 20.0, 40.0]);
    let sides = cuboid([-4.0, -20.0, 0.0], [4.0, 20.0, 40.0]);
    assert!(!find_joints([&base, &standing(3.0)], DEFAULT_REACH_MM).unwrap().is_empty());
    for (what, other, clear) in
        [("5.5 over", standing(5.5), false), ("7 over", standing(7.0), true), ("500 over", standing(500.0), true), ("beside", beside, true)]
    {
        assert_eq!(out_of_reach([&base, &other], DEFAULT_REACH_MM), clear, "{what}");
        assert!(find_joints([&base, &other], DEFAULT_REACH_MM).unwrap().is_empty(), "{what}");
        assert!(find_joints([&other, &base], DEFAULT_REACH_MM).unwrap().is_empty(), "{what}, the other way round");
        assert!(corners_within([&base, &other], DEFAULT_REACH_MM).unwrap().is_empty(), "{what}");
    }
    assert!(!out_of_reach([&base, &sides], DEFAULT_REACH_MM));
    // (7 over the base is within a reach of 8)
    assert!(!out_of_reach([&base, &standing(7.0)], 8.0) && !corners_within([&base, &standing(7.0)], 8.0).unwrap().is_empty());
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

/// W525: a plate 8 mm inside a 20 mm base is found as deep as it is asked for, along all four sides; one 8 mm
/// off it is not, whatever the depth.
#[test]
fn an_overlap_is_found_as_deep_as_asked_and_a_gap_keeps_its_reach_w525() {
    let base = cuboid([-30.0, -30.0, -20.0], [30.0, 30.0, 0.0]);
    let sunk = [&base, &standing(-8.0)];
    assert!(find_joints(sunk, DEFAULT_REACH_MM).unwrap().is_empty());
    let joints = find_sunk_joints(sunk, DEFAULT_REACH_MM, 8.5).unwrap();
    assert_eq!(lengths(&joints, JointKind::InsideCorner).len(), 4, "{joints:?}");
    joints.iter().flat_map(|j| j.gap).for_each(|g| close(g, -8.0));
    assert!(find_sunk_joints([&base, &standing(8.0)], DEFAULT_REACH_MM, 8.5).unwrap().is_empty());
}

/// W673: a bar 20 wide and 10 thick, leaning 45 degrees and cut square, sunk until its heel is level with the base: the foot
/// edge of each side is 10 long and climbs 10 sin 45 = 7.071 along it. It is the side's joint, no riser of a notch.
#[test]
fn a_leaning_bar_cut_square_keeps_the_joints_of_its_sides_w673() {
    let deep = 50.0_f64.sqrt();
    let base = cuboid([-40.0, -40.0, -20.0], [40.0, 40.0, 0.0]);
    let upright = cuboid([-10.0, 0.0, -deep], [10.0, 10.0, 60.0]);
    let m = affine::rotation([0.0, 0.0, -deep], [1.0, 0.0, 0.0], 45f64.to_radians()).unwrap();
    let bar = transform_matrix(&upright, m).unwrap();
    let joints = find_sunk_joints([&base, &bar], DEFAULT_REACH_MM, 7.5).unwrap();
    let side = |j: &&FoundJoint| (j.path[0][0] - j.path[1][0]).abs() < 1e-6 && j.path[0][0].abs() > 9.0;
    let sides: Vec<&FoundJoint> = joints.iter().filter(side).collect();
    assert_eq!(sides.len(), 2, "{joints:?}");
    for j in sides {
        close(length(j), 10.0);
        close(j.gap[0].min(j.gap[1]), -deep);
        close(j.gap[0].max(j.gap[1]), 0.0);
    }
}

/// The inside corners along the two sides of a part that face along `axis`, `off` from the middle.
fn along_sides(joints: &[FoundJoint], axis: usize, off: f64) -> Vec<&FoundJoint> {
    let on = |p: &[f64; 3], at: f64| (p[axis] - at).abs() < 1e-6;
    joints.iter().filter(|j| j.kind == JointKind::InsideCorner && [-off, off].iter().any(|&at| j.path.iter().all(|p| on(p, at)))).collect()
}

/// W886: a bar 20 wide, 10 thick and 40 long, cut square, lying 20 degrees off the base with its heel 12 under it. Its end
/// tops at 10 cos 20 - 12 = -2.603, under the base's face, so the bar comes out between its upper side and its underside: 10 /
/// tan 20 = 27.475 along the bar, the underside 10 cos 20 = 9.397 deep at the one end. One joint a side, no second one along the end.
#[test]
fn a_bar_lying_nearly_flat_and_sunk_at_its_heel_has_one_joint_a_side_w886() {
    let base = cuboid([-40.0, -60.0, -20.0], [40.0, 40.0, 0.0]);
    let upright = cuboid([-10.0, 0.0, -12.0], [10.0, 10.0, 28.0]);
    let m = affine::rotation([0.0, 0.0, -12.0], [1.0, 0.0, 0.0], 70f64.to_radians()).unwrap();
    let bar = transform_matrix(&upright, m).unwrap();
    let joints = find_sunk_joints([&base, &bar], DEFAULT_REACH_MM, 12.5).unwrap();
    let sides = along_sides(&joints, 0, 10.0);
    assert_eq!(sides.len(), 2, "{joints:?}");
    for j in sides {
        assert!((length(j) - 27.4748).abs() < 1e-3, "{j:?}");
        assert!((j.gap[0].min(j.gap[1]) + 9.3969).abs() < 1e-3 && j.gap[0].max(j.gap[1]).abs() < 1e-3, "{j:?}");
    }
}

/// W886: a web 60 long and sunk 6, its corner cut off 5 x 5 below: the cut ends 1 under the face, so the web comes out of it
/// along all its 60. One joint a side, 6 deep, none along the cut.
#[test]
fn a_corner_cut_off_under_the_face_shortens_no_joint_w886() {
    let base = cuboid([-40.0, -40.0, -20.0], [100.0, 40.0, 0.0]);
    let square = cuboid([0.0, -4.0, -6.0], [60.0, 4.0, 40.0]);
    let cutter = cuboid([-20.0, -10.0, -21.0], [0.0, 10.0, 19.0]);
    let m = affine::rotation([0.0, 0.0, -1.0], [0.0, 1.0, 0.0], (-45f64).to_radians()).unwrap();
    let web = boolean(&square, &transform_matrix(&cutter, m).unwrap(), BoolOp::Cut).unwrap().unwrap();
    let joints = find_sunk_joints([&base, &web], DEFAULT_REACH_MM, 6.5).unwrap();
    let sides = along_sides(&joints, 1, 4.0);
    assert_eq!(sides.len(), 2, "{joints:?}");
    for j in sides {
        assert!((length(j) - 60.0).abs() < 1e-3, "{j:?}");
        j.gap.iter().for_each(|&g| assert!((g + 6.0).abs() < 1e-3, "{j:?}"));
    }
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
fn an_opening_up_to_the_web_s_face_at_mid_joint_leaves_the_corner_whole() {
    // A 120 x 10 web on a 120 x 90 plate, its front face at y 40. In front of it an opening through
    // the plate that just reaches that face at x 60, the middle of the joint: a slot at x 50 to 62
    // (flush with the web over 12), a 20 mm hole (touching the foot's edge at one point), a slot
    // from the plate's end to x 70 (flush over 70, 50 of corner left). The corner's run stays the
    // web's whole foot, 120. A plate ending at the web's face has no corner there.
    let web = cuboid([0.0, 40.0, 10.0], [120.0, 50.0, 60.0]);
    let hole = solidcraft_kernel::cylinder(Vec3::new(60.0, 30.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 10.0, 12.0).unwrap();
    let front = face(&web, [0.0, -1.0, 0.0]);
    for (what, opening, corners, flush) in [
        ("slot", cuboid([50.0, 20.0, -1.0], [62.0, 40.0, 11.0]), 1, vec![12.0]),
        ("hole", hole, 1, vec![]),
        ("slot from the end", cuboid([-1.0, 20.0, -1.0], [70.0, 40.0, 11.0]), 1, vec![70.0]),
        ("no plate in front", cuboid([-1.0, -1.0, -1.0], [121.0, 40.0, 11.0]), 0, vec![120.0]),
    ] {
        let plate = boolean(&cuboid([0.0, 0.0, 0.0], [120.0, 90.0, 10.0]), &opening, BoolOp::Cut).unwrap().unwrap();
        for w in [0, 1] {
            let joints = find_joints(if w == 0 { [&web, &plate] } else { [&plate, &web] }, DEFAULT_REACH_MM).unwrap();
            let of = |kind: JointKind| -> Vec<FoundJoint> {
                joints.iter().filter(|j| j.kind == kind && j.faces.contains(&PartFace { part: w, face: front })).cloned().collect()
            };
            let found = of(JointKind::InsideCorner);
            assert_eq!(found.len(), corners, "{what}, web part {w}: {joints:?}");
            for j in &found {
                assert_eq!(j.faces, [PartFace { part: 1 - w, face: face(&plate, [0.0, 0.0, 1.0]) }, PartFace { part: w, face: front }]);
                close(length(j), 120.0);
                j.gap.iter().for_each(|&g| close(g, 0.0));
                let half = 0.5_f64.sqrt();
                j.air.iter().zip([0.0, -half, half]).for_each(|(&got, want)| close(got, want));
            }
            let sides = lengths(&of(JointKind::Flush), JointKind::Flush);
            assert_eq!(sides.len(), flush.len(), "{what}: {joints:?}");
            sides.into_iter().zip(&flush).for_each(|(got, &want)| close(got, want));
        }
    }
}

#[test]
fn thin_parts_that_touch_have_no_corner_sunk_into_the_far_face() {
    // Two 5 mm plates touching end to end: the top edge of one lies 5 mm over the other's underside,
    // within the reach. They are flush all round (40 on top and below, 5 at each side), no corner.
    let (left, right) = (cuboid([0.0, 0.0, 0.0], [50.0, 40.0, 5.0]), cuboid([50.0, 0.0, 0.0], [100.0, 40.0, 5.0]));
    let joints = find_joints([&left, &right], DEFAULT_REACH_MM).unwrap();
    assert!(joints.iter().all(|j| j.kind == JointKind::Flush), "{joints:?}");
    assert_eq!(joints.len(), 4, "{joints:?}");
    // A 2 mm strip on a 2 mm panel, 20 in from its sides: a corner on each of its four sides, at the
    // panel's top, none 4 deep at its underside from the strip's top edges.
    let (panel, strip) = (cuboid([0.0, 0.0, -2.0], [100.0, 60.0, 0.0]), cuboid([20.0, 20.0, 0.0], [80.0, 40.0, 2.0]));
    for parts in [[&panel, &strip], [&strip, &panel]] {
        let joints = find_joints(parts, DEFAULT_REACH_MM).unwrap();
        assert_eq!(joints.len(), 4, "{joints:?}");
        for j in &joints {
            assert_eq!(j.kind, JointKind::InsideCorner);
            j.gap.iter().for_each(|&g| close(g, 0.0));
            j.path.iter().for_each(|p| close(p[2], 0.0));
        }
    }
    // A 3 mm sheet against the side of a plate that goes on 2 mm below it, their tops flush: the one
    // corner is the one under the sheet (z 2), given with no overlap whichever part comes first.
    let (thick, thin) = (cuboid([0.0, 0.0, 0.0], [50.0, 40.0, 5.0]), cuboid([50.0, 0.0, 2.0], [100.0, 40.0, 5.0]));
    for (parts, sheet) in [([&thick, &thin], 1), ([&thin, &thick], 0)] {
        let joints = find_joints(parts, DEFAULT_REACH_MM).unwrap();
        let corners: Vec<_> = joints.iter().filter(|j| j.kind == JointKind::InsideCorner).collect();
        assert_eq!(corners.len(), 1, "{joints:?}");
        let j = corners[0];
        close(length(j), 40.0);
        j.gap.iter().for_each(|&g| close(g, 0.0));
        j.path.iter().for_each(|p| close(p[2], 2.0));
        assert_eq!(j.edge.0, sheet, "along the sheet's own edge");
        let (side, under) = (face(&thick, [1.0, 0.0, 0.0]), face(&thin, [0.0, 0.0, -1.0]));
        assert_eq!(j.faces, [PartFace { part: 1 - sheet, face: side }, PartFace { part: sheet, face: under }]);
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
fn two_thin_sheets_have_one_joint_on_each_pair_of_flush_faces() {
    // 2 mm sheets face to face at x 2: their outer edges, x 0 and x 4, are 4 apart, within the
    // reach, and read as a second joint 4 deep on the same faces (B23-6, B40-1). One on each of the
    // four sides, at x 2.
    let (a, b) = (cuboid([0.0, 0.0, 0.0], [2.0, 100.0, 40.0]), cuboid([2.0, 0.0, 0.0], [4.0, 100.0, 40.0]));
    for parts in [[&a, &b], [&b, &a]] {
        let joints = find_joints(parts, DEFAULT_REACH_MM).unwrap();
        assert_eq!(joints.len(), 4, "{joints:?}");
        for j in &joints {
            assert_eq!(j.kind, JointKind::Flush);
            j.gap.iter().for_each(|&g| close(g, 0.0));
            j.path.iter().for_each(|p| close(p[0], 2.0));
        }
    }
    // the same sheets bent round one corner: round the bend too, only the joint at radius 12
    let joints = find_joints([&flanged(10.0, 12.0), &flanged(12.0, 14.0)], DEFAULT_REACH_MM).unwrap();
    let flush: Vec<_> = joints.iter().filter(|j| j.kind == JointKind::Flush).collect();
    assert!(flush.iter().any(|j| j.arc.is_some()), "{joints:?}");
    for j in flush {
        j.gap.iter().for_each(|&g| close(g, 0.0));
        j.arc.iter().for_each(|arc| close(arc.radius, 12.0));
    }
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

/// The welds of a weld of `weld_type`, its other settings the defaults, on `joints`.
fn welds_of(weld_type: &str, joints: &[PickedJoint], parts: &[&Body], names: &[&str]) -> JointWelds {
    let size = match weld_type {
        "butt" => [("h".to_owned(), 2.0)].into_iter().collect(),
        "edge" => [("w".to_owned(), 10.0)].into_iter().collect(),
        "tack" => [("l".to_owned(), 10.0), ("e".to_owned(), 50.0)].into_iter().collect(),
        _ => WeldSettings::default().size,
    };
    welds_on_joints(&WeldSettings { weld_type: weld_type.into(), size, ..Default::default() }, joints, parts, names)
}

/// Each pick of `w` in `group` lies on its face of its part as the kernel bounds it (the part
/// `parts[k]` named `names[k]`).
fn picks_on_their_faces(w: &WeldSettings, group: &str, parts: &[&Body], names: &[&str]) {
    for p in &w.picks[group] {
        let k = names.iter().position(|n| Some(*n) == p.body.as_deref()).unwrap();
        let (face, at) = (p.index.unwrap(), Vec3::from(p.face.unwrap()));
        assert!(parts[k].point_lies_on_face(face, at, 1e-6).unwrap().is_some(), "{at:?} off face {face} of {}", names[k]);
    }
}

/// W596: two plates 100 x 60 x 2, one on the other, have four flush joints: with All around on, each edge weld is still
/// its own joint's, not the ring of all four (four beads in one place).
#[test]
fn weld_all_found_joints_lays_no_ring_for_each_joint_w596() {
    let (low, top) = (cuboid([0.0, 0.0, 0.0], [100.0, 60.0, 2.0]), cuboid([0.0, 0.0, 2.0], [100.0, 60.0, 4.0]));
    let parts = [&low, &top];
    let joints = find_joints_among(&parts, DEFAULT_REACH_MM).unwrap();
    let edge = WeldSettings { weld_type: "edge".into(), all_around: true, ..Default::default() };
    let made = welds_on_joints(&edge, &joints, &parts, &["Low", "Top"]).welds;
    assert_eq!(made.len(), 4, "{made:?}");
    assert!(made.iter().all(|(_, weld)| !weld.all_around), "{made:?}");
}

#[test]
fn weld_all_found_joints_makes_one_weld_per_joint_its_type_goes_in() {
    // T265: a plate standing on a base has four inside corners, each given one fillet weld.
    let base = cuboid(BASE.0, BASE.1);
    let plate = standing(0.0);
    let parts = [&base, &plate];
    let joints = find_joints_among(&parts, DEFAULT_REACH_MM).unwrap();
    assert_eq!(joints.len(), 4, "{joints:?}");
    assert!(joints.iter().all(|j| j.stretch.is_none()), "uncut: {joints:?}");
    let fillets = welds_of("fillet", &joints, &parts, &["Base", "Plate"]);
    assert!(fillets.not_applied.is_empty(), "{fillets:?}");
    assert_eq!(fillets.welds.iter().map(|(i, _)| *i).collect::<Vec<_>>(), [0, 1, 2, 3]);
    let top = face(&base, [0.0, 0.0, 1.0]);
    for (i, w) in &fillets.welds {
        w.validate().unwrap();
        assert_eq!((w.picks.len(), w.stretch), (1, None));
        let picks = &w.picks["line"];
        assert_eq!(
            picks.iter().map(|p| (p.body.as_deref(), p.edge, p.point)).collect::<Vec<_>>(),
            [(Some("Base"), None, None), (Some("Plate"), None, None)]
        );
        assert_eq!(picks[0].index, Some(top));
        let mut faces = joints[*i].joint.faces;
        faces.sort_by_key(|f| f.part);
        assert_eq!([picks[0].index, picks[1].index], [Some(faces[0].face), Some(faces[1].face)]);
        close(picks[0].face.unwrap()[2], 0.0);
        picks_on_their_faces(w, "line", &parts, &["Base", "Plate"]);
        let again = joint_of(w, [&base, &plate], DEFAULT_REACH_MM).unwrap().unwrap();
        assert_eq!(again, joints[*i].joint);
        // each pick a little into its own face, off the other part: the builder finds a pick's
        // part from its point, and two picks on the corner's line both named one part's own
        // outside edge (Test_Frame's tube ends sitting flat on a tube)
        for (p, (own, other)) in picks.iter().zip([(&base, &plate), (&plate, &base)]) {
            let at = p.face.unwrap();
            assert!(own.point_lies_on_face(p.index.unwrap(), at.into(), 1e-9).unwrap().is_some(), "{at:?} off its face");
            assert!(other.face_within(at.into(), 0.05).unwrap().is_none(), "{at:?} on the other part");
        }
        crate::weld_build::build_weld(w, &[("Base", &base), ("Plate", &plate)]).unwrap_or_else(|e| panic!("joint {i}: {e}"));
    }
    // A butt or an edge weld goes in no inside corner; a spot is not made along a joint; a part
    // without a name gives none.
    for (weld_type, why) in [("butt", NotApplied::WrongJoint), ("edge", NotApplied::WrongJoint), ("spot", NotApplied::NotAlongAJoint)] {
        let w = welds_of(weld_type, &joints, &parts, &["Base", "Plate"]);
        assert!(w.welds.is_empty(), "{weld_type}");
        assert_eq!(w.not_applied, (0..4).map(|i| (i, why)).collect::<Vec<_>>(), "{weld_type}");
    }
    assert_eq!(welds_of("tack", &joints, &parts, &["Base", "Plate"]).welds.len(), 4);
    assert_eq!(welds_of("fillet", &joints, &parts, &["Base"]).not_applied, (0..4).map(|i| (i, NotApplied::NoPartName)).collect::<Vec<_>>());
    // a fillet whose leg is longer than a run: no weld on that run (Test_Frame's 0.4 mm and 3.6 mm
    // slivers under a 4.2 mm leg), here the plate's 8 mm ends under a 10 mm leg
    let large = WeldSettings { weld_type: "fillet".into(), size: [("z".to_owned(), 10.0)].into_iter().collect(), ..Default::default() };
    let large = welds_on_joints(&large, &joints, &parts, &["Base", "Plate"]);
    assert_eq!((large.welds.len(), large.not_applied.len()), (2, 2), "{large:?}");
    for (i, why) in &large.not_applied {
        assert_eq!(*why, NotApplied::ShorterThanALeg);
        close(length(&joints[*i].joint), 8.0);
    }
    // a plate modelled 0.3 mm into the base still gets its fillets and tacks; sunk a wall deep
    // (3 mm, as Test_Frame's mitred tube walls lie in each other) its corners' weld space is inside
    // the base: no weld there
    for (z, made) in [(-0.3, 4), (-3.0, 0)] {
        let plate = standing(z);
        let parts = [&base, &plate];
        let joints = find_joints_among(&parts, DEFAULT_REACH_MM).unwrap();
        assert_eq!(joints.len(), 4, "foot at {z}: {joints:?}");
        for weld_type in ["fillet", "tack"] {
            let w = welds_of(weld_type, &joints, &parts, &["Base", "Plate"]);
            assert_eq!(w.welds.len(), made, "{weld_type} at {z}: {w:?}");
            assert!(w.not_applied.iter().all(|(_, why)| *why == NotApplied::InsideAPart), "{weld_type} at {z}: {w:?}");
        }
    }
}

#[test]
fn plates_end_to_end_take_butt_and_edge_welds_on_their_flush_faces() {
    // A butt joint across a 2 mm gap: flush on top and below; a fillet goes in neither.
    let left = cuboid([-50.0, 0.0, 0.0], [-1.0, 40.0, 10.0]);
    let right = cuboid([1.0, 0.0, 0.0], [50.0, 40.0, 10.0]);
    let parts = [&left, &right];
    let joints = find_joints_among(&parts, DEFAULT_REACH_MM).unwrap();
    assert!(!joints.is_empty() && joints.iter().all(|j| j.joint.kind == JointKind::Flush), "{joints:?}");
    let butts = welds_of("butt", &joints, &parts, &["Left", "Right"]);
    assert_eq!(butts.welds.len(), joints.len(), "{butts:?}");
    for (i, w) in &butts.welds {
        w.validate().unwrap();
        let picks = &w.picks["groove"];
        assert_eq!([picks[0].index, picks[1].index], [Some(joints[*i].joint.faces[0].face), Some(joints[*i].joint.faces[1].face)]);
        assert_eq!(joint_of(w, [&left, &right], DEFAULT_REACH_MM).unwrap().as_ref(), Some(&joints[*i].joint));
        // The right plate's pick lies on its own face, across the gap, not over the gap.
        picks_on_their_faces(w, "groove", &parts, &["Left", "Right"]);
        assert!(picks[1].face.unwrap()[0] >= 1.0 - 1e-6, "{:?}", picks[1].face);
    }
    assert_eq!(welds_of("edge", &joints, &parts, &["Left", "Right"]).welds.len(), joints.len());
    assert!(welds_of("fillet", &joints, &parts, &["Left", "Right"]).not_applied.iter().all(|(_, why)| *why == NotApplied::WrongJoint));
    // a block standing across the seam at y 15..25 cuts the top runs: each butt weld on a piece
    // stays on its piece, not through the block (T241)
    let block = cuboid([-5.0, 15.0, 10.0], [5.0, 25.0, 30.0]);
    let parts = [&left, &right, &block];
    let joints = find_joints_among(&parts, DEFAULT_REACH_MM).unwrap();
    let butts = welds_of("butt", &joints, &parts, &["Left", "Right", "Block"]);
    let cut: Vec<_> = butts.welds.iter().filter(|(i, _)| joints[*i].parts == [0, 1] && joints[*i].stretch.is_some()).collect();
    assert_eq!(cut.len(), 2, "{joints:?}");
    for (i, w) in cut {
        let ys: Vec<f64> = joints[*i].joint.path.iter().map(|p| p[1]).collect();
        let (lo, hi) = (ys[0].min(ys[1]), ys[0].max(ys[1]));
        // (a face 1 mm high: 2 mm rises past half a circle over the 2 mm gap)
        let w = WeldSettings { size: [("h".to_owned(), 1.0)].into_iter().collect(), ..w.clone() };
        let got = crate::weld_build::build_weld(&w, &[("Left", &left), ("Right", &right)]).unwrap_or_else(|e| panic!("butt {i}: {e}"));
        assert!(!got.bodies.is_empty());
        for b in &got.bodies {
            let bb = b.exact_bounds().unwrap();
            assert!(bb.min.y >= lo - 1e-6 && bb.max.y <= hi + 1e-6, "{bb:?} past {lo}..{hi}");
        }
    }
}

#[test]
fn a_weld_on_a_run_another_part_cuts_keeps_its_stretch_and_builds_only_there() {
    // The wall's front corner on the base, cut under the plate's foot at x -5..5 (T241): each piece
    // gets its own weld, saved with its stretch, and builds 55 mm long, not through the plate.
    let base = cuboid([-60.0, -60.0, -10.0], [60.0, 60.0, 0.0]);
    let wall = cuboid([-60.0, 0.0, 0.0], [60.0, 10.0, 80.0]);
    let plate = cuboid([-5.0, 10.0, 0.0], [5.0, 50.0, 80.0]);
    let parts = [&base, &wall, &plate];
    let joints = find_joints_among(&parts, DEFAULT_REACH_MM).unwrap();
    let welds = welds_of("fillet", &joints, &parts, &["Base", "Wall", "Plate"]);
    let front: Vec<_> =
        welds.welds.iter().filter(|(i, _)| joints[*i].parts == [0, 1] && joints[*i].joint.path.iter().all(|q| (q[1] - 10.0).abs() < 1e-6)).collect();
    assert_eq!(front.len(), 2, "{welds:?}");
    let mut stretches: Vec<[f64; 2]> = front.iter().map(|(_, w)| w.stretch.unwrap()).collect();
    stretches.sort_by(|a, b| a[0].total_cmp(&b[0]));
    for (got, want) in stretches.iter().flatten().zip([0.0, 55.0 / 120.0, 65.0 / 120.0, 1.0]) {
        close(*got, want);
    }
    let (ra, rb) = (base.try_record().unwrap().clone(), wall.try_record().unwrap().clone());
    for (i, w) in &front {
        // Saved and read back with its stretch.
        let saved: WeldSettings = serde_json::from_value(serde_json::to_value(w).unwrap()).unwrap();
        assert_eq!(&saved, w);
        let joint = joint_of(&saved, [&base, &wall], DEFAULT_REACH_MM).unwrap().unwrap();
        close(length(&joint), 55.0);
        for (got, want) in joint.path.iter().zip(joints[*i].joint.path) {
            assert!(Vec3::from(*got).dist(Vec3::from(want)) < 1e-6, "{got:?} against {want:?}");
        }
        let options = solidcraft_kernel::FillOptions { run_out: None, face: solidcraft_kernel::Contour::Flat, second_face: None, depth: None };
        let bead =
            crate::weld_fillet_apart::fillet_weld_between([&base, &wall], &joint, 6.0, &options, &saved, crate::weld_tolerance::Level::C).unwrap();
        let volume = bead.body.volume_at(1e-9).unwrap();
        assert!((volume - 18.0 * 55.0).abs() < 1e-6 * volume, "volume {volume}");
        // the weld as the playground builds it: its stretch only, not the whole 120 mm corner
        // through the plate (Test_Frame: 9-12 mm stretches built their tube's whole 28 mm side)
        let built = |w: &WeldSettings| {
            let got = crate::weld_build::build_weld(w, &[("Base", &base), ("Wall", &wall)]).unwrap_or_else(|e| panic!("{e}"));
            got.bodies.iter().map(|b| b.volume_at(1e-9).unwrap()).sum::<f64>()
        };
        let (part, whole) = (built(&saved), built(&WeldSettings { stretch: None, ..saved.clone() }));
        assert!((part / whole - 55.0 / 120.0).abs() < 0.01, "{part} of {whole}");
    }
    // a tack weld on each piece: its tacks along the piece only, none through the plate
    let tacks = welds_of("tack", &joints, &parts, &["Base", "Wall", "Plate"]);
    let mut made = 0;
    for (i, w) in tacks.welds.iter().filter(|(i, _)| joints[*i].parts == [0, 1] && joints[*i].stretch.is_some()) {
        let got = crate::weld_build::build_weld(w, &[("Base", &base), ("Wall", &wall)]).unwrap_or_else(|e| panic!("tack {i}: {e}"));
        for b in &got.bodies {
            let bb = b.exact_bounds().unwrap();
            assert!(bb.min.x >= 5.0 - 1e-6 || bb.max.x <= -5.0 + 1e-6, "a tack through the plate: {bb:?}");
        }
        made += got.bodies.len();
    }
    assert!(made > 0, "{tacks:?}");
    assert_eq!((base.try_record().unwrap(), wall.try_record().unwrap()), (&ra, &rb), "a part changed");
    // A weld on the whole run saves no stretch.
    let whole = welds.welds.iter().find(|(i, _)| joints[*i].stretch.is_none()).unwrap();
    assert!(serde_json::to_value(&whole.1).unwrap().get("stretch").is_none());
}

#[test]
fn a_weld_on_one_of_two_contacts_of_the_same_faces_finds_its_own_again() {
    // The wall's front edge crosses a hole in the base's top face at x 16..24 (CodeRabbit on
    // #26879): the same two faces meet twice, 76 and 36 mm long, each whole, so no stretch tells
    // their welds apart. Each weld saves which run it is on, and finds it again, also with both
    // parts moved and turned (T216; CodeRabbit on #26930); a weld naming no run there, or saved
    // where the faces met in another number of runs, is refused.
    let hole = solidcraft_kernel::cylinder(Vec3::new(20.0, 10.0, -15.0), Vec3::new(0.0, 0.0, 1.0), 4.0, 20.0).unwrap();
    let block = cuboid([-60.0, -60.0, -10.0], [60.0, 60.0, 0.0]);
    let base = solidcraft_kernel::boolean(&block, &hole, solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
    let wall = cuboid([-60.0, 0.0, 0.0], [60.0, 10.0, 80.0]);
    let parts = [&base, &wall];
    let joints = find_joints_among(&parts, DEFAULT_REACH_MM).unwrap();
    let front: Vec<usize> = (0..joints.len())
        .filter(|&i| joints[i].joint.kind == JointKind::InsideCorner && joints[i].joint.path.iter().all(|q| (q[1] - 10.0).abs() < 1e-6))
        .collect();
    assert_eq!(front.len(), 2, "{joints:?}");
    assert_eq!(joints[front[0]].joint.faces, joints[front[1]].joint.faces);
    let mut l: Vec<f64> = front.iter().map(|&i| length(&joints[i].joint)).collect();
    l.sort_by(f64::total_cmp);
    close(l[0], 36.0);
    close(l[1], 76.0);
    let mut contacts: Vec<Option<[usize; 2]>> = front.iter().map(|&i| joints[i].contact).collect();
    contacts.sort();
    assert_eq!(contacts, [Some([0, 2]), Some([1, 2])]);
    assert!(joints.iter().enumerate().all(|(i, j)| front.contains(&i) || j.contact.is_none()), "{joints:?}");
    let m = affine::rotation([7.0, -3.0, 11.0], [1.0, 2.0, 3.0], 37f64.to_radians()).unwrap();
    let (base_m, wall_m) = (transform_matrix(&base, m).unwrap(), transform_matrix(&wall, m).unwrap());
    let welds = welds_of("fillet", &joints, &parts, &["Base", "Wall"]);
    for i in front {
        let (_, w) = welds.welds.iter().find(|(j, _)| *j == i).unwrap();
        assert_eq!((w.stretch, w.contact), (None, joints[i].contact));
        picks_on_their_faces(w, "line", &parts, &["Base", "Wall"]);
        let saved: WeldSettings = serde_json::from_value(serde_json::to_value(w).unwrap()).unwrap();
        assert_eq!(&saved, w);
        assert_eq!(joint_of(&saved, [&base, &wall], DEFAULT_REACH_MM).unwrap().as_ref(), Some(&joints[i].joint));
        // Moved and turned together: the same run, moved.
        let moved = joint_of(&saved, [&base_m, &wall_m], DEFAULT_REACH_MM).unwrap().unwrap();
        for (p, q) in joints[i].joint.path.iter().zip(moved.path) {
            let want = affine::apply_point(&m, *p);
            assert!(Vec3::from(want).dist(Vec3::from(q)) < 1e-6, "{want:?} against {q:?}");
        }
        // Naming no run where the faces meet twice: refused, not given one of them.
        let unnamed = WeldSettings { contact: None, ..saved.clone() };
        assert_eq!(joint_of(&unnamed, [&base, &wall], DEFAULT_REACH_MM).unwrap(), None);
        let gone = WeldSettings { contact: Some([2, 3]), ..saved.clone() };
        assert_eq!(joint_of(&gone, [&base, &wall], DEFAULT_REACH_MM).unwrap(), None);
        // Saved among three runs where there are two now (one gone, CodeRabbit on #27185): its
        // place would name another run, so it is refused, not moved.
        let [place, _] = saved.contact.unwrap();
        let shifted = WeldSettings { contact: Some([place, 3]), ..saved };
        assert_eq!(joint_of(&shifted, [&base, &wall], DEFAULT_REACH_MM).unwrap(), None);
    }
}

/// A 20 mm high flange from `inner` to `outer` round the z axis, bent a quarter turn: a straight
/// arm 40 mm down -y at x inner..outer, the bend round the corner, and an arm 40 mm along -x.
fn flanged(inner: f64, outer: f64) -> Body {
    use solidcraft_kernel::cylinder;
    let z = Vec3::new(0.0, 0.0, 1.0);
    let ring = boolean(
        &cylinder(Vec3::new(0.0, 0.0, 0.0), z, outer, 20.0).unwrap(),
        &cylinder(Vec3::new(0.0, 0.0, -1.0), z, inner, 22.0).unwrap(),
        BoolOp::Cut,
    )
    .unwrap()
    .unwrap();
    let bend = boolean(&ring, &cuboid([0.0, 0.0, -1.0], [30.0, 30.0, 21.0]), BoolOp::Intersect).unwrap().unwrap();
    let one = boolean(&bend, &cuboid([inner, -40.0, 0.0], [outer, 0.0, 20.0]), BoolOp::Union).unwrap().unwrap();
    boolean(&one, &cuboid([-40.0, inner, 0.0], [0.0, outer, 20.0]), BoolOp::Union).unwrap().unwrap()
}

#[test]
fn flanges_side_by_side_round_a_corner_are_one_run_straight_and_round_the_bend() {
    // T347: two flanges 1 mm apart, bent round the same corner. Flush along both arms' tops and
    // bottoms, round the bend top and bottom, and up both arms' ends: one run all the way round,
    // its two bends 13 mm round a quarter turn. A bend's edge may come in more than one piece (the
    // kernel can split the cylinder's edge at its seam): the pieces follow each other in the run.
    let (inside, outside) = (flanged(10.0, 13.0), flanged(14.0, 17.0));
    let joints = find_joints_among(&[&inside, &outside], DEFAULT_REACH_MM).unwrap();
    assert!(joints.iter().all(|j| j.joint.kind == JointKind::Flush), "{joints:?}");
    let bends: Vec<&RunArc> = joints.iter().filter_map(|j| j.joint.arc.as_ref()).collect();
    assert!(!bends.is_empty(), "{joints:?}");
    bends.iter().for_each(|b| close(b.radius, 13.0));
    close(bends.iter().map(|b| b.sweep).sum(), std::f64::consts::PI);
    // Straight: both arms' tops and bottoms, and the two flange ends.
    assert_eq!(joints.iter().filter(|j| j.joint.arc.is_none()).count(), 6, "{joints:?}");
    let runs = joined_runs(&joints, 1e-6);
    assert_eq!(runs.len(), 1, "{runs:?}");
    let mut all: Vec<usize> = runs[0].iter().map(|&(i, _)| i).collect();
    all.sort_unstable();
    assert_eq!(all, (0..joints.len()).collect::<Vec<_>>());
    // Two bends, each a stretch of arc pieces a quarter turn round between two straight runs.
    let run = &runs[0];
    let arc = |n: usize| joints[run[n % run.len()].0].joint.arc.as_ref();
    let Some(start) = (0..run.len()).find(|&n| arc(n).is_none()) else { panic!("no straight run: {run:?}") };
    let mut turns = Vec::new();
    let mut turn: Option<f64> = None;
    for n in start + 1..=start + run.len() {
        match (arc(n), turn) {
            (Some(a), t) => turn = Some(t.unwrap_or(0.0) + a.sweep),
            (None, Some(t)) => {
                turns.push(t);
                turn = None;
            }
            (None, None) => {}
        }
    }
    assert_eq!(turns.len(), 2, "{run:?}");
    turns.iter().for_each(|&t| close(t, std::f64::consts::FRAC_PI_2));
    // Welds go only on the straight runs for now; the bends wait for the edge weld along a run.
    let welds = welds_of("edge", &joints, &[&inside, &outside], &["Inside", "Outside"]);
    let of = |bent: bool| joints.iter().enumerate().filter(|(_, j)| j.joint.arc.is_some() == bent).map(|(i, _)| i).collect::<Vec<_>>();
    let round: Vec<usize> = welds.not_applied.iter().filter(|(_, why)| *why == NotApplied::RoundABend).map(|&(i, _)| i).collect();
    assert_eq!(round, of(true));
    // Every straight run gets its weld.
    let mut welded: Vec<usize> = welds.welds.iter().map(|(i, _)| *i).collect();
    welded.sort_unstable();
    welded.dedup();
    assert_eq!(welded, of(false), "{:?}", welds.not_applied);
}

#[test]
fn a_tab_through_a_slot_has_its_sides_on_both_faces_and_no_corner_in_the_clearance() {
    // A 20 × 6 tab through a 6 mm plate, sticking out 3 mm on top, the slot `c` wider all round
    // (T264): the tab's four sides on the top and on the bottom face, each across the clearance;
    // the tab's upright edges in the slot face its ends across the clearance, no room for a weld.
    for c in [0.0, 0.3, 1.0] {
        let plate = cuboid([-30.0, -30.0, -6.0], [30.0, 30.0, 0.0]);
        let slot = cuboid([-10.0 - c, -3.0 - c, -7.0], [10.0 + c, 3.0 + c, 1.0]);
        let plate = boolean(&plate, &slot, BoolOp::Cut).unwrap().unwrap();
        let tab = cuboid([-10.0, -3.0, -40.0], [10.0, 3.0, 3.0]);
        let joints = find_joints([&plate, &tab], DEFAULT_REACH_MM).unwrap();
        assert!(joints.iter().all(|j| j.kind == JointKind::InsideCorner), "clearance {c}: {joints:?}");
        for z in [0.0, -6.0] {
            let mut l: Vec<f64> = joints.iter().filter(|j| j.path.iter().all(|p| (p[2] - z).abs() < 1e-6)).map(length).collect();
            l.sort_by(f64::total_cmp);
            assert_eq!(l.len(), 4, "clearance {c}, face at {z}: {joints:?}");
            l.iter().zip([6.0, 6.0, 20.0, 20.0]).for_each(|(&got, want)| close(got, want));
        }
        assert_eq!(joints.len(), 8, "clearance {c}: {joints:?}");
        joints.iter().flat_map(|j| j.gap).for_each(|g| close(g, c));
    }
}

#[test]
fn a_leaning_plate_sunk_into_the_base_keeps_its_sharp_and_its_open_corner() {
    // A 4 mm plate leaning 30° off upright, its foot sunk 4 mm into the base: along its foot a
    // 60° corner 4 deep, along its other bottom edge a 120° corner 2 deep. Each is found whole:
    // the corner is looked into `reach` off both faces past the overlap, whatever its angle, and
    // the overlap is left for the weld to judge.
    let base = cuboid(BASE.0, BASE.1);
    let upright = cuboid([-20.0, 0.0, -4.0], [20.0, 4.0, 36.0]);
    let m = affine::rotation([0.0, 0.0, -4.0], [1.0, 0.0, 0.0], 30f64.to_radians()).unwrap();
    let plate = transform_matrix(&upright, m).unwrap();
    let joints = find_joints([&base, &plate], DEFAULT_REACH_MM).unwrap();
    let top = PartFace { part: 0, face: face(&base, [0.0, 0.0, 1.0]) };
    for deep in [-4.0, -2.0] {
        let along: Vec<&FoundJoint> = joints.iter().filter(|j| j.faces[0] == top && j.gap.iter().all(|&g| (g - deep).abs() < 1e-6)).collect();
        assert_eq!(along.len(), 1, "the corner {deep} deep: {joints:?}");
        close(length(along[0]), 40.0);
    }
}
