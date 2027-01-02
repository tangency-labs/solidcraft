//! Snap points (#5881): the centres, middles and ends edges and faces offer. Every expected
//! point is worked out by hand from the part's dimensions.

use solidcraft_geom::prelude::*;
use std::f64::consts::{FRAC_1_SQRT_2, PI};

use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_kernel::api::record::Vec3;

use crate::snap::{SnapKind, SnapPoint, SnapSource, snap_points, snap_points_from};
use crate::{Sel, Session};

fn run(s: &mut Session, id: &str, p: Value) {
    if let Err(e) = s.execute(id, &p) {
        panic!("{id} {p}: {e}");
    }
}

/// A 60 × 40 × 10 plate with a Ø6 hole at (15, 20) and a Ø8 hole at (45, 20).
fn plate() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10}));
    run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 12, "base": [15, 20, -1], "operation": "cut"}));
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 12, "base": [45, 20, -1], "operation": "cut"}));
    s
}

fn sel(v: Value) -> Sel {
    serde_json::from_value(v).unwrap()
}

/// The first mesh edge all of whose points satisfy `on`, as a pick.
fn edge(s: &Session, on: impl Fn(Vec3) -> bool) -> Sel {
    let st = s.model.state();
    let b = st.bodies.first().unwrap();
    let m = b.mesh();
    let (i, e) = m.edges.iter().enumerate().find(|(_, e)| e.iter().all(|p| on(*p))).unwrap();
    sel(json!({"type": "edge", "body": b.name, "index": i, "point": e[e.len() / 2]}))
}

/// The face all of whose triangle corners satisfy `on`, as a pick.
fn face(s: &Session, on: impl Fn(Vec3) -> bool) -> Sel {
    let st = s.model.state();
    let b = st.bodies.first().unwrap();
    let m = b.mesh();
    let n = m.tri_face.iter().map(|f| *f as usize + 1).max().unwrap();
    let tris = |f: usize| -> Vec<[Vec3; 3]> {
        m.triangles.iter().zip(&m.tri_face).filter(|(_, tf)| **tf as usize == f).filter_map(|(t, _)| m.tri(t)).collect()
    };
    let f = (0..n).find(|&f| !tris(f).is_empty() && tris(f).iter().all(|t| t.iter().all(|p| on(*p)))).unwrap();
    sel(json!({"type": "face", "body": b.name, "index": f, "point": tris(f)[0][0]}))
}

/// The points of one kind, in the order given.
fn of(points: &[SnapPoint], kind: SnapKind) -> Vec<Vec3> {
    points.iter().filter(|p| p.kind == kind).map(|p| p.at).collect()
}

/// Whether `got` holds exactly the `want` points (any order), each within `tol`.
fn same(got: &[Vec3], want: &[Vec3], tol: f64) -> bool {
    got.len() == want.len() && want.iter().all(|w| got.iter().any(|g| g.dist(*w) <= tol))
}

#[test]
fn a_hole_offers_the_centres_of_its_ends_and_its_rim_its_centre() {
    let s = plate();
    let wall = face(&s, |p| ((p - Vec3::new(15.0, 20.0, p.z)).len() - 3.0).abs() < 1e-3);
    let got = snap_points(&s, &wall);
    assert!(same(&of(&got, SnapKind::Centre), &[Vec3::new(15.0, 20.0, 0.0), Vec3::new(15.0, 20.0, 10.0)], 1e-6), "{got:?}");
    assert_eq!(got.len(), 2, "only the two centres: {got:?}");

    let rim = edge(&s, |p| (p.z - 10.0).abs() < 1e-9 && ((p - Vec3::new(45.0, 20.0, 10.0)).len() - 4.0).abs() < 1e-3);
    let got = snap_points(&s, &rim);
    assert!(same(&of(&got, SnapKind::Centre), &[Vec3::new(45.0, 20.0, 10.0)], 1e-6), "{got:?}");
    assert_eq!(got.len(), 1, "a whole circle offers only its centre: {got:?}");
    assert!(got.iter().all(|p| p.body == "Body1"), "{got:?}");
}

#[test]
fn a_straight_edge_offers_its_ends_and_middle() {
    let s = plate();
    let front = edge(&s, |p| p.y.abs() < 1e-9 && (p.z - 10.0).abs() < 1e-9);
    let got = snap_points(&s, &front);
    assert!(same(&of(&got, SnapKind::End), &[Vec3::new(0.0, 0.0, 10.0), Vec3::new(60.0, 0.0, 10.0)], 1e-9), "{got:?}");
    assert!(same(&of(&got, SnapKind::Middle), &[Vec3::new(30.0, 0.0, 10.0)], 1e-9), "{got:?}");
}

#[test]
fn a_flat_face_offers_its_centre_corners_edge_middles_and_hole_centres() {
    let s = plate();
    let top = face(&s, |p| (p.z - 10.0).abs() < 1e-9);
    // The plate's area less the two holes, each holding its area at its centre.
    let (a, h6, h8) = (60.0 * 40.0, PI * 9.0, PI * 16.0);
    let x = (a * 30.0 - h6 * 15.0 - h8 * 45.0) / (a - h6 - h8);
    let got = snap_points(&s, &top);
    // The holes' circles are tessellated, so their areas are a little off.
    assert!(same(&of(&got, SnapKind::FaceCentre), &[Vec3::new(x, 20.0, 10.0)], 0.02), "want x = {x}: {got:?}");
    let at = |x: f64, y: f64| Vec3::new(x, y, 10.0);
    let corners = [at(0.0, 0.0), at(60.0, 0.0), at(60.0, 40.0), at(0.0, 40.0)];
    assert!(same(&of(&got, SnapKind::End), &corners, 1e-9), "the four corners, none on a hole's seam: {got:?}");
    let middles = [at(30.0, 0.0), at(60.0, 20.0), at(30.0, 40.0), at(0.0, 20.0)];
    assert!(same(&of(&got, SnapKind::Middle), &middles, 1e-9), "{got:?}");
    assert!(same(&of(&got, SnapKind::Centre), &[at(15.0, 20.0), at(45.0, 20.0)], 1e-9), "both holes' centres: {got:?}");
    assert_eq!(got.len(), 11, "{got:?}");
}

#[test]
fn a_flat_faces_points_say_which_face_and_edge_they_came_from() {
    let s = plate();
    let top = face(&s, |p| (p.z - 10.0).abs() < 1e-9);
    let Sel::Face { point: pick, .. } = top else { panic!("the top is a face pick") };
    let got = snap_points_from(&s, &top);
    assert!(got.iter().all(|(_, from)| from.face == Some(pick)), "{got:?}");
    assert!(got.iter().all(|(_, from)| from.normal.is_some_and(|n| n.dist(Vec3::Z) < 1e-12)), "out of the material: {got:?}");
    let source = |want: Vec3| got.iter().find(|(p, _)| p.at.dist(want) < 1e-9).map(|(_, from)| from.edge);
    // The face's centre belongs to no edge; a middle to its own edge; a corner to an edge that
    // starts there; a hole's centre to its rim.
    assert_eq!(got.iter().find(|(p, _)| p.kind == SnapKind::FaceCentre).map(|(_, from)| from.edge), Some(None));
    assert_eq!(source(Vec3::new(30.0, 0.0, 10.0)), Some(Some(Vec3::new(30.0, 0.0, 10.0))));
    let corner = source(Vec3::ZERO + Vec3::new(0.0, 0.0, 10.0)).flatten().unwrap();
    assert!([Vec3::new(30.0, 0.0, 10.0), Vec3::new(0.0, 20.0, 10.0)].iter().any(|m| m.dist(corner) < 1e-9), "{corner:?}");
    let rim = source(Vec3::new(45.0, 20.0, 10.0)).flatten().unwrap();
    assert!((rim.dist(Vec3::new(45.0, 20.0, 10.0)) - 4.0).abs() < 1e-9 && (rim.z - 10.0).abs() < 1e-9, "{rim:?}");

    let bottom = face(&s, |p| p.z.abs() < 1e-9);
    let got = snap_points_from(&s, &bottom);
    assert!(got.iter().all(|(_, from)| from.normal.is_some_and(|n| n.dist(-Vec3::Z) < 1e-12)), "{got:?}");

    let front = edge(&s, |p| p.y.abs() < 1e-9 && (p.z - 10.0).abs() < 1e-9);
    let Sel::Edge { point, .. } = front else { panic!("the front is an edge pick") };
    let got = snap_points_from(&s, &front);
    assert!(got.iter().all(|(_, from)| *from == SnapSource { edge: Some(point), ..SnapSource::default() }), "{got:?}");
}

#[test]
fn a_face_with_a_hundred_holes_offers_every_centre() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 110, "width": 110, "height": 5}));
    run(&mut s, "solid.cylinder", json!({"radius": 2, "height": 7, "base": [10, 10, -1], "operation": "cut", "name": "Hole"}));
    run(
        &mut s,
        "solid.pattern.rectangular",
        json!({"features": ["Hole"], "dir1": [1, 0, 0], "count1": 10, "spacing1": 10, "dir2": [0, 1, 0], "count2": 10, "spacing2": 10}),
    );
    let top = face(&s, |p| (p.z - 5.0).abs() < 1e-9);
    let got = snap_points(&s, &top);
    let want: Vec<Vec3> = (0..100).map(|k| Vec3::new(10.0 + 10.0 * f64::from(k % 10), 10.0 + 10.0 * f64::from(k / 10), 5.0)).collect();
    assert!(same(&of(&got, SnapKind::Centre), &want, 1e-9), "{} centres: {got:?}", of(&got, SnapKind::Centre).len());
    assert_eq!(of(&got, SnapKind::End).len(), 4, "the plate's corners only: {got:?}");
}

#[test]
fn a_rounded_outline_offers_its_tangent_corners_and_its_rounds_centres() {
    // A 40 × 40 tube end: 4 mm rounds outside, a sharp 34 × 34 opening inside.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 20}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 10], [40, 0, 10], [40, 40, 10], [0, 40, 10]], "radius": 4}));
    run(&mut s, "solid.box", json!({"corner": [3, 3, -1], "length": 34, "width": 34, "height": 22, "operation": "cut"}));
    let top = face(&s, |p| (p.z - 20.0).abs() < 1e-9);
    let got = snap_points(&s, &top);
    let at = |x: f64, y: f64| Vec3::new(x, y, 20.0);
    let rounds = [at(4.0, 4.0), at(36.0, 4.0), at(36.0, 36.0), at(4.0, 36.0)];
    assert!(same(&of(&got, SnapKind::Centre), &rounds, 1e-9), "{got:?}");
    let mut ends: Vec<Vec3> = [(4.0, 0.0), (36.0, 0.0), (40.0, 4.0), (40.0, 36.0), (36.0, 40.0), (4.0, 40.0), (0.0, 36.0), (0.0, 4.0)]
        .into_iter()
        .map(|(x, y)| at(x, y))
        .collect();
    ends.extend([at(3.0, 3.0), at(37.0, 3.0), at(37.0, 37.0), at(3.0, 37.0)]);
    assert!(same(&of(&got, SnapKind::End), &ends, 1e-9), "where each round meets a side, and the opening's corners: {got:?}");
    let middles = [at(20.0, 0.0), at(40.0, 20.0), at(20.0, 40.0), at(0.0, 20.0), at(20.0, 3.0), at(37.0, 20.0), at(20.0, 37.0), at(3.0, 20.0)];
    assert!(same(&of(&got, SnapKind::Middle), &middles, 1e-9), "{got:?}");
}

fn slot_plate(start: [i32; 2], end: [i32; 2]) -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length":50,"width":42,"height":3,"corner":[-12,-12,0]}));
    run(&mut s, "sketch.create", json!({"plane":"XY","offset":3}));
    run(&mut s, "sketch.slot.center_to_center", json!({"p0":start,"p1":end,"width":6}));
    run(&mut s, "sketch.finish", json!({}));
    run(&mut s, "solid.extrude", json!({"distance":3,"direction":"negative","operation":"cut","profiles":"all"}));
    s
}

#[test]
fn joint_slot_middle_keeps_both_end_centres_and_takes_the_selected_rim_normal() {
    let s = slot_plate([12, 16], [0, 0]);
    for (z, normal) in [(0.0, -Vec3::Z), (3.0, Vec3::Z)] {
        let rim = face(&s, |p| (p.z - z).abs() < 1e-9);
        let ordinary = snap_points_from(&s, &rim);
        let slots = crate::snap::joint_slot_points(&s, &rim, &ordinary);
        let [slot] = slots.as_slice() else { panic!("{slots:?}") };
        for end in [Vec3::new(0.0, 0.0, z), Vec3::new(12.0, 16.0, z)] {
            assert!(ordinary.iter().any(|(p, _)| p.kind == SnapKind::Centre && p.at.dist(end) < 1e-9));
        }
        let (p, source) = (&slot.point, &slot.source);
        assert_eq!(p.kind, SnapKind::Middle);
        assert!(p.at.dist(Vec3::new(6.0, 8.0, z)) < 1e-9, "{p:?}");
        assert!(source.normal.unwrap().dist(normal) < 1e-9);
        assert!(source.face.is_some() && source.edge.is_none());
        assert_eq!(slot.sketch_point(&s, &[]).is_some(), z == 3.0, "only the top lies on the sketch");
    }
}

#[test]
fn joint_slot_middle_rejects_a_missing_wall_and_leaves_ordinary_points_fixed() {
    let mut s = slot_plate([12, 16], [0, 0]);
    let rim = face(&s, |p| p.z.abs() < 1e-9);
    let slots = crate::snap::joint_slot_points(&s, &rim, &snap_points_from(&s, &rim));
    let [slot] = slots.as_slice() else { panic!("{slots:?}") };
    let names = slot.source.slot_names(&s, &slot.point.body).unwrap();
    let mut origin = json!({"name":"Bottom","occurrence":0,"point":[6,8,0],"z":[0,0,-1]});
    run(&mut s, "joint.origin", origin.clone());
    let fixed = serde_json::to_value(&s.doc.assembly.origins[0].origin.snap).unwrap();
    assert!(fixed.get("slot_faces").is_none(), "{fixed}");
    origin["name"] = json!("Tracked");
    origin["slot_faces"] = json!(names);
    run(&mut s, "joint.origin", origin.clone());
    let mut lost = s.doc.assembly.origins[1].origin.clone();
    let solidcraft_doc::joints::Snap::Point { slot_faces: Some(faces), .. } = &mut lost.snap else { panic!("{lost:?}") };
    faces[2] = faces[1].clone();
    assert!(solidcraft_doc::joints::resolve_origin(&s.doc, &s.model.state(), &lost).is_err());
    origin["name"] = json!("Missing");
    origin["slot_faces"][2] = json!("F999999:missing");
    assert!(s.execute("joint.origin", &origin).is_err());
    origin["slot_faces"] = json!(["only one"]);
    assert!(s.execute("joint.origin", &origin).is_err());
    assert_eq!(s.doc.assembly.origins.len(), 2);
}

#[test]
fn joint_slot_middle_needs_one_closed_slot() {
    for (s, z) in [(plate(), 10.0), (slot_plate([-20, 0], [20, 0]), 3.0)] {
        let rim = face(&s, |p| (p.z - z).abs() < 1e-9);
        assert!(crate::snap::joint_slot_points(&s, &rim, &snap_points_from(&s, &rim)).is_empty());
    }
}

#[test]
fn a_moved_parts_face_offers_its_points_where_the_part_stands() {
    let mut s = plate();
    run(&mut s, "component.create", json!({"name": "Plate", "parent": "root", "activate": false}));
    run(&mut s, "component.move_bodies", json!({"bodies": ["Body1"], "component": "Plate"}));
    run(&mut s, "occurrence.ground", json!({"occurrence": "Plate:1", "grounded": false}));
    run(&mut s, "occurrence.move", json!({"occurrence": "Plate:1", "translate": [100, 0, 30]}));
    let st = s.world_state().unwrap();
    let b = st.bodies.first().unwrap();
    let m = b.mesh();
    // The face on top, now at z = 40: the plate moved 100 along x and 30 up.
    let on_top = |f: &u32| {
        m.triangles
            .iter()
            .zip(&m.tri_face)
            .filter(|(_, tf)| *tf == f)
            .filter_map(|(t, _)| m.tri(t))
            .all(|t| t.iter().all(|p| (p.z - 40.0).abs() < 1e-9))
    };
    let f = m.tri_face.iter().copied().find(on_top).unwrap();
    let pick = m.triangles.iter().zip(&m.tri_face).find(|(_, tf)| **tf == f).and_then(|(t, _)| m.tri(t)).unwrap()[0];
    let top = sel(json!({"type": "face", "body": b.name, "index": f, "point": pick}));
    let got = snap_points_from(&s, &top);
    let placed = |x: f64, y: f64| Vec3::new(x + 100.0, y, 40.0);
    let corners = [placed(0.0, 0.0), placed(60.0, 0.0), placed(60.0, 40.0), placed(0.0, 40.0)];
    let points: Vec<_> = got.iter().map(|(p, _)| p.clone()).collect();
    assert!(same(&of(&points, SnapKind::End), &corners, 1e-9), "{got:?}");
    assert!(same(&of(&points, SnapKind::Centre), &[placed(15.0, 20.0), placed(45.0, 20.0)], 1e-9), "{got:?}");
    assert!(got.iter().all(|(_, from)| from.normal.is_some_and(|n| n.dist(Vec3::Z) < 1e-12)), "{got:?}");
}

#[test]
fn an_arc_offers_its_centre_ends_and_middle() {
    // A Ø20 cylinder cut at the corner (60, 40) leaves a quarter circle about it on the top.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10}));
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 12, "base": [60, 40, -1], "operation": "cut"}));
    let c = Vec3::new(60.0, 40.0, 10.0);
    let arc = edge(&s, |p| (p.z - 10.0).abs() < 1e-9 && ((p - c).len() - 10.0).abs() < 1e-3);
    let got = snap_points(&s, &arc);
    assert!(same(&of(&got, SnapKind::Centre), &[c], 1e-6), "{got:?}");
    assert!(same(&of(&got, SnapKind::End), &[Vec3::new(50.0, 40.0, 10.0), Vec3::new(60.0, 30.0, 10.0)], 1e-6), "{got:?}");
    let mid = Vec3::new(60.0 - 10.0 * FRAC_1_SQRT_2, 40.0 - 10.0 * FRAC_1_SQRT_2, 10.0);
    assert!(same(&of(&got, SnapKind::Middle), &[mid], 1e-6), "the exact middle of the arc, not of its chord: {got:?}");
}

#[test]
fn a_sphere_offers_its_centre_and_a_vertex_itself() {
    let mut s = Session::default();
    run(&mut s, "solid.sphere", json!({"radius": 7, "center": [5, -3, 12]}));
    let ball = face(&s, |_| true);
    let got = snap_points(&s, &ball);
    assert_eq!(got.iter().map(|p| p.kind).collect::<Vec<_>>(), [SnapKind::Centre], "{got:?}");
    assert!(got[0].at.dist(Vec3::new(5.0, -3.0, 12.0)) < 1e-6, "{got:?}");

    let v = sel(json!({"type": "vertex", "body": "Body1", "point": [1, 2, 3]}));
    let got = snap_points(&s, &v);
    assert_eq!(got, [SnapPoint { at: Vec3::new(1.0, 2.0, 3.0), kind: SnapKind::Vertex, body: "Body1".into() }]);
}

#[test]
fn things_without_points_offer_none() {
    let s = plate();
    for v in [
        json!({"type": "body", "name": "Body1"}),
        json!({"type": "plane", "name": "XY"}),
        json!({"type": "edge", "body": "Nope", "index": 0, "point": [0, 0, 0]}),
    ] {
        assert!(snap_points(&s, &sel(v.clone())).is_empty(), "{v}");
    }
}

#[test]
fn a_round_faces_end_centres_point_out_of_their_ends() {
    let s = plate();
    let wall = face(&s, |p| ((p - Vec3::new(15.0, 20.0, p.z)).len() - 3.0).abs() < 1e-3);
    let got = snap_points_from(&s, &wall);
    let normal_at = |z: f64| got.iter().find(|(p, _)| p.at.dist(Vec3::new(15.0, 20.0, z)) < 1e-6).and_then(|(_, from)| from.normal);
    assert!(normal_at(0.0).is_some_and(|n| n.dist(-Vec3::Z) < 1e-9), "the bottom end, out of the plate's bottom: {got:?}");
    assert!(normal_at(10.0).is_some_and(|n| n.dist(Vec3::Z) < 1e-9), "the top end, out of its top: {got:?}");
}

#[test]
fn a_hole_centred_on_its_face_is_both_the_faces_centre_and_the_holes() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10}));
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 12, "base": [30, 20, -1], "operation": "cut"}));
    let top = face(&s, |p| (p.z - 10.0).abs() < 1e-9);
    let got = snap_points_from(&s, &top);
    let at = Vec3::new(30.0, 20.0, 10.0);
    let here: Vec<_> = got.iter().filter(|(p, _)| p.at.dist(at) < 0.02).collect();
    assert_eq!(here.iter().map(|(p, _)| p.kind).collect::<Vec<_>>(), [SnapKind::FaceCentre, SnapKind::Centre], "{got:?}");
    // Only the hole's centre keeps its rim: a point on the circle of radius 4 about it.
    assert!(here[0].1.edge.is_none(), "{:?}", here[0]);
    let rim = here[1].1.edge.unwrap();
    assert!((rim.dist(at) - 4.0).abs() < 1e-9 && (rim.z - 10.0).abs() < 1e-9, "{rim:?}");
}

#[test]
fn a_washers_two_rims_keep_a_centre_each() {
    // A Ø20 × 5 disc with a Ø8 hole through its middle: its top is a washer.
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 10, "height": 5, "base": [0, 0, 0]}));
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 7, "base": [0, 0, -1], "operation": "cut"}));
    let top = face(&s, |p| (p.z - 5.0).abs() < 1e-9);
    let got = snap_points_from(&s, &top);
    let at = Vec3::new(0.0, 0.0, 5.0);
    let mut radii: Vec<f64> = got
        .iter()
        .filter(|(p, _)| p.kind == SnapKind::Centre && p.at.dist(at) < 1e-9)
        .filter_map(|(p, from)| from.edge.map(|e| e.dist(p.at)))
        .collect();
    radii.sort_by(f64::total_cmp);
    assert!(radii.len() == 2 && (radii[0] - 4.0).abs() < 1e-9 && (radii[1] - 10.0).abs() < 1e-9, "one centre per rim: {got:?}");
}

#[test]
fn a_washer_far_from_the_origin_keeps_both_its_rims() {
    // Rims of 4 and 4.05 around (60000, 0, 5): 60 m out, the place's own tolerance is wider than
    // the 0.05 between them, so the rims are told apart by their radii.
    let mut s = Session::default();
    run(&mut s, "solid.cylinder", json!({"radius": 4.05, "height": 5, "base": [60000, 0, 0]}));
    run(&mut s, "solid.cylinder", json!({"radius": 4, "height": 7, "base": [60000, 0, -1], "operation": "cut"}));
    let top = face(&s, |p| (p.z - 5.0).abs() < 1e-9);
    let got = snap_points_from(&s, &top);
    let at = Vec3::new(60000.0, 0.0, 5.0);
    let mut radii: Vec<f64> = got
        .iter()
        .filter(|(p, _)| p.kind == SnapKind::Centre && p.at.dist(at) < 1e-6)
        .filter_map(|(p, from)| from.edge.map(|e| e.dist(p.at)))
        .collect();
    radii.sort_by(f64::total_cmp);
    assert!(radii.len() == 2 && (radii[0] - 4.0).abs() < 1e-6 && (radii[1] - 4.05).abs() < 1e-6, "one centre per rim: {radii:?} in {got:?}");
}

#[test]
fn nearby_holes_far_from_the_origin_keep_a_centre_each() {
    // Two Ø0.02 holes whose centres are 0.05 apart, 60 m out: a tolerance that grew with the
    // distance from the origin like the radii's would make them one.
    let rim = |c: Vec3| crate::snap::SnapSource { edge: Some(c + Vec3::new(0.01, 0.0, 0.0)), ..crate::snap::SnapSource::default() };
    let (a, b) = (Vec3::new(60000.0, 0.0, 5.0), Vec3::new(60000.05, 0.0, 5.0));
    let found = vec![(a, SnapKind::Centre, rim(a)), (b, SnapKind::Centre, rim(b))];
    let got = crate::snap::merged(found, "Body1");
    assert_eq!(got.iter().map(|(p, _)| p.at).collect::<Vec<_>>(), [a, b], "{got:?}");
    // A point found twice, rounded a little differently, is still one.
    let twice = vec![(a, SnapKind::End, rim(a)), (a + Vec3::new(1e-9, 0.0, 0.0), SnapKind::End, rim(a))];
    assert_eq!(crate::snap::merged(twice, "Body1").len(), 1);
}

/// Where the kernel joins two pieces of one edge (a ball's seam ending on a rim, #18508) the
/// pick finds no vertex, and an edge's snap points offer no end there either: for a ball cut by
/// a slot, its seam ends on the x = 7 wall's rim at `(7, 0, 12.5 − √(12.5² − 7²))`; for a ball
/// with its top cut off level, on the ring of pieces at z = 15.
#[test]
fn an_edge_a_balls_seam_splits_offers_no_end_where_its_pieces_meet() {
    let slot = json!({"corner": [-7, -30, -4.5], "length": 14, "width": 60, "height": 9, "operation": "cut"});
    let cap = json!({"corner": [-20, -20, 15], "length": 40, "width": 40, "height": 15, "operation": "cut"});
    let seam_end = Vec3::new(7.0, 0.0, 12.5 - (12.5f64 * 12.5 - 49.0).sqrt());
    for (name, cut) in [("slot", slot), ("cap", cap)] {
        let mut s = Session::default();
        run(&mut s, "solid.sphere", json!({"radius": 12.5, "center": [0, 0, 12.5]}));
        run(&mut s, "solid.box", cut);
        let st = s.model.state();
        let b = st.bodies.first().unwrap();
        let m = b.mesh();
        let ends = b.running_on();
        let inside: Vec<Vec3> = (0..m.edges.len())
            .flat_map(|i| [(i, 0), (i, 1)])
            .filter(|&(i, k)| ends.at(i, k))
            .filter_map(|(i, k)| if k == 0 { m.edges[i].first() } else { m.edges[i].last() }.copied())
            .collect();
        assert!(!inside.is_empty(), "{name}: the seam ends on a rim");
        if name == "slot" {
            assert!(inside.iter().any(|p| p.dist(seam_end) < 1e-6), "{name}: {inside:?}");
        }
        for (i, e) in m.edges.iter().enumerate().filter(|(i, _)| m.edge_pickable(*i)) {
            let got = snap_points(&s, &sel(json!({"type": "edge", "body": b.name, "index": i, "point": e[e.len() / 2]})));
            let at_join: Vec<Vec3> = of(&got, SnapKind::End).into_iter().filter(|p| inside.iter().any(|q| q.dist(*p) < 1e-6)).collect();
            assert!(at_join.is_empty(), "{name}, edge {i}: an end where two pieces meet {at_join:?} in {got:?}");
        }
    }
}

/// The plate with its four upright edges rounded.
fn rounded_plate() -> Session {
    let mut s = plate();
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 5], [60, 0, 5], [0, 40, 5], [60, 40, 5]], "radius": 4}));
    s
}

/// Hovering a round reads the surface of that face only. It read every face's of the body, to
/// find a slot the round could be one end of, which no snap point needs: seconds on a body of
/// complex fillets (#30787).
#[test]
fn hovering_a_round_reads_no_other_faces_surface() {
    use crate::cmd::measure_sel::{measured_shape, surfaces_read};
    let s = rounded_plate();
    let faces = s.model.state().bodies[0].body.face_count();
    let round = face(&s, |p| p.x <= 4.0 + 1e-9 && p.y <= 4.0 + 1e-9);
    let before = surfaces_read();
    let points = snap_points(&s, &round);
    assert_eq!(surfaces_read() - before, 2, "the round's own, for its shape and its ends' centres");
    assert_eq!(points.len(), 2, "the centres of its two ends: {points:?}");
    let before = surfaces_read();
    assert!(measured_shape(&s, &round).is_some());
    assert!(surfaces_read() - before > faces, "a measurement looks for the slot");
}

/// The shape a hover asks for is the one a measurement finds, on every face and edge.
#[test]
fn a_hovered_shape_is_the_measured_one() {
    use crate::cmd::measure_sel::measured_shape;
    use crate::cmd::shape_of;
    let s = rounded_plate();
    let st = s.model.state();
    let b = &st.bodies[0];
    let m = b.mesh();
    for index in 0..b.body.face_count() {
        let sel = Sel::Face { body: b.name.clone(), index, point: Vec3::ZERO };
        assert_eq!(shape_of(&s, &sel), measured_shape(&s, &sel), "face {index}");
    }
    for (index, e) in m.edges.iter().enumerate() {
        let sel = Sel::Edge { body: b.name.clone(), index, point: e[e.len() / 2] };
        assert!(shape_of(&s, &sel).is_some());
        assert_eq!(shape_of(&s, &sel), measured_shape(&s, &sel), "edge {index}");
    }
}

/// The bore is cut through ten millimetres of material, not the full 12 mm of the cutter.
#[test]
fn placement_snaps_use_the_trimmed_cylinders_axial_middle() {
    let s = plate();
    let wall = face(&s, |p| ((p - Vec3::new(15.0, 20.0, p.z)).len() - 3.0).abs() < 1e-3);
    let found = crate::snap::placement_points_from(&s, &wall);
    assert_eq!(found.len(), 3, "{found:?}");
    let (mid, source) = found.iter().find(|(p, _)| p.kind == SnapKind::AxisMiddle).unwrap();
    assert!(mid.at.dist(Vec3::new(15., 20., 5.)) < 1e-9);
    assert!(source.normal.unwrap().z.abs() > 1.0 - 1e-9);
    assert!(source.face.is_some() && source.edge.is_none());
    assert_eq!(mid.body, "Body1");
    let end_centres: Vec<_> = found.iter().filter(|(p, _)| p.kind == SnapKind::Centre).map(|(p, _)| p.at).collect();
    assert!(same(&end_centres, &[Vec3::new(15., 20., 0.), Vec3::new(15., 20., 10.)], 1e-9));
    let flat = face(&s, |p| (p.z - 10.0).abs() < 1e-9);
    assert_eq!(crate::snap::placement_points_from(&s, &flat), snap_points_from(&s, &flat));
}

/// The points of a face need no edge's exact length: only a measurement shows a perimeter. The rims
/// where two round bores cross are splines, whose length is worked out step by step along them, and a
/// drag in Assemble mode reads up to 1,800 faces when it begins: seconds on a few threaded screws
/// (#35177).
#[test]
fn the_points_of_a_face_work_out_no_edge_length() {
    use crate::cmd::measure_sel::measured_shape;
    use crate::tests::exact_edge_lengths::take;
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 40}));
    run(&mut s, "solid.cylinder", json!({"radius": 9, "height": 50, "base": [30, 20, -5], "axis": "Z", "operation": "cut"}));
    run(&mut s, "solid.cylinder", json!({"radius": 6, "height": 50, "base": [30, -5, 20], "axis": "Y", "operation": "cut"}));
    let (name, faces) = {
        let st = s.model.state();
        (st.bodies[0].name.clone(), st.bodies[0].body.face_count())
    };
    let each: Vec<Sel> = (0..faces).map(|index| Sel::Face { body: name.clone(), index, point: Vec3::ZERO }).collect();
    take();
    let points: usize = each.iter().map(|sel| snap_points_from(&s, sel).len()).sum();
    assert_eq!(take(), 0, "no exact length for a face's points");
    assert!(points >= 6 * 9, "each flat face gives its centre, corners and middles: {points}");
    assert!(each.iter().all(|sel| measured_shape(&s, sel).is_some()));
    assert!(take() > 0, "a measurement does work out the crossing rims' lengths");
}
