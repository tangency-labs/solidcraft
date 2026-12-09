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
    let (ra, rb) = (base.record().clone(), wall.record().clone());
    for (i, w) in &front {
        // Saved and read back with its stretch.
        let saved: WeldSettings = serde_json::from_value(serde_json::to_value(w).unwrap()).unwrap();
        assert_eq!(&saved, w);
        let joint = joint_of(&saved, [&base, &wall], DEFAULT_REACH_MM).unwrap().unwrap();
        close(length(&joint), 55.0);
        for (got, want) in joint.path.iter().zip(joints[*i].joint.path) {
            assert!(Vec3::from(*got).dist(Vec3::from(want)) < 1e-6, "{got:?} against {want:?}");
        }
        let options = solidcraft_kernel::FillOptions { face: solidcraft_kernel::Contour::Flat, second_face: None, depth: None };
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
    assert_eq!((base.record(), wall.record()), (&ra, &rb), "a part changed");
    // A weld on the whole run saves no stretch.
    let whole = welds.welds.iter().find(|(i, _)| joints[*i].stretch.is_none()).unwrap();
    assert!(serde_json::to_value(&whole.1).unwrap().get("stretch").is_none());
}
