//! Joint origins on an edge of a face (its middle, or a corner) follow the face as it changes size.

use solidcraft_derive::json;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::Vec3;

use super::tests::{place, run};
use crate::Session;

/// A 2 mm panel `W` x 300 (W = 400) in component Panel, and a 20 x 10 x 6 bracket in component
/// Bracket, off to the side.
fn panel() -> Session {
    let mut s = Session::default();
    run(&mut s, "parameters.add", json!({"name": "W", "expression": "400 mm"}));
    run(&mut s, "component.create", json!({"name": "Panel"}));
    run(&mut s, "solid.box", json!({"length": "W", "width": 300, "height": 2, "corner": [0, 0, 0]}));
    run(&mut s, "component.activate", json!({"component": "root"}));
    run(&mut s, "component.create", json!({"name": "Bracket"}));
    run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 6, "corner": [0, 500, 0]}));
    s
}

/// The middle of the bracket's bottom face, where it is now.
fn bracket(s: &Session) -> Vec3 {
    place(s, "Bracket", Vec3::new(10.0, 505.0, 0.0))
}

fn near(a: Vec3, b: Vec3) -> bool {
    a.dist(b) < 1e-6
}

#[test]
fn a_part_set_in_from_a_corner_stays_there_as_the_panel_grows() {
    let mut s = panel();
    // The front right corner of the top face; the bracket 40 mm in along both edges.
    run(
        &mut s,
        "joint.create",
        json!({"type": "planar", "a": {"occurrence": "Panel", "edge": [200, 0, 2], "corner": [400, 0, 2]},
               "b": {"occurrence": "Bracket", "face": [10, 505, 0]}, "values": [40, 40, 0], "name": "Corner"}),
    );
    for w in [400.0, 600.0, 250.0, 1000.0] {
        run(&mut s, "parameters.change", json!({"name": "W", "expression": format!("{w} mm")}));
        assert!(near(bracket(&s), Vec3::new(w - 40.0, 40.0, 2.0)), "W {w}: {:?}", bracket(&s));
        assert_eq!(run(&mut s, "joint.solve", json!({}))["errors"], json!([]));
    }
    let snap = s.doc.assembly.joints.first().map(|j| j.a.snap.clone());
    assert!(
        matches!(&snap, Some(solidcraft_doc::joints::Snap::Edge { edge: Some(_), face: Some(_), corner: Some(_), .. })),
        "the edge, the face and the corner's other edge are kept by name: {snap:?}"
    );
}

#[test]
fn a_part_at_an_edges_middle_follows_it_and_the_face_can_be_chosen() {
    let mut s = panel();
    // The right edge of the top face: its middle is (W, 150, 2), y points into the face (−X).
    run(
        &mut s,
        "joint.create",
        json!({"type": "planar", "a": {"occurrence": "Panel", "edge": [400, 100, 2]},
               "b": {"occurrence": "Bracket", "face": [10, 505, 0]}, "values": [0, 40, 0], "name": "Mid"}),
    );
    for w in [400.0, 700.0, 320.0] {
        run(&mut s, "parameters.change", json!({"name": "W", "expression": format!("{w} mm")}));
        assert!(near(bracket(&s), Vec3::new(w - 40.0, 150.0, 2.0)), "W {w}: {:?}", bracket(&s));
    }
    // The same edge on the end face: z points out of the end (+X), y into it (down).
    run(&mut s, "joint.delete", json!({"joint": "Mid"}));
    run(
        &mut s,
        "joint.create",
        json!({"type": "rigid", "a": {"occurrence": "Panel", "edge": [320, 100, 2], "on": [320, 150, 1]},
               "b": {"occurrence": "Bracket", "face": [10, 505, 0]}, "name": "End"}),
    );
    assert!(near(bracket(&s), Vec3::new(320.0, 150.0, 2.0)), "{:?}", bracket(&s));
    // The bracket's bottom faces the end face: its top (6 mm up its own z) is out along +X.
    assert!(
        near(place(&s, "Bracket", Vec3::new(10.0, 505.0, 6.0)), Vec3::new(326.0, 150.0, 2.0)),
        "{:?}",
        place(&s, "Bracket", Vec3::new(10.0, 505.0, 6.0))
    );
}

#[test]
fn edge_origins_refuse_bad_picks_and_report_a_lost_edge() {
    let mut s = panel();
    let bad = |s: &mut Session, a: serde_json::Value| {
        s.execute("joint.create", &json!({"type": "rigid", "a": a, "b": {"occurrence": "Bracket", "face": [10, 505, 0]}})).unwrap_err().to_string()
    };
    // Not on an edge; a face the edge doesn't bound.
    assert!(bad(&mut s, json!({"occurrence": "Panel", "edge": [200, 150, 2]})).contains("no edge there"));
    assert!(bad(&mut s, json!({"occurrence": "Panel", "edge": [200, 0, 2], "on": [200, 150, 0]})).contains("doesn't bound"));
    // A design whose edge name no longer finds anything: the joint is left out with the reason.
    run(
        &mut s,
        "joint.create",
        json!({"type": "rigid", "a": {"occurrence": "Panel", "edge": [200, 0, 2]}, "b": {"occurrence": "Bracket", "face": [10, 505, 0]}, "name": "J"}),
    );
    let mut doc = (*s.doc).clone();
    if let Some(j) = doc.assembly.joints.first_mut()
        && let solidcraft_doc::joints::Snap::Edge { edge, .. } = &mut j.a.snap
    {
        *edge = Some("F999:nothing|F998:nowhere".into());
    }
    *s.doc_mut() = doc;
    let r = run(&mut s, "joint.solve", json!({}));
    assert!(r["errors"][0]["why"].as_str().is_some_and(|w| w.contains("no longer exists")), "{r}");
}

/// #44455: a pin of radius `r` first drawn at `x`, its rim on the rim of a hole of radius `R` in a 40 x 20 plate, both given
/// as edges. An `angle` of 180 puts the pin inside the rim; left out, the pin keeps the turn it has, which is inside when
/// both sides are picked in the same direction from their centres. Returns where the pin's axis stands.
fn pin_on_a_rim(s: &mut Session, (x, r): (f64, f64), rim: [f64; 3]) -> Vec3 {
    run(s, "parameters.add", json!({"name": "R", "expression": "4 mm"}));
    run(s, "parameters.add", json!({"name": "X", "expression": "30 mm"}));
    run(s, "component.create", json!({"name": "Base"}));
    run(s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 20, "height": 4, "body_name": "Plate"}));
    run(s, "solid.cylinder", json!({"base": ["X", 10, -1], "axis": [0, 0, 1], "radius": "R", "height": 6, "operation": "cut", "targets": ["Plate"]}));
    run(s, "component.activate", json!({"component": "root"}));
    run(s, "component.create", json!({"name": "Pin"}));
    run(s, "solid.cylinder", json!({"base": [x, 10, 0], "axis": [0, 0, 1], "radius": r, "height": 8, "operation": "new", "body_name": "Pin"}));
    run(s, "component.activate", json!({"component": "root"}));
    let mut joint =
        json!({"type": "rigid", "a": {"occurrence": "Pin", "edge": [x + r, 10, 0]}, "b": {"occurrence": "Base", "edge": rim}, "name": "J"});
    if rim != [34.0, 10.0, 4.0] {
        joint["angle"] = json!(180);
    }
    run(s, "joint.create", joint);
    place(s, "Pin", Vec3::new(x, 10.0, 0.0))
}

/// A rim given as an edge puts the part on the exact circle at the picked point, both sides facing their centres: a pin of
/// radius 3 at a hole of radius 4 stands 1 mm off the hole's axis, toward the pick, wherever it was drawn before. It
/// follows the hole as that grows and moves.
#[test]
fn a_rim_given_as_an_edge_sits_on_the_exact_circle_at_the_picked_point() {
    let half = std::f64::consts::FRAC_1_SQRT_2;
    for (x, r) in [(100.0, 3.0), (100.5, 3.0), (100.0, 2.9)] {
        for toward in [Vec3::X, -Vec3::X, Vec3::Y, Vec3::new(half, -half, 0.0)] {
            let mut s = Session::default();
            let rim = Vec3::new(30.0, 10.0, 4.0) + toward * 4.0;
            let at = pin_on_a_rim(&mut s, (x, r), [rim.x, rim.y, rim.z]);
            let gap = |hole: Vec3, radius: f64| hole + toward * (radius - r);
            let level = |p: Vec3| Vec3::new(p.x, p.y, 0.0);
            let hole = Vec3::new(30.0, 10.0, 0.0);
            assert!(near(level(at), gap(hole, 4.0)), "{x} {r} {toward:?}: {at:?}");
            run(&mut s, "parameters.change", json!({"name": "R", "expression": "4.2 mm"}));
            let grown = place(&s, "Pin", Vec3::new(x, 10.0, 0.0));
            assert!(near(level(grown), gap(hole, 4.2)), "{x} {r} {toward:?}, grown: {grown:?}");
            run(&mut s, "parameters.change", json!({"name": "X", "expression": "33 mm"}));
            let moved = place(&s, "Pin", Vec3::new(x, 10.0, 0.0));
            assert!(near(level(moved), gap(Vec3::new(33.0, 10.0, 0.0), 4.2)), "{x} {r} {toward:?}, moved: {moved:?}");
        }
    }
}

/// #44455: a joint saved before has no `round` and stays where its design was saved with it: half way along the rims'
/// displayed lines, so the axes aren't exactly 1 mm apart.
#[test]
fn a_joint_on_a_rim_saved_before_keeps_its_place() {
    let mut s = Session::default();
    pin_on_a_rim(&mut s, (100.0, 3.0), [34.0, 10.0, 4.0]);
    let mut doc = (*s.doc).clone();
    for o in doc.assembly.joints.iter_mut().flat_map(|j| [&mut j.a, &mut j.b]) {
        let solidcraft_doc::joints::Snap::Edge { round, .. } = &mut o.snap else { panic!("{o:?}") };
        assert!(round.take().is_some());
    }
    let saved = doc.to_json();
    assert!(!saved.contains("\"round\""));
    *s.doc_mut() = doc;
    run(&mut s, "joint.solve", json!({}));
    let at = place(&s, "Pin", Vec3::new(100.0, 10.0, 0.0));
    let apart = Vec3::new(at.x, at.y, 0.0).dist(Vec3::new(30.0, 10.0, 0.0));
    assert!((apart - 1.0).abs() > 1e-3, "{at:?}");
}

/// A plate's rounded corner: its arc's exact middle, y into the plate.
#[test]
fn an_arc_given_as_an_edge_sits_at_its_exact_middle() {
    let mut s = Session::default();
    run(&mut s, "component.create", json!({"name": "Tile"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 5, "body_name": "Tile"}));
    run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 2.5]], "radius": 10}));
    let st = s.model.state();
    let comp = s.doc.components.iter().find(|c| c.name == "Tile").unwrap().id;
    let pick = Vec3::new(4.0, 2.0, 5.0);
    let snap = solidcraft_doc::joints::edge_snap(&s.doc, &st, comp, pick, Some(Vec3::new(12.0, 12.0, 5.0)), None).unwrap();
    let occurrence = s.doc.occurrences.iter().find(|o| o.component == comp).map_or(0, |o| o.id);
    let m = solidcraft_doc::joints::resolve_origin(&s.doc, &st, &solidcraft_doc::joints::JointOrigin::new(occurrence, snap)).unwrap();
    let axis = |k: usize| Vec3::new(m[k][0], m[k][1], m[k][2]);
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let middle = 10.0 - 10.0 * half;
    assert!(near(axis(3), Vec3::new(middle, middle, 5.0)), "{m:?}");
    assert!(near(axis(1), Vec3::new(half, half, 0.0)) && near(axis(2), Vec3::Z), "{m:?}");
}

#[test]
fn an_edge_origin_on_a_body_placed_by_an_offset_lands_on_that_edge() {
    // A 40 x 30 x 5 plate made at the origin, then placed by an offset (turned a quarter about x,
    // moved), as an imported part's body is: its geometry stays where it was made and the offset
    // places it. Edge origins picked where the plate is shown sit on its edges there.
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 5, "corner": [0, 0, 0], "body_name": "Plate"}));
    let offset = solidcraft_doc::rigid(Vec3::new(7.0, 0.0, 3.0), Vec3::ZERO, Vec3::X, std::f64::consts::FRAC_PI_2);
    s.doc_mut().body_offsets.insert("Plate".into(), offset);
    s.refresh();
    let at = |p: Vec3| solidcraft_doc::apply_point(&offset, p);
    let up = solidcraft_doc::apply_vector(&offset, Vec3::Z);
    let st = s.model.state();
    let resolve = |snap: solidcraft_doc::joints::Snap| {
        let o = solidcraft_doc::joints::JointOrigin::new(0, snap);
        let m = solidcraft_doc::joints::resolve_origin(&s.doc, &st, &o).unwrap_or_else(|e| panic!("{e}"));
        (Vec3::new(m[3][0], m[3][1], m[3][2]), Vec3::new(m[2][0], m[2][1], m[2][2]))
    };
    // The middle of the top face's front edge, and the corner at the plate's own origin.
    let middle = solidcraft_doc::joints::edge_snap(&s.doc, &st, 0, at(Vec3::new(20.0, 0.0, 5.0)), Some(at(Vec3::new(20.0, 10.0, 5.0))), None)
        .unwrap_or_else(|e| panic!("{e}"));
    let (o, z) = resolve(middle);
    assert!(near(o, at(Vec3::new(20.0, 0.0, 5.0))) && near(z, up), "{o:?} {z:?}");
    let corner = solidcraft_doc::joints::edge_snap(
        &s.doc,
        &st,
        0,
        at(Vec3::new(20.0, 0.0, 5.0)),
        Some(at(Vec3::new(20.0, 10.0, 5.0))),
        Some(at(Vec3::new(1.0, 0.0, 5.0))),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let (o, z) = resolve(corner);
    assert!(near(o, at(Vec3::new(0.0, 0.0, 5.0))) && near(z, up), "{o:?} {z:?}");
}

/// A corner's other edge is found by its own name. Where no edge answers to that name any more,
/// the corner is gone: the pick lies on the edge the corner was picked from, never on the other
/// edge, so it cannot say which edge that name meant.
#[test]
fn a_corner_whose_other_edge_is_gone_asks_again() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 5, "corner": [0, 0, 0], "body_name": "Plate"}));
    let boss =
        run(&mut s, "solid.cylinder", json!({"radius": 3, "height": 5, "base": [20, 20, 5], "operation": "join", "targets": ["Plate"]}))["feature"]
            .as_u64()
            .unwrap();
    let st = s.model.state();
    let snap = solidcraft_doc::joints::edge_snap(
        &s.doc,
        &st,
        0,
        Vec3::new(20.0, 0.0, 5.0),
        Some(Vec3::new(20.0, 10.0, 5.0)),
        Some(Vec3::new(1.0, 0.0, 5.0)),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let solidcraft_doc::joints::Snap::Edge { pick, edge, face: Some(face), corner: Some(_), axis, round } = snap else { panic!("{snap:?}") };
    // The top face, and a face of the boss (a feature with faces on the plate) that no face
    // answers to: the edge the pick lies on would take that name's place.
    let corner = Some(format!("{face}|F{boss}:side:l99"));
    let stale = solidcraft_doc::joints::Snap::Edge { pick, edge, face: Some(face), corner, axis, round };
    let origin = solidcraft_doc::joints::JointOrigin::new(0, stale);
    assert!(solidcraft_doc::joints::resolve_origin(&s.doc, &st, &origin).is_err());
}

/// An edge picked on the second copy of an assembly, the part given by its occurrence alone, is
/// found as the same edge of the part as on the first copy (#31387).
#[test]
fn an_edge_on_the_second_copy_of_an_assembly_is_found() {
    // Frame holds Post and is copied 300 along y; Plate is a part of the root. Frame, its copy and
    // Post are grounded, so the joint moves the Plate, not the picked Post. The Post's edge is
    // picked on the copy at `dy`.
    let joined = |dy: f64| {
        let mut s = Session::default();
        let frame = run(&mut s, "component.create", json!({"name": "Frame", "grounded": true}))["component"].as_u64().unwrap();
        let post = run(&mut s, "component.create", json!({"name": "Post", "grounded": true}))["component"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 50, "corner": [100, 0, 0]}));
        let post_occ = s.doc.occurrence_of(post).unwrap().id;
        run(&mut s, "component.activate", json!({"component": "root"}));
        let plate = run(&mut s, "component.create", json!({"name": "Plate", "grounded": false}))["component"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 10, "corner": [0, 0, 0]}));
        let plate_occ = s.doc.occurrence_of(plate).unwrap().id;
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "occurrence.copy", json!({"component": frame, "translate": [0, 300, 0]}));
        // The copy is grounded too, so neither Frame moves and the picked Post stays put.
        let copy = s.doc.occurrences.iter().filter(|o| o.component == frame).map(|o| o.id).max().unwrap();
        run(&mut s, "occurrence.ground", json!({"occurrence": copy, "grounded": true}));
        let side = |edge: [f64; 3], on: [f64; 3], occurrence: u64| json!({"edge": edge, "on": on, "occurrence": occurrence});
        let a = side([30.0, 0.0, 10.0], [30.0, 20.0, 10.0], plate_occ);
        let b = side([105.0, dy, 50.0], [105.0, dy + 5.0, 50.0], post_occ);
        s.execute("joint.create", &json!({"type": "rigid", "a": a, "b": b})).unwrap_or_else(|e| panic!("copy at y = {dy}: {e}"));
        let joint = s.doc.assembly.joints.last().unwrap().clone();
        let st = s.model.state();
        let world = solidcraft_doc::joints::OriginResolver::new(&s.doc, &st).world(&joint.b).unwrap();
        (joint, solidcraft_doc::apply_point(&world, cad_values::Vec3::ZERO))
    };
    // The joint acts where the edge was picked: on the second copy at y = 300, and on the first
    // copy (the control) at y = 0. The origin `b` lies on the picked edge, at its middle.
    for dy in [300.0, 0.0] {
        let (joint, at) = joined(dy);
        assert!(at.dist(cad_values::Vec3::new(105.0, dy, 50.0)) < 1e-6, "copy at y = {dy}: b at {at:?} ({:?})", joint.b);
    }
}
